use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    time::{Duration, Instant},
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{buffer::Buffer, layout::Rect};
use serde_json::Value;
use tachyonfx::EffectManager;
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    backend::{Backend, BackendEvent, BackendMsg, SpawnOpts},
    config::Config,
    input::Input,
    model::{Block, BlockKind, Level, ToolCall, ToolStatus},
    sessions::{self, SessionInfo},
    theme::{self, Theme, THEMES},
    util,
};

pub enum AppEvent {
    Backend(BackendEvent),
    Sessions(Vec<SessionInfo>),
    /// Desktop switched light/dark (true = dark).
    SystemDark(bool),
    /// Project file index for `@` mentions.
    Files(Vec<String>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PermMode {
    Default,
    AcceptEdits,
    /// Claude Code's classifier decides; only risky actions ask.
    Auto,
    Plan,
    Bypass,
}

impl PermMode {
    pub const ALL: [PermMode; 5] = [Self::Default, Self::AcceptEdits, Self::Auto, Self::Plan, Self::Bypass];
    pub fn arg(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Auto => "auto",
            Self::Plan => "plan",
            Self::Bypass => "bypassPermissions",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "ask before acting",
            Self::AcceptEdits => "accept edits",
            Self::Auto => "auto mode",
            Self::Plan => "plan mode",
            Self::Bypass => "bypass permissions",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Default => "◇",
            Self::AcceptEdits => "⏵⏵",
            Self::Auto => "◈",
            Self::Plan => "⏸",
            Self::Bypass => "⚠",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::AcceptEdits,
            Self::AcceptEdits => Self::Auto,
            Self::Auto => Self::Plan,
            Self::Plan => Self::Bypass,
            Self::Bypass => Self::Default,
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        Self::ALL.into_iter().find(|m| {
            m.arg().eq_ignore_ascii_case(&s) || m.label().starts_with(&s) || (s == "bypass" && *m == Self::Bypass)
        })
    }
}

pub struct ModelOpt {
    pub id: Option<&'static str>,
    pub name: &'static str,
    pub desc: &'static str,
}

pub const MODELS: &[ModelOpt] = &[
    ModelOpt { id: None, name: "Default", desc: "Whatever Claude Code is configured to use" },
    ModelOpt { id: Some("claude-fable-5-2"), name: "Fable 5.2", desc: "Newest model family" },
    ModelOpt { id: Some("claude-opus-5-5"), name: "Opus 5.5", desc: "Most capable for hard problems" },
    ModelOpt { id: Some("claude-sonnet-5-5"), name: "Sonnet 5.5", desc: "Smart and fast for everyday work" },
    ModelOpt { id: Some("claude-haiku-5-5"), name: "Haiku 5.5", desc: "Fastest for quick answers" },
];

pub const SLASH: &[(&str, &str)] = &[
    ("/new", "Start a new chat"),
    ("/resume", "Browse past chats"),
    ("/model", "Switch model"),
    ("/mode", "Change permission mode"),
    ("/allow", "Always allow a command here (e.g. /allow cargo build)"),
    ("/theme", "Change theme"),
    ("/expand", "Toggle tool output details"),
    ("/copy", "Copy last response to clipboard"),
    ("/export", "Save chat as markdown"),
    ("/cost", "Show session cost"),
    ("/usage", "Plan usage & limits left"),
    ("/compact", "Compact the conversation (Claude Code)"),
    ("/project", "Open another project"),
    ("/help", "Keyboard shortcuts"),
    ("/quit", "Exit phosphor"),
];

const VERBS: &[&str] = &[
    "Thinking", "Pondering", "Composing", "Tinkering", "Conjuring", "Brewing", "Noodling",
    "Crafting", "Musing", "Weaving", "Sketching", "Untangling", "Percolating", "Synthesizing",
];

pub enum Modal {
    Palette { query: String, sel: usize },
    Models { sel: usize },
    /// Row 0 is "Auto"; row i+1 is THEMES[i].
    Themes { sel: usize, original: usize, original_auto: bool },
    /// `suggestions` are the CLI's `permission_suggestions` (rules for "always allow").
    Permission { request_id: String, tool: String, input: Value, suggestions: Value, sel: usize },
    Question(Box<QuestionState>),
    /// `ExitPlanMode`: review Claude's plan. sel 0 = auto-accept edits, 1 = ask before edits, 2 = keep planning
    Plan { request_id: String, input: Value, sel: usize, scroll: u16, feedback: String },
    Help,
    Usage,
    /// project picker; `list` is discovered when it opens
    Projects { query: String, sel: usize, list: Vec<crate::projects::Project> },
}

/// One question from an `AskUserQuestion` tool call.
pub struct Ask {
    pub question: String,
    pub header: String,
    pub options: Vec<(String, String)>,
    pub multi: bool,
    pub picked: Vec<bool>,
    pub other: String,
    pub answer: Option<String>,
}

pub struct QuestionState {
    pub request_id: String,
    pub input: Value,
    pub qs: Vec<Ask>,
    pub cur: usize,
    pub sel: usize,
}

pub enum QOutcome {
    Nothing,
    Submit,
    Cancel,
}

impl QuestionState {
    pub fn parse(request_id: String, input: Value) -> Option<Self> {
        let qs: Vec<Ask> = input["questions"]
            .as_array()?
            .iter()
            .map(|q| {
                let options: Vec<(String, String)> = q["options"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|o| {
                                let label = o["label"].as_str().or(o.as_str()).unwrap_or("").to_string();
                                (label, o["description"].as_str().unwrap_or("").to_string())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ask {
                    question: q["question"].as_str().unwrap_or("").to_string(),
                    header: q["header"].as_str().unwrap_or("").to_string(),
                    picked: vec![false; options.len()],
                    options,
                    multi: q["multiSelect"].as_bool().unwrap_or(false),
                    other: String::new(),
                    answer: None,
                }
            })
            .collect();
        if qs.is_empty() {
            return None;
        }
        Some(Self { request_id, input, qs, cur: 0, sel: 0 })
    }

    /// Rows are the options followed by a free-text "Other" row.
    pub fn rows(&self) -> usize {
        self.qs[self.cur].options.len() + 1
    }

    pub fn on_other(&self) -> bool {
        self.sel == self.qs[self.cur].options.len()
    }

    fn switch(&mut self, to: usize) {
        if to < self.qs.len() && to != self.cur {
            self.cur = to;
            self.sel = 0;
        }
    }

    fn advance(&mut self) -> QOutcome {
        let n = self.qs.len();
        match (1..=n).map(|d| (self.cur + d) % n).find(|&i| self.qs[i].answer.is_none()) {
            Some(i) => {
                self.switch(i);
                QOutcome::Nothing
            }
            None => QOutcome::Submit,
        }
    }

    /// Choose the highlighted row (click or enter).
    pub fn choose(&mut self) -> QOutcome {
        let other_row = self.on_other();
        let sel = self.sel;
        let q = &mut self.qs[self.cur];
        if q.multi {
            if !other_row && !q.picked.iter().any(|&p| p) {
                q.picked[sel] = true;
            }
            let mut parts: Vec<String> = q
                .options
                .iter()
                .zip(&q.picked)
                .filter(|(_, p)| **p)
                .map(|(o, _)| o.0.clone())
                .collect();
            if !q.other.trim().is_empty() {
                parts.push(q.other.trim().to_string());
            }
            if parts.is_empty() {
                return QOutcome::Nothing;
            }
            q.answer = Some(parts.join(", "));
        } else if other_row {
            if q.other.trim().is_empty() {
                return QOutcome::Nothing;
            }
            q.answer = Some(q.other.trim().to_string());
        } else {
            q.answer = Some(q.options[sel].0.clone());
        }
        self.advance()
    }

    pub fn click(&mut self, row: usize) -> QOutcome {
        self.sel = row.min(self.rows() - 1);
        let q = &mut self.qs[self.cur];
        if q.multi && self.sel < q.options.len() {
            q.picked[self.sel] ^= true;
            QOutcome::Nothing
        } else if self.on_other() {
            QOutcome::Nothing
        } else {
            self.choose()
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> QOutcome {
        let other = self.on_other();
        let rows = self.rows();
        match k.code {
            KeyCode::Esc => return QOutcome::Cancel,
            KeyCode::Up => self.sel = (self.sel + rows - 1) % rows,
            KeyCode::Down => self.sel = (self.sel + 1) % rows,
            KeyCode::Tab => self.switch((self.cur + 1) % self.qs.len()),
            KeyCode::BackTab => self.switch((self.cur + self.qs.len() - 1) % self.qs.len()),
            KeyCode::Right if !other => self.switch((self.cur + 1).min(self.qs.len() - 1)),
            KeyCode::Left if !other => self.switch(self.cur.saturating_sub(1)),
            KeyCode::Enter => return self.choose(),
            KeyCode::Backspace if other => {
                self.qs[self.cur].other.pop();
            }
            KeyCode::Char(c) if other && !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.qs[self.cur].other.push(c);
            }
            KeyCode::Char(' ') => {
                let q = &mut self.qs[self.cur];
                if q.multi && self.sel < q.options.len() {
                    q.picked[self.sel] ^= true;
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                let i = c as usize - '1' as usize;
                if i < rows {
                    return self.click(i);
                }
            }
            _ => {}
        }
        QOutcome::Nothing
    }

    pub fn answers(&self) -> Value {
        let mut m = serde_json::Map::new();
        for q in &self.qs {
            if let Some(a) = &q.answer {
                m.insert(q.question.clone(), Value::String(a.clone()));
            }
        }
        Value::Object(m)
    }
}

/// A mouse text selection, anchored to chat content lines (not screen rows) so it
/// survives scrolling. Columns are relative to the chat content's left edge.
#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub anchor: (usize, u16),
    pub head: (usize, u16),
    pub dragged: bool,
    pub click_block: Option<usize>,
}

impl Selection {
    pub fn ordered(&self) -> ((usize, u16), (usize, u16)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    /// Column range [from, to) selected on content line `abs`, if any.
    pub fn cols(&self, abs: usize) -> Option<(u16, u16)> {
        let ((l0, c0), (l1, c1)) = self.ordered();
        if !self.dragged || abs < l0 || abs > l1 {
            return None;
        }
        let from = if abs == l0 { c0 } else { 0 };
        let to = if abs == l1 { c1.saturating_add(1) } else { u16::MAX };
        Some((from, to))
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    NewChat,
    ToggleSidebar,
    Resume,
    PickModel,
    PickTheme,
    SetMode(PermMode),
    ExpandAll,
    Copy,
    Export,
    Help,
    Usage,
    Projects,
    Quit,
    Interrupt,
    Compact,
    SetTheme(usize),
    ThemeAuto,
    SetModel(usize),
}

pub struct Cmd {
    pub label: String,
    pub hint: String,
    pub action: Action,
}

pub struct Toast {
    pub text: String,
    pub level: Level,
    pub born: Instant,
    pub life: f32,
}

pub enum FxReq {
    Startup,
    Welcome,
    ModalOpen,
    ThemeSwitch,
    NewBlock(usize),
    ToolDone(usize),
    Clear,
    SessionLoad,
    SidebarOpen,
}

#[derive(Clone, Copy, Debug)]
pub enum SideHit {
    New,
    Item(usize),
}

#[derive(Default)]
pub struct Layout {
    pub full: Rect,
    pub chat: Rect,
    pub input: Rect,
    pub sidebar: Rect,
    pub modal: Rect,
    pub logo: Rect,
    pub blocks: Vec<(Rect, usize)>,
    pub sidebar_items: Vec<(Rect, SideHit)>,
    pub max_scroll: f32,
    pub total_lines: usize,
    pub view_h: u16,
    /// first content line shown at the top of the chat area
    pub chat_start: usize,
    pub chat_x0: u16,
    pub chat_cw: u16,
    /// per block: (first line, header rows, body rows)
    pub spans: Vec<(usize, usize, usize)>,
    /// how far the plan dialog can scroll
    pub plan_max_scroll: u16,
    /// clickable rows inside the current modal
    pub modal_items: Vec<(Rect, usize)>,
}

pub struct Args {
    pub resume: Option<String>,
    pub continue_last: bool,
    pub model: Option<String>,
    pub mode: Option<PermMode>,
    pub pick_project: bool,
}

pub struct App {
    pub tx: UnboundedSender<AppEvent>,
    pub cfg: Config,
    pub cwd: PathBuf,
    pub blocks: Vec<Block>,
    pub input: Input,
    pub theme_idx: usize,
    pub follow_system: bool,
    pub system_dark: Option<bool>,
    pub dark_idx: usize,
    pub light_idx: usize,
    pub model_idx: usize,
    pub model_override: Option<String>,
    pub active_model: Option<String>,
    pub mode: PermMode,
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    backend: Option<Backend>,
    generation: u64,
    needs_respawn: bool,
    pub prompt_tool: bool,
    stderr_tail: VecDeque<String>,

    pub streaming: bool,
    pub turn_started: Option<Instant>,
    pub out_chars: usize,
    pub verb: &'static str,
    interrupt_at: Option<Instant>,
    stream_map: HashMap<u64, usize>,
    streamed_ids: HashSet<String>,
    pub ctx_tokens: u64,
    pub session_cost: f64,
    proc_cost: f64,
    pub usage: crate::usage::Usage,
    pub queue: VecDeque<(String, Vec<crate::clipboard::Image>)>,
    /// pasted images waiting to be sent, keyed by their `[Image #n]` number
    images: Vec<(usize, crate::clipboard::Image)>,
    image_seq: usize,
    perm_queue: VecDeque<(String, String, Value, Value)>,
    pub allowed_tools: HashSet<String>,

    pub sidebar_open: bool,
    pub sidebar_anim: f32,
    pub sidebar_focus: bool,
    pub sidebar_sel: usize,
    pub sessions: Vec<SessionInfo>,
    pub sessions_loading: bool,
    pub sidebar_opened: Option<Instant>,

    pub scroll: f32,
    pub scroll_f: f32,
    pub expand_all: bool,

    pub modal: Option<Modal>,
    pub modal_anim: f32,
    pub selection: Option<Selection>,
    pub slash_sel: usize,
    pub files: Vec<String>,
    files_loading: bool,
    files_at: Option<Instant>,
    pub at_sel: usize,
    /// terminal window focus (from focus-change reports)
    focused: bool,
    at_last: Option<String>,
    at_dismissed: Option<String>,
    pub toasts: Vec<Toast>,

    pub effects: EffectManager<&'static str>,
    pub fx_queue: Vec<FxReq>,
    pub layout: Layout,
    pub snapshot_req: bool,
    pub snapshot: Option<(Buffer, Instant)>,
    pending_new_chat: bool,

    pub history: Vec<String>,
    hist_idx: Option<usize>,
    ctrl_c_at: Option<Instant>,
    esc_at: Option<Instant>,
    pub started: Instant,
    pub quit: bool,
    seq: u64,
}

impl App {
    pub fn new(tx: UnboundedSender<AppEvent>, cfg: Config, args: Args) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let follow_system = cfg.follow_system.unwrap_or(true);
        let dark_idx = cfg.dark_theme.as_deref().and_then(theme::find).filter(|&i| THEMES[i].dark).unwrap_or(0);
        let light_idx = cfg
            .light_theme
            .as_deref()
            .and_then(theme::find)
            .filter(|&i| !THEMES[i].dark)
            .or_else(|| THEMES.iter().position(|t| !t.dark))
            .unwrap_or(0);
        let system_dark = if follow_system { crate::system_theme::read_now() } else { None };
        let theme_idx = match (follow_system, system_dark) {
            (true, Some(false)) => light_idx,
            (true, _) => dark_idx,
            (false, _) => cfg.theme.as_deref().map(theme::index_of).unwrap_or(0),
        };
        let model_override = args.model.clone().or(cfg.model.clone());
        // plan/bypass are never restored: each launch should start somewhere safe
        let saved_mode = cfg
            .mode
            .as_deref()
            .and_then(PermMode::parse)
            .filter(|m| matches!(m, PermMode::Default | PermMode::AcceptEdits | PermMode::Auto))
            .unwrap_or(PermMode::Default);
        let model_idx = model_override
            .as_deref()
            .and_then(|m| MODELS.iter().position(|o| o.id == Some(m)))
            .unwrap_or(0);
        let sidebar_open = cfg.sidebar.unwrap_or(false);
        let mut app = Self {
            tx,
            cfg,
            cwd,
            blocks: Vec::new(),
            input: Input::new(),
            theme_idx,
            follow_system,
            system_dark,
            dark_idx,
            light_idx,
            model_idx,
            model_override,
            active_model: None,
            mode: args.mode.unwrap_or(saved_mode),
            session_id: None,
            session_title: None,
            backend: None,
            generation: 0,
            needs_respawn: false,
            prompt_tool: std::env::var("PHOSPHOR_NO_PROMPT_TOOL").is_err(),
            stderr_tail: VecDeque::new(),
            streaming: false,
            turn_started: None,
            out_chars: 0,
            verb: VERBS[0],
            interrupt_at: None,
            stream_map: HashMap::new(),
            streamed_ids: HashSet::new(),
            ctx_tokens: 0,
            session_cost: 0.0,
            proc_cost: 0.0,
            usage: Default::default(),
            queue: VecDeque::new(),
            images: Vec::new(),
            image_seq: 0,
            perm_queue: VecDeque::new(),
            allowed_tools: HashSet::new(),
            sidebar_open,
            sidebar_anim: if sidebar_open { 1.0 } else { 0.0 },
            sidebar_focus: false,
            sidebar_sel: 1,
            sessions: Vec::new(),
            sessions_loading: true,
            sidebar_opened: None,
            scroll: 0.0,
            scroll_f: 0.0,
            expand_all: false,
            modal: None,
            modal_anim: 0.0,
            selection: None,
            slash_sel: 0,
            files: Vec::new(),
            files_loading: false,
            files_at: None,
            at_sel: 0,
            focused: true,
            at_last: None,
            at_dismissed: None,
            toasts: Vec::new(),
            effects: EffectManager::default(),
            fx_queue: vec![FxReq::Startup],
            layout: Layout::default(),
            snapshot_req: false,
            snapshot: None,
            pending_new_chat: false,
            history: Vec::new(),
            hist_idx: None,
            ctrl_c_at: None,
            esc_at: None,
            started: Instant::now(),
            quit: false,
            seq: 0,
        };
        app.refresh_sessions();
        if args.pick_project {
            app.open_projects();
        }
        if let Some(id) = args.resume {
            app.pending_resume(id);
        } else if args.continue_last
            && let Some(s) = sessions::list(&app.cwd, 1).into_iter().next() {
                app.open_session(s);
            }
        app
    }

    fn pending_resume(&mut self, id: String) {
        if let Some(dir) = sessions::project_dir(&self.cwd) {
            let path = dir.join(format!("{id}.jsonl"));
            if path.exists() {
                let s = SessionInfo {
                    id: id.clone(),
                    title: "Resumed chat".into(),
                    modified: std::time::SystemTime::now(),
                    path,
                };
                self.open_session(s);
                return;
            }
        }
        self.session_id = Some(id);
        self.toast("Resuming session (no local transcript found)", Level::Info);
    }

    pub fn theme(&self) -> &'static Theme {
        &THEMES[self.theme_idx]
    }

    pub fn model_label(&self) -> String {
        if let Some(m) = &self.active_model {
            if let Some(o) = MODELS.iter().find(|o| o.id == Some(m.as_str())) {
                return o.name.to_string();
            }
            return m.clone();
        }
        MODELS[self.model_idx].name.to_string()
    }

    pub fn animating(&self) -> bool {
        self.streaming
            || self.effects.is_running()
            || (self.sidebar_anim - if self.sidebar_open { 1.0 } else { 0.0 }).abs() > 0.001
            || (self.scroll - self.scroll_f).abs() > 0.01
            || self.modal.is_some()
            || !self.toasts.is_empty()
            || self.blocks.is_empty()
            || self.snapshot.is_some()
            || !self.fx_queue.is_empty()
            || self.blocks.iter().any(|b| b.is_running_tool())
    }

    pub fn toast(&mut self, text: impl Into<String>, level: Level) {
        self.toasts.push(Toast { text: text.into(), level, born: Instant::now(), life: 3.5 });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn tick(&mut self, dt: Duration) {
        self.track_at();
        let dt = dt.as_secs_f32().min(0.1);
        let target = if self.sidebar_open { 1.0 } else { 0.0 };
        self.sidebar_anim = util::approach(self.sidebar_anim, target, dt, 14.0);
        self.scroll = self.scroll.clamp(0.0, self.layout.max_scroll.max(0.0));
        self.scroll_f = util::approach(self.scroll_f, self.scroll, dt, 16.0);
        self.modal_anim = if self.modal.is_some() {
            util::approach(self.modal_anim, 1.0, dt, 12.0)
        } else {
            0.0
        };
        self.toasts.retain(|t| t.born.elapsed().as_secs_f32() < t.life);
        if let Some(t) = self.interrupt_at
            && t.elapsed() > Duration::from_secs(3) && self.streaming {
                self.interrupt_at = None;
                self.kill_backend();
                self.end_turn_interrupted();
            }
        if let Some((_, until)) = &self.snapshot
            && Instant::now() > *until {
                self.snapshot = None;
                self.fx_queue.push(FxReq::Welcome);
            }
    }

    /// Called after a frame is drawn (state changes that need the drawn frame first).
    pub fn after_draw(&mut self) {
        if self.pending_new_chat && self.snapshot.is_some() {
            self.pending_new_chat = false;
            self.reset_chat();
            self.fx_queue.push(FxReq::Clear);
        }
    }

    // ───────────────────────── events ─────────────────────────

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
            Event::Mouse(m) => self.on_mouse(m),
            Event::FocusGained => self.focused = true,
            Event::FocusLost => self.focused = false,
            Event::Paste(s) if self.modal.is_none() => {
                self.sidebar_focus = false;
                // an image-only clipboard arrives as an empty paste
                if s.trim().is_empty() {
                    if !self.paste_image() {
                        self.input.insert_str(&s);
                    }
                    return;
                }
                match crate::clipboard::image_from_path(&s) {
                    Some(Ok(img)) => self.attach_image(img),
                    Some(Err(e)) => self.toast(e, Level::Error),
                    None => self.input.insert_str(&s),
                }
            }
            _ => {}
        }
    }

    pub fn on_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::SystemDark(dark) => {
                let changed = self.system_dark != Some(dark);
                self.system_dark = Some(dark);
                if self.follow_system && changed {
                    let idx = if dark { self.dark_idx } else { self.light_idx };
                    if idx != self.theme_idx {
                        self.theme_idx = idx;
                        self.fx_queue.push(FxReq::ThemeSwitch);
                        let mode = if dark { "dark" } else { "light" };
                        self.toast(format!("System went {mode} · {}", THEMES[idx].name), Level::Info);
                    }
                }
            }
            AppEvent::Files(list) => {
                self.files = list;
                self.files_loading = false;
                self.files_at = Some(Instant::now());
            }
            AppEvent::Sessions(list) => {
                self.sessions = list;
                self.sessions_loading = false;
                self.sidebar_sel = self.sidebar_sel.min(self.sessions.len());
            }
            AppEvent::Backend(be) => {
                if be.generation != self.generation {
                    return;
                }
                match be.msg {
                    BackendMsg::Json(v) => self.handle_json(v),
                    BackendMsg::Stderr(line) => {
                        self.stderr_tail.push_back(line);
                        if self.stderr_tail.len() > 30 {
                            self.stderr_tail.pop_front();
                        }
                    }
                    BackendMsg::Exited => {
                        self.backend = None;
                        let flag_rejected = self.stderr_tail.iter().any(|l| {
                            let l = l.to_lowercase();
                            l.contains("permission-prompt-tool") || l.contains("unknown option")
                        });
                        if self.streaming && self.prompt_tool && flag_rejected {
                            // Older/newer CLI without stdio permission prompts: retry without them.
                            self.prompt_tool = false;
                            self.push(BlockKind::Notice(
                                "This claude version doesn't support in-app permission prompts — \
                                 retrying without them (use shift+tab to pick a permission mode)."
                                    .into(),
                                Level::Warn,
                            ));
                            let last = self.blocks.iter().rev().find_map(|b| match &b.kind {
                                BlockKind::User(t) => Some(t.clone()),
                                _ => None,
                            });
                            if let (Some(text), true) = (last, self.ensure_backend()) {
                                if let Some(b) = &self.backend {
                                    b.send_user(&text, &[]);
                                }
                                return;
                            }
                        }
                        if self.streaming {
                            let tail: Vec<String> = self
                                .stderr_tail
                                .iter()
                                .rev()
                                .filter(|l| !l.trim().is_empty())
                                .take(3)
                                .cloned()
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect();
                            let msg = if tail.is_empty() {
                                "claude exited unexpectedly".to_string()
                            } else {
                                format!("claude exited: {}", tail.join(" · "))
                            };
                            self.end_turn_interrupted();
                            self.push(BlockKind::Notice(msg, Level::Error));
                        }
                    }
                }
            }
        }
    }

    fn on_mouse(&mut self, m: MouseEvent) {
        let pos = ratatui::layout::Position::new(m.column, m.row);
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = matches!(m.kind, MouseEventKind::ScrollUp);
                if self.layout.sidebar.contains(pos) {
                    let n = self.sessions.len();
                    self.sidebar_sel = if up {
                        self.sidebar_sel.saturating_sub(1)
                    } else {
                        (self.sidebar_sel + 1).min(n)
                    };
                } else if let Some(Modal::Plan { scroll, .. }) = self.modal.as_mut() {
                    *scroll = if up { scroll.saturating_sub(3) } else { (*scroll + 3).min(self.layout.plan_max_scroll) };
                } else if self.modal.is_none() {
                    self.scroll_by(if up { 3.0 } else { -3.0 });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.selection = None;
                if self.modal.is_some() {
                    if let Some(&(_, row)) = self.layout.modal_items.iter().find(|(r, _)| r.contains(pos)) {
                        match self.modal.as_mut() {
                            Some(Modal::Question(q)) => {
                                let out = q.click(row);
                                self.question_outcome(out);
                                return;
                            }
                            // "keep planning" only selects, so you can type feedback first
                            Some(Modal::Plan { sel, .. }) if row == 2 => {
                                *sel = 2;
                                return;
                            }
                            Some(Modal::Plan { .. }) => return self.plan_outcome(row),
                            Some(Modal::Projects { list, query, .. }) => {
                                let rows = project_rows(list, query, &self.cwd);
                                if let Some(r) = rows.get(row) {
                                    let p = r.path.clone();
                                    self.modal = None;
                                    self.switch_project(p);
                                }
                                return;
                            }
                            _ => {}
                        }
                    }
                    if !self.layout.modal.contains(pos)
                        && !matches!(self.modal, Some(Modal::Permission { .. } | Modal::Question(_) | Modal::Plan { .. }))
                    {
                        self.close_modal();
                    }
                    return;
                }
                if let Some((_, hit)) = self.layout.sidebar_items.iter().find(|(r, _)| r.contains(pos)).cloned() {
                    match hit {
                        SideHit::New => self.new_chat(),
                        SideHit::Item(i) => {
                            self.sidebar_sel = i + 1;
                            if let Some(s) = self.sessions.get(i).cloned() {
                                self.open_session(s);
                            }
                        }
                    }
                    return;
                }
                if self.layout.chat.contains(pos) && !self.blocks.is_empty() {
                    let click_block = self.layout.blocks.iter().find(|(r, _)| r.contains(pos)).map(|&(_, i)| i);
                    let at = self.content_pos(m.column, m.row);
                    self.selection = Some(Selection { anchor: at, head: at, dragged: false, click_block });
                }
                if self.layout.input.contains(pos) {
                    self.sidebar_focus = false;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let chat = self.layout.chat;
                if self.selection.is_none() {
                    return;
                }
                // drag past the edge to scroll
                if m.row < chat.y {
                    self.scroll_by(1.0);
                } else if m.row >= chat.bottom() {
                    self.scroll_by(-1.0);
                }
                let at = self.content_pos(m.column, m.row);
                if let Some(sel) = self.selection.as_mut() {
                    sel.head = at;
                    sel.dragged |= sel.head != sel.anchor;
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(sel) = self.selection else { return };
                if !sel.dragged {
                    self.selection = None;
                    if let Some(i) = sel.click_block
                        && let Some(b) = self.blocks.get_mut(i)
                        && matches!(b.kind, BlockKind::Tool(_) | BlockKind::Thinking(_))
                    {
                        b.expanded = !b.expanded;
                        b.touch();
                    }
                    return;
                }
                let text = crate::ui::selection_text(self, &sel);
                if text.trim().is_empty() {
                    self.selection = None;
                } else {
                    util::osc52_copy(&text);
                    let n = text.chars().count();
                    let lines = text.lines().count();
                    let what = if lines > 1 { format!("{lines} lines") } else { format!("{n} chars") };
                    self.toast(format!("Copied {what}"), Level::Success);
                }
            }
            _ => {}
        }
    }

    /// Screen cell → (content line, column), clamped to the chat area.
    fn content_pos(&self, x: u16, y: u16) -> (usize, u16) {
        let chat = self.layout.chat;
        let row = y.clamp(chat.y, chat.bottom().saturating_sub(1)) - chat.y;
        let col = x.saturating_sub(self.layout.chat_x0).min(self.layout.chat_cw);
        (self.layout.chat_start + row as usize, col)
    }

    fn attach_image(&mut self, img: crate::clipboard::Image) {
        self.image_seq += 1;
        let n = self.image_seq;
        self.toast(format!("Attached image #{n} · {}", img.describe()), Level::Success);
        self.images.push((n, img));
        self.input.insert_str(&format!("[Image #{n}] "));
        self.slash_sel = 0;
        self.hist_idx = None;
    }

    /// Attach an image from the clipboard; false if it holds no image.
    fn paste_image(&mut self) -> bool {
        match crate::clipboard::image() {
            Ok(Some(img)) => {
                self.attach_image(img);
                true
            }
            Ok(None) => false,
            Err(e) => {
                self.toast(e, Level::Error);
                true
            }
        }
    }

    fn scroll_by(&mut self, d: f32) {
        self.scroll = (self.scroll + d).clamp(0.0, self.layout.max_scroll.max(0.0));
    }

    fn on_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);

        // global
        match k.code {
            KeyCode::Char('c') if ctrl => return self.ctrl_c(),
            KeyCode::Char('d') if ctrl && self.input.is_empty() => {
                self.quit = true;
                return;
            }
            _ => {}
        }

        if self.modal.is_some() {
            return self.modal_key(k);
        }

        if self.sidebar_focus && self.sidebar_open
            && self.sidebar_key(k) {
                return;
            }

        if self.at_popup_visible() && self.at_key(k) {
            return;
        }

        match k.code {
            KeyCode::Char('b') if ctrl => return self.toggle_sidebar(),
            KeyCode::Char('k') | KeyCode::Char('p') if ctrl => return self.open_palette(),
            KeyCode::Char('n') if ctrl => return self.new_chat(),
            KeyCode::Char('o') if ctrl => return self.toggle_expand(),
            KeyCode::Char('t') if ctrl => {
                let next = (self.theme_idx + 1) % THEMES.len();
                return self.set_theme(next, true);
            }
            KeyCode::Char('l') if ctrl => {
                self.scroll = 0.0;
                return;
            }
            KeyCode::Char('m') if alt => return self.open_modal(Modal::Models { sel: self.model_idx }),
            KeyCode::Char('p') if alt => return self.open_projects(),
            KeyCode::BackTab => return self.set_mode(self.mode.next()),
            KeyCode::F(1) => return self.open_modal(Modal::Help),
            KeyCode::PageUp => return self.scroll_by((self.layout.view_h as f32 - 3.0).max(3.0)),
            KeyCode::PageDown => return self.scroll_by(-(self.layout.view_h as f32 - 3.0).max(3.0)),
            KeyCode::Up if ctrl => return self.scroll_by(1.0),
            KeyCode::Down if ctrl => return self.scroll_by(-1.0),
            KeyCode::End if ctrl => {
                self.scroll = 0.0;
                return;
            }
            KeyCode::Home if ctrl => {
                self.scroll = self.layout.max_scroll;
                return;
            }
            KeyCode::Tab if self.sidebar_open && !self.slash_popup_visible() => {
                self.sidebar_focus = true;
                return;
            }
            KeyCode::Esc => {
                if self.streaming {
                    return self.interrupt();
                }
                if self.slash_popup_visible() {
                    self.input.clear();
                    return;
                }
                if self.scroll > 0.0 {
                    self.scroll = 0.0;
                    return;
                }
                if !self.input.is_empty() {
                    if self.esc_at.is_some_and(|t| t.elapsed() < Duration::from_millis(600)) {
                        self.input.clear();
                        self.esc_at = None;
                    } else {
                        self.esc_at = Some(Instant::now());
                        self.toast("Press esc again to clear input", Level::Info);
                    }
                }
                return;
            }
            _ => {}
        }

        // slash popup navigation
        if self.slash_popup_visible() {
            let n = self.slash_matches().len();
            match k.code {
                KeyCode::Up => {
                    self.slash_sel = (self.slash_sel + n - 1) % n.max(1);
                    return;
                }
                KeyCode::Down => {
                    self.slash_sel = (self.slash_sel + 1) % n.max(1);
                    return;
                }
                KeyCode::Tab => {
                    if let Some((c, _)) = self.slash_matches().get(self.slash_sel) {
                        self.input.set(&format!("{c} "));
                    }
                    return;
                }
                KeyCode::Enter if !shift && !alt => {
                    if let Some((c, _)) = self.slash_matches().get(self.slash_sel) {
                        self.input.set(c);
                    }
                    return self.submit();
                }
                _ => {}
            }
        }

        // input editing
        match k.code {
            KeyCode::Enter if shift || alt => self.input.newline(),
            KeyCode::Char('j') if ctrl => self.input.newline(),
            KeyCode::Enter => self.submit(),
            KeyCode::Backspace if alt || ctrl => self.input.delete_word(),
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left if ctrl || alt => self.input.word_left(),
            KeyCode::Right if ctrl || alt => self.input.word_right(),
            KeyCode::Left => self.input.left(),
            KeyCode::Right => self.input.right(),
            KeyCode::Home => self.input.home(),
            KeyCode::End => self.input.end(),
            KeyCode::Char('a') if ctrl => self.input.home(),
            KeyCode::Char('e') if ctrl => self.input.end(),
            KeyCode::Char('v') if ctrl || alt => {
                if !self.paste_image() {
                    match crate::clipboard::text() {
                        Some(t) => self.input.insert_str(&t),
                        None => self.toast("Clipboard is empty", Level::Info),
                    }
                }
            }
            KeyCode::Char('u') if ctrl => self.input.kill_to_start(),
            KeyCode::Char('w') if ctrl => self.input.delete_word(),
            KeyCode::Char('b') if alt => self.input.word_left(),
            KeyCode::Char('f') if alt => self.input.word_right(),
            KeyCode::Up => {
                if !self.input.up() {
                    self.history_prev();
                }
            }
            KeyCode::Down => {
                if !self.input.down() {
                    self.history_next();
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.input.insert_char(c);
                self.slash_sel = 0;
                self.hist_idx = None;
            }
            _ => {}
        }
    }

    fn ctrl_c(&mut self) {
        if self.modal.is_some() {
            return self.close_modal();
        }
        if let Some(sel) = self.selection.take()
            && sel.dragged
        {
            util::osc52_copy(&crate::ui::selection_text(self, &sel));
            return self.toast("Copied selection", Level::Success);
        }
        if self.streaming {
            return self.interrupt();
        }
        if !self.input.is_empty() {
            self.input.clear();
            return;
        }
        if self.ctrl_c_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
            self.quit = true;
        } else {
            self.ctrl_c_at = Some(Instant::now());
            self.toast("Press ctrl+c again to quit", Level::Info);
        }
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let i = match self.hist_idx {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.hist_idx = Some(i);
        let t = self.history[i].clone();
        self.input.set(&t);
    }

    fn history_next(&mut self) {
        match self.hist_idx {
            Some(i) if i + 1 < self.history.len() => {
                self.hist_idx = Some(i + 1);
                let t = self.history[i + 1].clone();
                self.input.set(&t);
            }
            Some(_) => {
                self.hist_idx = None;
                self.input.clear();
            }
            None => {}
        }
    }

    fn sidebar_key(&mut self, k: KeyEvent) -> bool {
        let n = self.sessions.len();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.sidebar_sel = self.sidebar_sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.sidebar_sel = (self.sidebar_sel + 1).min(n),
            KeyCode::Home | KeyCode::Char('g') => self.sidebar_sel = 0,
            KeyCode::End | KeyCode::Char('G') => self.sidebar_sel = n,
            KeyCode::Enter | KeyCode::Char(' ') => {
                if self.sidebar_sel == 0 {
                    self.new_chat();
                } else if let Some(s) = self.sessions.get(self.sidebar_sel - 1).cloned() {
                    self.open_session(s);
                }
                self.sidebar_focus = false;
            }
            KeyCode::Char('n') => {
                self.new_chat();
                self.sidebar_focus = false;
            }
            KeyCode::Char('r') => self.refresh_sessions(),
            KeyCode::Tab | KeyCode::Right => self.sidebar_focus = false,
            KeyCode::Esc | KeyCode::Left => {
                self.sidebar_focus = false;
                self.sidebar_open = false;
            }
            KeyCode::Char('b') if k.modifiers.contains(KeyModifiers::CONTROL) => self.toggle_sidebar(),
            _ => return false,
        }
        true
    }

    // ───────────────────────── modals ─────────────────────────

    fn open_modal(&mut self, m: Modal) {
        self.modal = Some(m);
        self.modal_anim = 0.0;
        self.fx_queue.push(FxReq::ModalOpen);
    }

    fn close_modal(&mut self) {
        if let Some(Modal::Themes { original, original_auto, .. }) = self.modal {
            self.theme_idx = original;
            self.follow_system = original_auto;
        }
        if let Some(Modal::Permission { .. }) = self.modal {
            self.answer_permission(2);
            return;
        }
        if let Some(Modal::Question(_)) = self.modal {
            return self.question_outcome(QOutcome::Cancel);
        }
        if let Some(Modal::Plan { .. }) = self.modal {
            return self.plan_outcome(2);
        }
        self.modal = None;
    }

    fn open_palette(&mut self) {
        self.open_modal(Modal::Palette { query: String::new(), sel: 0 });
    }

    pub fn palette_items(&self, query: &str) -> Vec<Cmd> {
        let mut v = vec![
            Cmd { label: "New chat".into(), hint: "ctrl+n".into(), action: Action::NewChat },
            Cmd { label: "Open project…".into(), hint: "alt+p".into(), action: Action::Projects },
            Cmd { label: "Browse chat history".into(), hint: "ctrl+b".into(), action: Action::Resume },
            Cmd { label: "Switch model…".into(), hint: "alt+m".into(), action: Action::PickModel },
            Cmd { label: "Change theme…".into(), hint: "ctrl+t".into(), action: Action::PickTheme },
            Cmd { label: "Toggle sidebar".into(), hint: "ctrl+b".into(), action: Action::ToggleSidebar },
            Cmd { label: "Expand / collapse tool output".into(), hint: "ctrl+o".into(), action: Action::ExpandAll },
            Cmd { label: "Copy last response".into(), hint: "/copy".into(), action: Action::Copy },
            Cmd { label: "Export chat to markdown".into(), hint: "/export".into(), action: Action::Export },
            Cmd { label: "Compact conversation".into(), hint: "/compact".into(), action: Action::Compact },
            Cmd { label: "Plan usage & limits".into(), hint: "/usage".into(), action: Action::Usage },
            Cmd { label: "Keyboard shortcuts".into(), hint: "F1".into(), action: Action::Help },
            Cmd { label: "Quit".into(), hint: "ctrl+c ×2".into(), action: Action::Quit },
        ];
        if self.streaming {
            v.insert(0, Cmd { label: "Interrupt Claude".into(), hint: "esc".into(), action: Action::Interrupt });
        }
        for m in PermMode::ALL {
            v.push(Cmd {
                label: format!("Mode: {}", m.label()),
                hint: if m == self.mode { "current".into() } else { "shift+tab".into() },
                action: Action::SetMode(m),
            });
        }
        for (i, m) in MODELS.iter().enumerate() {
            v.push(Cmd {
                label: format!("Model: {}", m.name),
                hint: if i == self.model_idx { "current".into() } else { String::new() },
                action: Action::SetModel(i),
            });
        }
        v.push(Cmd {
            label: "Theme: Auto (follow system light/dark)".into(),
            hint: if self.follow_system { "current".into() } else { String::new() },
            action: Action::ThemeAuto,
        });
        for (i, t) in THEMES.iter().enumerate() {
            v.push(Cmd {
                label: format!("Theme: {}", t.name),
                hint: if i == self.theme_idx && !self.follow_system { "current".into() } else { String::new() },
                action: Action::SetTheme(i),
            });
        }
        if query.is_empty() {
            return v;
        }
        let q = query.to_lowercase();
        let mut scored: Vec<(i32, Cmd)> = v
            .into_iter()
            .filter_map(|c| fuzzy(&c.label.to_lowercase(), &q).map(|s| (s, c)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored.into_iter().map(|(_, c)| c).collect()
    }

    fn modal_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let Some(modal) = self.modal.as_mut() else { return };
        match modal {
            Modal::Help | Modal::Usage => {
                if matches!(k.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') | KeyCode::F(1)) {
                    self.modal = None;
                }
            }
            Modal::Projects { query, sel, list } => match k.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up => *sel = sel.saturating_sub(1),
                KeyCode::Down => *sel += 1,
                KeyCode::Backspace => {
                    query.pop();
                    *sel = 0;
                }
                KeyCode::Char(c) if !ctrl => {
                    query.push(c);
                    *sel = 0;
                }
                KeyCode::Enter | KeyCode::Tab => {
                    let rows = project_rows(list, query, &self.cwd);
                    if let Some(r) = rows.get((*sel).min(rows.len().saturating_sub(1))) {
                        let p = r.path.clone();
                        self.modal = None;
                        self.switch_project(p);
                    }
                }
                _ => {}
            },
            Modal::Palette { query, sel } => match k.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up => *sel = sel.saturating_sub(1),
                KeyCode::Char('p') if ctrl => *sel = sel.saturating_sub(1),
                KeyCode::Down => *sel += 1,
                KeyCode::Char('n') if ctrl => *sel += 1,
                KeyCode::Backspace => {
                    query.pop();
                    *sel = 0;
                }
                KeyCode::Char(c) if !ctrl => {
                    query.push(c);
                    *sel = 0;
                }
                KeyCode::Enter => {
                    let q = query.clone();
                    let s = *sel;
                    let items = self.palette_items(&q);
                    self.modal = None;
                    if let Some(c) = items.get(s.min(items.len().saturating_sub(1))) {
                        let a = c.action.clone();
                        self.run_action(a);
                    }
                }
                _ => {}
            },
            Modal::Models { sel } => match k.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up | KeyCode::Char('k') => *sel = sel.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => *sel = (*sel + 1).min(MODELS.len() - 1),
                KeyCode::Char(c @ '1'..='9') => {
                    let i = c as usize - '1' as usize;
                    if i < MODELS.len() {
                        self.modal = None;
                        self.set_model(i);
                    }
                }
                KeyCode::Enter => {
                    let i = *sel;
                    self.modal = None;
                    self.set_model(i);
                }
                _ => {}
            },
            Modal::Themes { sel, original, original_auto } => {
                let n = THEMES.len();
                match k.code {
                    KeyCode::Esc => {
                        let (o, oa) = (*original, *original_auto);
                        self.modal = None;
                        self.theme_idx = o;
                        self.follow_system = oa;
                        return;
                    }
                    KeyCode::Up | KeyCode::Char('k') => *sel = sel.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => *sel = (*sel + 1).min(n),
                    KeyCode::Enter => {
                        let (s, o, oa) = (*sel, *original, *original_auto);
                        self.modal = None;
                        self.theme_idx = o;
                        self.follow_system = oa;
                        if s == 0 {
                            self.set_auto_theme();
                        } else {
                            self.set_theme(s - 1, true);
                        }
                        return;
                    }
                    _ => return,
                }
                // live preview of the highlighted row
                let s = *sel;
                self.theme_idx = if s == 0 { self.auto_idx() } else { s - 1 };
            }
            Modal::Question(q) => {
                let out = q.key(k);
                self.question_outcome(out);
            }
            Modal::Plan { sel, scroll, feedback, .. } => {
                let max = self.layout.plan_max_scroll;
                let typing = *sel == 2;
                match k.code {
                    KeyCode::Up => *scroll = scroll.saturating_sub(1),
                    KeyCode::Down => *scroll = (*scroll + 1).min(max),
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                    KeyCode::PageDown => *scroll = (*scroll + 10).min(max),
                    KeyCode::Tab => *sel = (*sel + 1) % 3,
                    KeyCode::BackTab => *sel = (*sel + 2) % 3,
                    KeyCode::Right if !typing => *sel = (*sel + 1) % 3,
                    KeyCode::Left if !typing => *sel = (*sel + 2) % 3,
                    KeyCode::Backspace if typing => {
                        feedback.pop();
                    }
                    KeyCode::Char(c) if typing && !ctrl => feedback.push(c),
                    KeyCode::Char(c @ '1'..='3') => {
                        let choice = c as usize - '1' as usize;
                        if choice == 2 {
                            *sel = 2;
                        } else {
                            self.plan_outcome(choice);
                        }
                    }
                    KeyCode::Enter => {
                        let s = *sel;
                        self.plan_outcome(s);
                    }
                    KeyCode::Esc => self.plan_outcome(2),
                    _ => {}
                }
            }
            Modal::Permission { sel, .. } => match k.code {
                KeyCode::Left | KeyCode::BackTab => *sel = sel.saturating_sub(1),
                KeyCode::Right | KeyCode::Tab => *sel = (*sel + 1).min(2),
                KeyCode::Char('y') | KeyCode::Char('1') => self.answer_permission(0),
                KeyCode::Char('a') | KeyCode::Char('2') => self.answer_permission(1),
                KeyCode::Char('n') | KeyCode::Char('3') | KeyCode::Esc => self.answer_permission(2),
                KeyCode::Enter => {
                    let s = *sel;
                    self.answer_permission(s);
                }
                _ => {}
            },
        }
    }

    pub fn run_action(&mut self, a: Action) {
        match a {
            Action::NewChat => self.new_chat(),
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::Resume => {
                self.sidebar_open = true;
                self.sidebar_focus = true;
                self.refresh_sessions();
            }
            Action::PickModel => self.open_modal(Modal::Models { sel: self.model_idx }),
            Action::PickTheme => self.open_modal(Modal::Themes {
                sel: if self.follow_system { 0 } else { self.theme_idx + 1 },
                original: self.theme_idx,
                original_auto: self.follow_system,
            }),
            Action::SetMode(m) => self.set_mode(m),
            Action::ExpandAll => self.toggle_expand(),
            Action::Copy => self.copy_last(),
            Action::Export => self.export(),
            Action::Help => self.open_modal(Modal::Help),
            Action::Usage => self.open_modal(Modal::Usage),
            Action::Projects => self.open_projects(),
            Action::Quit => self.quit = true,
            Action::Interrupt => self.interrupt(),
            Action::Compact => self.send_message("/compact".into(), Vec::new()),
            Action::SetTheme(i) => self.set_theme(i, true),
            Action::ThemeAuto => self.set_auto_theme(),
            Action::SetModel(i) => self.set_model(i),
        }
    }

    // ───────────────────────── settings ─────────────────────────

    fn toggle_sidebar(&mut self) {
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_focus = self.sidebar_open;
        if self.sidebar_open {
            self.refresh_sessions();
            self.fx_queue.push(FxReq::SidebarOpen);
        }
        self.cfg.sidebar = Some(self.sidebar_open);
        self.cfg.save();
    }

    fn toggle_expand(&mut self) {
        self.expand_all = !self.expand_all;
        self.toast(
            if self.expand_all { "Showing full tool output" } else { "Collapsed tool output" },
            Level::Info,
        );
    }

    pub fn set_theme(&mut self, i: usize, animate: bool) {
        if i == self.theme_idx && !animate {
            return;
        }
        self.theme_idx = i;
        self.follow_system = false;
        if THEMES[i].dark {
            self.dark_idx = i;
        } else {
            self.light_idx = i;
        }
        if animate {
            self.fx_queue.push(FxReq::ThemeSwitch);
        }
        let was_auto = self.cfg.follow_system.unwrap_or(true);
        self.save_theme_cfg();
        if was_auto {
            self.toast(
                format!("Theme · {} — auto light/dark off (/theme auto to restore)", THEMES[i].name),
                Level::Warn,
            );
        } else {
            self.toast(format!("Theme · {}", THEMES[i].name), Level::Info);
        }
    }

    /// The theme auto mode would show right now.
    pub fn auto_idx(&self) -> usize {
        if self.system_dark == Some(false) { self.light_idx } else { self.dark_idx }
    }

    pub fn set_auto_theme(&mut self) {
        self.follow_system = true;
        if self.system_dark.is_none() {
            self.system_dark = crate::system_theme::read_now();
        }
        let idx = self.auto_idx();
        if idx != self.theme_idx {
            self.theme_idx = idx;
        }
        self.fx_queue.push(FxReq::ThemeSwitch);
        self.save_theme_cfg();
        let msg = match self.system_dark {
            Some(_) => format!(
                "Theme · Auto ({} / {})",
                THEMES[self.dark_idx].name, THEMES[self.light_idx].name
            ),
            None => "Theme · Auto (system preference not detected)".to_string(),
        };
        self.toast(msg, Level::Info);
    }

    fn save_theme_cfg(&mut self) {
        self.cfg.follow_system = Some(self.follow_system);
        self.cfg.theme = Some(THEMES[self.theme_idx].name.to_string());
        self.cfg.dark_theme = Some(THEMES[self.dark_idx].name.to_string());
        self.cfg.light_theme = Some(THEMES[self.light_idx].name.to_string());
        self.cfg.save();
    }

    pub fn set_model(&mut self, i: usize) {
        self.model_idx = i;
        self.model_override = MODELS[i].id.map(String::from);
        self.active_model = None;
        self.needs_respawn = true;
        self.cfg.model = self.model_override.clone();
        self.cfg.save();
        self.toast(format!("Model · {}", MODELS[i].name), Level::Success);
    }

    pub fn set_mode(&mut self, m: PermMode) {
        if m == self.mode {
            return;
        }
        self.mode = m;
        self.needs_respawn = true;
        if matches!(m, PermMode::Default | PermMode::AcceptEdits | PermMode::Auto) {
            self.cfg.mode = Some(m.arg().to_string());
            self.cfg.save();
        }
        let lvl = if m == PermMode::Bypass { Level::Warn } else { Level::Info };
        self.toast(format!("{} {}", m.glyph(), m.label()), lvl);
    }

    // ───────────────────────── sessions ─────────────────────────

    pub fn refresh_sessions(&mut self) {
        let tx = self.tx.clone();
        let cwd = self.cwd.clone();
        self.sessions_loading = true;
        std::thread::spawn(move || {
            let list = sessions::list(&cwd, 80);
            let _ = tx.send(AppEvent::Sessions(list));
        });
    }

    pub fn open_projects(&mut self) {
        let list = crate::projects::discover(self.cfg.projects.as_deref().unwrap_or(&[]));
        // start on the first project that isn't the current one
        let sel = usize::from(list.first().is_some_and(|p| p.path == self.cwd));
        self.open_modal(Modal::Projects { query: String::new(), sel, list });
    }

    /// Move the whole app to another folder: new `claude` process, that folder's chats.
    pub fn switch_project(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if path == self.cwd {
            return self.toast(format!("Already in {name}"), Level::Info);
        }
        if let Err(e) = std::env::set_current_dir(&path) {
            return self.toast(format!("Can't open {}: {e}", path.display()), Level::Error);
        }
        self.reset_chat();
        self.streaming = false;
        self.turn_started = None;
        self.perm_queue.clear();
        self.cwd = path.clone();
        self.files.clear();
        self.files_at = None;
        let s = path.to_string_lossy().into_owned();
        let recent = self.cfg.projects.get_or_insert_with(Vec::new);
        recent.retain(|p| p != &s);
        recent.insert(0, s);
        recent.truncate(30);
        self.cfg.save();
        self.refresh_sessions();
        self.fx_queue.push(FxReq::Welcome);
        self.toast(format!("Project · {name}"), Level::Success);
    }

    fn reset_chat(&mut self) {
        self.kill_backend();
        self.blocks.clear();
        self.session_id = None;
        self.session_title = None;
        self.session_cost = 0.0;
        self.ctx_tokens = 0;
        self.queue.clear();
        self.scroll = 0.0;
        self.scroll_f = 0.0;
        self.streamed_ids.clear();
        self.allowed_tools.clear();
        self.selection = None;
        self.images.clear();
        self.image_seq = 0;
    }

    pub fn new_chat(&mut self) {
        if self.blocks.is_empty() {
            self.reset_chat();
            self.fx_queue.push(FxReq::Welcome);
            return;
        }
        // snapshot the current chat, then dissolve it away
        self.snapshot_req = true;
        self.pending_new_chat = true;
    }

    pub fn open_session(&mut self, s: SessionInfo) {
        self.reset_chat();
        self.blocks = sessions::load(&s.path);
        self.session_id = Some(s.id);
        self.session_title = Some(s.title);
        self.fx_queue.push(FxReq::SessionLoad);
        self.toast("Chat restored", Level::Success);
    }

    // ───────────────────────── sending ─────────────────────────

    pub fn slash_matches(&self) -> Vec<(&'static str, &'static str)> {
        let t = self.input.text();
        let t = t.trim_start();
        SLASH.iter().copied().filter(|(c, _)| c.starts_with(t)).collect()
    }

    /// The `@query` being typed at the cursor, if any.
    pub fn at_query(&self) -> Option<String> {
        let (_, w) = self.input.word_before_cursor();
        w.strip_prefix('@').map(str::to_string)
    }

    pub fn at_matches(&self) -> Vec<&str> {
        match self.at_query() {
            Some(q) => crate::files::matches(&self.files, &q, 8),
            None => Vec::new(),
        }
    }

    pub fn at_popup_visible(&self) -> bool {
        self.modal.is_none()
            && !self.sidebar_focus
            && self.at_query().is_some()
            && self.at_dismissed != self.at_query()
            && (self.files_loading || !self.at_matches().is_empty())
    }

    /// Keep the file index fresh and reset the selection as the `@query` changes.
    fn track_at(&mut self) {
        let q = self.at_query();
        if q == self.at_last {
            return;
        }
        let started = self.at_last.is_none();
        self.at_last = q.clone();
        self.at_sel = 0;
        if q.is_none() {
            self.at_dismissed = None;
            return;
        }
        let stale = self.files_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
        if started && stale && !self.files_loading {
            self.files_loading = true;
            let tx = self.tx.clone();
            let cwd = self.cwd.clone();
            tokio::task::spawn_blocking(move || {
                let _ = tx.send(AppEvent::Files(crate::files::list(&cwd)));
            });
        }
    }

    fn at_key(&mut self, k: KeyEvent) -> bool {
        let n = self.at_matches().len();
        match k.code {
            KeyCode::Up if n > 0 => self.at_sel = (self.at_sel + n - 1) % n,
            KeyCode::Down if n > 0 => self.at_sel = (self.at_sel + 1) % n,
            KeyCode::Tab | KeyCode::Enter
                if n > 0 && !k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                let pick = self.at_matches()[self.at_sel.min(n - 1)].to_string();
                let (start, _) = self.input.word_before_cursor();
                let quoted = if pick.contains(' ') { format!("@\"{pick}\"") } else { format!("@{pick}") };
                // folders stay open so you can keep drilling down
                let tail = if pick.ends_with('/') { "" } else { " " };
                self.input.replace_before_cursor(start, &format!("{quoted}{tail}"));
                self.track_at();
            }
            KeyCode::Esc => self.at_dismissed = self.at_query(),
            _ => return false,
        }
        true
    }

    pub fn slash_popup_visible(&self) -> bool {
        let t = self.input.text();
        t.starts_with('/') && !t.contains(' ') && !t.contains('\n') && !self.slash_matches().is_empty()
    }

    fn submit(&mut self) {
        let text = self.input.text();
        if text.trim().is_empty() {
            return;
        }
        self.input.clear();
        self.hist_idx = None;
        if self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        if let Some(rest) = text.trim().strip_prefix('/') {
            let mut parts = rest.splitn(2, ' ');
            let cmd = parts.next().unwrap_or("");
            let arg = parts.next().unwrap_or("").trim().to_string();
            if self.run_slash(cmd, &arg) {
                return;
            }
        }
        // attach the pasted images whose `[Image #n]` tag is still in the message
        let images = std::mem::take(&mut self.images)
            .into_iter()
            .filter(|(n, _)| text.contains(&format!("[Image #{n}]")))
            .map(|(_, img)| img)
            .collect();
        self.send_message(text, images);
    }

    fn run_slash(&mut self, cmd: &str, arg: &str) -> bool {
        match cmd {
            "new" | "clear" => self.new_chat(),
            "resume" | "history" => self.run_action(Action::Resume),
            "model" => {
                if arg.is_empty() {
                    self.open_modal(Modal::Models { sel: self.model_idx });
                } else if let Some(i) = MODELS
                    .iter()
                    .position(|m| m.name.to_lowercase().contains(&arg.to_lowercase()) || m.id == Some(arg))
                {
                    self.set_model(i);
                } else {
                    // arbitrary model id/alias
                    self.model_override = Some(arg.to_string());
                    self.model_idx = 0;
                    self.active_model = Some(arg.to_string());
                    self.needs_respawn = true;
                    self.toast(format!("Model · {arg}"), Level::Success);
                }
            }
            "allow" => self.allow_rule(arg),
            "mode" => match PermMode::parse(arg) {
                Some(m) => self.set_mode(m),
                None => self.set_mode(self.mode.next()),
            },
            "theme" => {
                if arg.is_empty() {
                    self.run_action(Action::PickTheme);
                } else if matches!(arg.to_lowercase().as_str(), "auto" | "system") {
                    self.set_auto_theme();
                } else {
                    let i = theme::index_of(arg);
                    self.set_theme(i, true);
                }
            }
            "expand" => self.toggle_expand(),
            "copy" => self.copy_last(),
            "export" => self.export(),
            "cost" => {
                let c = self.session_cost;
                self.toast(format!("Session cost · ${c:.4}"), Level::Info);
            }
            "usage" | "limits" => self.open_modal(Modal::Usage),
            "help" | "?" => self.open_modal(Modal::Help),
            "project" | "projects" | "open" => {
                if let Some(p) = (!arg.is_empty()).then(|| crate::projects::typed_dir(arg)).flatten() {
                    self.switch_project(p);
                } else {
                    self.open_projects();
                }
            }
            "quit" | "exit" | "q" => self.quit = true,
            _ => return false,
        }
        true
    }

    fn push(&mut self, kind: BlockKind) -> usize {
        self.blocks.push(Block::new(kind));
        self.blocks.len() - 1
    }

    fn ensure_backend(&mut self) -> bool {
        if self.needs_respawn {
            self.needs_respawn = false;
            if let Some(mut b) = self.backend.take() {
                b.kill();
            }
        }
        if self.backend.is_some() {
            return true;
        }
        self.generation += 1;
        self.proc_cost = 0.0;
        self.stderr_tail.clear();
        let opts = SpawnOpts {
            model: self.model_override.clone(),
            mode: self.mode.arg(),
            resume: self.session_id.clone(),
            prompt_tool: self.prompt_tool,
        };
        match Backend::spawn(&opts, self.generation, self.tx.clone()) {
            Ok(b) => {
                self.backend = Some(b);
                true
            }
            Err(e) => {
                self.push(BlockKind::Notice(
                    format!("Could not start `claude`: {e}. Is Claude Code installed and on PATH?"),
                    Level::Error,
                ));
                false
            }
        }
    }

    fn kill_backend(&mut self) {
        if let Some(mut b) = self.backend.take() {
            b.kill();
        }
        self.generation += 1;
    }

    pub fn send_message(&mut self, text: String, images: Vec<crate::clipboard::Image>) {
        if self.streaming {
            self.queue.push_back((text, images));
            self.toast("Queued — will send when Claude finishes", Level::Info);
            return;
        }
        let i = self.push(BlockKind::User(text.clone()));
        self.fx_queue.push(FxReq::NewBlock(i));
        if self.session_title.is_none() {
            let first = text.lines().next().unwrap_or("").trim();
            self.session_title = Some(util::truncate(first, 60));
        }
        self.scroll = 0.0;
        if !self.ensure_backend() {
            return;
        }
        if let Some(b) = &self.backend {
            b.send_user(&text, &images);
        }
        self.streaming = true;
        self.turn_started = Some(Instant::now());
        self.out_chars = 0;
        self.seq += 1;
        let r = (Instant::now().duration_since(self.started).as_nanos() as usize).wrapping_mul(2654435761);
        self.verb = VERBS[r % VERBS.len()];
        self.stream_map.clear();
    }

    fn interrupt(&mut self) {
        if !self.streaming {
            return;
        }
        if let Some(b) = &self.backend {
            self.seq += 1;
            b.interrupt(self.seq);
            self.interrupt_at = Some(Instant::now());
            self.toast("Interrupting…", Level::Warn);
        } else {
            self.end_turn_interrupted();
        }
    }

    fn end_turn_interrupted(&mut self) {
        for b in &mut self.blocks {
            if let BlockKind::Tool(t) = &mut b.kind
                && t.status == ToolStatus::Running {
                    t.status = ToolStatus::Interrupted;
                    t.finished = Some(Instant::now());
                    b.version += 1;
                }
        }
        if self.streaming {
            self.streaming = false;
            self.push(BlockKind::Notice("Interrupted".into(), Level::Warn));
        }
        self.interrupt_at = None;
        self.modal = match self.modal.take() {
            Some(Modal::Permission { .. } | Modal::Question(_) | Modal::Plan { .. }) => None,
            m => m,
        };
        self.perm_queue.clear();
    }

    /// `/allow <command or rule>`: add an allow rule to this project's `.claude/settings.local.json`,
    /// the same file Claude Code itself writes "don't ask again" rules to.
    fn allow_rule(&mut self, arg: &str) {
        let path = std::path::Path::new(&self.cwd).join(".claude").join("settings.local.json");
        let mut v: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| serde_json::json!({}));
        let arg = arg.trim();
        if arg.is_empty() {
            let rules: Vec<String> = v["permissions"]["allow"]
                .as_array()
                .map(|a| a.iter().filter_map(|r| r.as_str().map(|s| format!("  • {s}"))).collect())
                .unwrap_or_default();
            let msg = if rules.is_empty() {
                "No always-allow rules for this project yet. Add one with /allow <command>, e.g. /allow cargo build"
                    .to_string()
            } else {
                format!("Always allowed in this project ({}):\n{}", path.display(), rules.join("\n"))
            };
            self.push(BlockKind::Notice(msg, Level::Info));
            return;
        }
        let rule = rule_from_arg(arg);
        if !v["permissions"].is_object() {
            v["permissions"] = serde_json::json!({});
        }
        if !v["permissions"]["allow"].is_array() {
            v["permissions"]["allow"] = serde_json::json!([]);
        }
        let list = v["permissions"]["allow"].as_array_mut().expect("just set");
        if list.iter().any(|r| r.as_str() == Some(&rule)) {
            self.toast(format!("{rule} is already allowed"), Level::Info);
            return;
        }
        list.push(Value::String(rule.clone()));
        let saved = path.parent().map(std::fs::create_dir_all).transpose().is_ok()
            && serde_json::to_string_pretty(&v).is_ok_and(|s| std::fs::write(&path, s + "\n").is_ok());
        if saved {
            // restart the CLI on the next message so it picks the rule up
            self.needs_respawn = true;
            self.toast(format!("Always allowing {rule} in this project"), Level::Success);
        } else {
            self.toast(format!("Couldn't write {}", path.display()), Level::Error);
        }
    }

    fn answer_permission(&mut self, choice: usize) {
        let Some(Modal::Permission { request_id, tool, input, suggestions, .. }) = self.modal.take() else { return };
        let allow = choice < 2;
        let updates = if choice == 1 { persistent_updates(&suggestions) } else { Vec::new() };
        if choice == 1 {
            if updates.is_empty() {
                // the CLI offered no rule: remember the whole tool for this chat
                self.allowed_tools.insert(tool.clone());
                self.toast(format!("Always allowing {tool} this chat"), Level::Success);
            } else {
                let what = always_label(&tool, &suggestions);
                self.toast(format!("Always allowing {what} in this project"), Level::Success);
                if let Some(m) = updates.iter().find(|u| u["type"] == "setMode").and_then(|u| u["mode"].as_str()) {
                    if let Some(m) = PermMode::parse(m) {
                        self.mode = m;
                    }
                }
            }
        }
        if let Some(b) = &self.backend {
            if updates.is_empty() {
                b.permission(&request_id, allow, &input);
            } else {
                b.control_success(
                    &request_id,
                    serde_json::json!({ "behavior": "allow", "updatedInput": input, "updatedPermissions": updates }),
                );
            }
        }
        if allow && tool == "EnterPlanMode" {
            // Claude switched itself into plan mode; mirror it without a restart
            self.mode = PermMode::Plan;
        }
        if let Some((rid, t, inp, sug)) = self.perm_queue.pop_front() {
            self.show_permission(rid, t, inp, sug);
        }
    }

    /// Answer an `ExitPlanMode` review: 0 = go, auto-accept edits; 1 = go, ask before edits; 2 = keep planning.
    fn plan_outcome(&mut self, choice: usize) {
        let Some(Modal::Plan { request_id, input, feedback, .. }) = self.modal.take() else { return };
        self.seq += 1;
        if let Some(b) = &self.backend {
            if choice < 2 {
                let mode = if choice == 0 { PermMode::AcceptEdits } else { PermMode::Default };
                b.control_success(
                    &request_id,
                    serde_json::json!({
                        "behavior": "allow",
                        "updatedInput": input,
                        "updatedPermissions": [{ "type": "setMode", "mode": mode.arg(), "destination": "session" }]
                    }),
                );
                b.set_mode_live(self.seq, mode.arg());
                // the running process already switched; no restart needed
                self.mode = mode;
                self.toast(format!("Plan approved · {} {}", mode.glyph(), mode.label()), Level::Success);
            } else {
                let fb = feedback.trim();
                let msg = if fb.is_empty() {
                    "The user wants to keep planning; the plan was not approved. Ask what they'd like to change.".to_string()
                } else {
                    format!("The user wants to keep planning; the plan was not approved. Their feedback: {fb}")
                };
                b.control_success(&request_id, serde_json::json!({ "behavior": "deny", "message": msg }));
                self.toast("Keep planning", Level::Info);
            }
        }
        if let Some((rid, t, inp, sug)) = self.perm_queue.pop_front() {
            self.show_permission(rid, t, inp, sug);
        }
    }

    /// Desktop notification, only when the terminal isn't focused.
    fn notify_away(&self, title: &str, body: &str) {
        if !self.focused {
            util::notify(title, body);
        }
    }

    fn question_outcome(&mut self, out: QOutcome) {
        match out {
            QOutcome::Nothing => return,
            QOutcome::Submit | QOutcome::Cancel => {}
        }
        let Some(Modal::Question(q)) = self.modal.take() else { return };
        if let Some(b) = &self.backend {
            match out {
                QOutcome::Submit => {
                    let mut input = q.input.clone();
                    input["answers"] = q.answers();
                    b.permission(&q.request_id, true, &input);
                }
                _ => b.permission(&q.request_id, false, &q.input),
            }
        }
        if let Some((rid, t, inp, sug)) = self.perm_queue.pop_front() {
            self.show_permission(rid, t, inp, sug);
        }
    }

    fn show_permission(&mut self, request_id: String, tool: String, input: Value, suggestions: Value) {
        if matches!(self.modal, Some(Modal::Permission { .. } | Modal::Question(_) | Modal::Plan { .. })) {
            self.perm_queue.push_back((request_id, tool, input, suggestions));
            return;
        }
        if tool == "ExitPlanMode" {
            self.notify_away("Claude's plan is ready", "Review it to start coding");
            self.modal = None;
            util::bell();
            self.open_modal(Modal::Plan { request_id, input, sel: 0, scroll: 0, feedback: String::new() });
            return;
        }
        if tool == "AskUserQuestion" {
            match QuestionState::parse(request_id.clone(), input.clone()) {
                Some(q) => {
                    let first = q.qs[0].question.clone();
                    let more = if q.qs.len() > 1 { format!(" (+{} more)", q.qs.len() - 1) } else { String::new() };
                    self.notify_away("Claude has a question", &format!("{first}{more}"));
                    self.modal = None;
                    util::bell();
                    self.open_modal(Modal::Question(Box::new(q)));
                    return;
                }
                None => {
                    // malformed input: let the tool itself report the error
                    if let Some(b) = &self.backend {
                        b.permission(&request_id, true, &input);
                    }
                    return;
                }
            }
        }
        if self.allowed_tools.contains(&tool) {
            if let Some(b) = &self.backend {
                b.permission(&request_id, true, &input);
            }
            return;
        }
        let what = crate::ui::blocks::tool_arg(&tool, &input, &self.cwd);
        let name = crate::ui::blocks::display_name(&tool);
        let body = if what.is_empty() { name } else { format!("{name}: {}", util::truncate(&what, 120)) };
        self.notify_away("Claude needs permission", &body);
        self.modal = None;
        util::bell();
        self.open_modal(Modal::Permission { request_id, tool, input, suggestions, sel: 0 });
    }

    // ───────────────────────── protocol ─────────────────────────

    fn handle_json(&mut self, v: Value) {
        let parent = v.get("parent_tool_use_id").and_then(|p| p.as_str()).map(String::from);
        match v["type"].as_str().unwrap_or("") {
            "system" => match v["subtype"].as_str() {
                Some("init") => {
                    if let Some(id) = v["session_id"].as_str() {
                        self.session_id = Some(id.to_string());
                    }
                    if let Some(m) = v["model"].as_str() {
                        self.active_model = Some(m.to_string());
                    }
                }
                Some("compact_boundary") => {
                    self.push(BlockKind::Notice("Conversation compacted".into(), Level::Info));
                }
                _ => {}
            },
            "stream_event" => {
                if let Some(p) = parent {
                    return self.sub_event(&p, None);
                }
                self.stream_event(&v["event"]);
            }
            "assistant" => {
                if let Some(p) = parent {
                    return self.sub_event(&p, Some(&v["message"]));
                }
                self.assistant_message(&v["message"]);
            }
            "user" => {
                if parent.is_some() {
                    return;
                }
                if let Some(arr) = v["message"]["content"].as_array() {
                    for b in arr {
                        if b["type"] == "tool_result" {
                            let id = b["tool_use_id"].as_str().unwrap_or("");
                            let text = sessions::result_text(&b["content"]);
                            let err = b["is_error"].as_bool() == Some(true);
                            if let Some(i) = self.find_tool(id) {
                                if let BlockKind::Tool(t) = &mut self.blocks[i].kind {
                                    t.result = Some(text);
                                    t.status = if err { ToolStatus::Error } else { ToolStatus::Done };
                                    t.finished = Some(Instant::now());
                                }
                                self.blocks[i].touch();
                                self.fx_queue.push(FxReq::ToolDone(i));
                            }
                        }
                    }
                }
            }
            "result" => self.on_result(&v),
            "rate_limit_event" => {
                for w in self.usage.apply(&v["rate_limit_info"]) {
                    let pct = (w.used * 100.0).round();
                    let reset = w.reset_text().map(|r| format!(" · {r}")).unwrap_or_default();
                    if w.status == "rejected" {
                        self.toast(format!("{} limit reached{reset}", w.short()), Level::Error);
                    } else {
                        self.toast(format!("{} usage at {pct}%{reset}", w.short()), Level::Warn);
                    }
                }
            }
            "control_request" => {
                let rid = v["request_id"].as_str().unwrap_or("").to_string();
                let req = &v["request"];
                match req["subtype"].as_str() {
                    Some("can_use_tool") => {
                        let tool = req["tool_name"].as_str().unwrap_or("tool").to_string();
                        self.show_permission(rid, tool, req["input"].clone(), req["permission_suggestions"].clone());
                    }
                    _ => {
                        if let Some(b) = &self.backend {
                            b.control_error(&rid, "unsupported by phosphor");
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn find_tool(&self, id: &str) -> Option<usize> {
        self.blocks.iter().rposition(|b| matches!(&b.kind, BlockKind::Tool(t) if t.id == id))
    }

    fn sub_event(&mut self, parent: &str, msg: Option<&Value>) {
        let Some(msg) = msg else { return };
        let Some(i) = self.find_tool(parent) else { return };
        if let Some(arr) = msg["content"].as_array() {
            for b in arr {
                if b["type"] == "tool_use" {
                    let name = b["name"].as_str().unwrap_or("tool");
                    let arg = crate::ui::blocks::tool_arg(name, &b["input"], &self.cwd);
                    if let BlockKind::Tool(t) = &mut self.blocks[i].kind {
                        t.sub_steps += 1;
                        t.sub_last = Some(format!("{name} {}", util::truncate(&arg, 50)));
                    }
                    self.blocks[i].touch();
                }
            }
        }
    }

    fn stream_event(&mut self, ev: &Value) {
        match ev["type"].as_str().unwrap_or("") {
            "message_start" => {
                self.stream_map.clear();
                if let Some(id) = ev["message"]["id"].as_str() {
                    self.streamed_ids.insert(id.to_string());
                }
                let u = &ev["message"]["usage"];
                let ctx = u["input_tokens"].as_u64().unwrap_or(0)
                    + u["cache_creation_input_tokens"].as_u64().unwrap_or(0)
                    + u["cache_read_input_tokens"].as_u64().unwrap_or(0);
                if ctx > 0 {
                    self.ctx_tokens = ctx;
                }
            }
            "content_block_start" => {
                let idx = ev["index"].as_u64().unwrap_or(0);
                let cb = &ev["content_block"];
                let kind = match cb["type"].as_str().unwrap_or("") {
                    "text" => BlockKind::Assistant(cb["text"].as_str().unwrap_or("").to_string()),
                    "thinking" => BlockKind::Thinking(cb["thinking"].as_str().unwrap_or("").to_string()),
                    "tool_use" | "server_tool_use" => BlockKind::Tool(ToolCall::new(
                        cb["id"].as_str().unwrap_or("").to_string(),
                        cb["name"].as_str().unwrap_or("tool").to_string(),
                        true,
                    )),
                    _ => return,
                };
                let i = self.push(kind);
                self.stream_map.insert(idx, i);
                self.fx_queue.push(FxReq::NewBlock(i));
            }
            "content_block_delta" => {
                let idx = ev["index"].as_u64().unwrap_or(0);
                let Some(&i) = self.stream_map.get(&idx) else { return };
                let d = &ev["delta"];
                let b = &mut self.blocks[i];
                match (&mut b.kind, d["type"].as_str().unwrap_or("")) {
                    (BlockKind::Assistant(t), "text_delta") => {
                        let s = d["text"].as_str().unwrap_or("");
                        self.out_chars += s.len();
                        t.push_str(s);
                    }
                    (BlockKind::Thinking(t), "thinking_delta") => {
                        let s = d["thinking"].as_str().unwrap_or("");
                        self.out_chars += s.len();
                        t.push_str(s);
                    }
                    (BlockKind::Tool(t), "input_json_delta") => {
                        let s = d["partial_json"].as_str().unwrap_or("");
                        self.out_chars += s.len();
                        t.partial.push_str(s);
                    }
                    _ => {}
                }
                b.touch();
            }
            "content_block_stop" => {
                let idx = ev["index"].as_u64().unwrap_or(0);
                if let Some(&i) = self.stream_map.get(&idx) {
                    if let BlockKind::Tool(t) = &mut self.blocks[i].kind
                        && let Ok(v) = serde_json::from_str::<Value>(&t.partial) {
                            t.input = v;
                        }
                    self.blocks[i].touch();
                }
            }
            _ => {}
        }
    }

    fn assistant_message(&mut self, msg: &Value) {
        let id = msg["id"].as_str().unwrap_or("");
        let Some(arr) = msg["content"].as_array() else { return };
        let streamed = !id.is_empty() && self.streamed_ids.contains(id);
        for b in arr {
            match b["type"].as_str().unwrap_or("") {
                "tool_use" | "server_tool_use" => {
                    let tid = b["id"].as_str().unwrap_or("");
                    if let Some(i) = self.find_tool(tid) {
                        if let BlockKind::Tool(t) = &mut self.blocks[i].kind {
                            t.input = b["input"].clone();
                        }
                        self.blocks[i].touch();
                    } else {
                        let mut tc = ToolCall::new(tid.to_string(), b["name"].as_str().unwrap_or("tool").into(), true);
                        tc.input = b["input"].clone();
                        let i = self.push(BlockKind::Tool(tc));
                        self.fx_queue.push(FxReq::NewBlock(i));
                    }
                }
                "text" if !streamed => {
                    let t = b["text"].as_str().unwrap_or("").to_string();
                    if !t.trim().is_empty() {
                        let i = self.push(BlockKind::Assistant(t));
                        self.fx_queue.push(FxReq::NewBlock(i));
                    }
                }
                "thinking" if !streamed => {
                    let t = b["thinking"].as_str().unwrap_or("").to_string();
                    if !t.trim().is_empty() {
                        self.push(BlockKind::Thinking(t));
                    }
                }
                _ => {}
            }
        }
    }

    fn on_result(&mut self, v: &Value) {
        let was_interrupt = self.interrupt_at.take().is_some();
        let secs = v["duration_ms"]
            .as_f64()
            .map(|ms| ms / 1000.0)
            .or_else(|| self.turn_started.map(|t| t.elapsed().as_secs_f64()))
            .unwrap_or(0.0);
        let cost = v["total_cost_usd"].as_f64();
        let turn_cost = cost.map(|c| {
            // the CLI reports a running total per process
            let d = if c >= self.proc_cost { c - self.proc_cost } else { c };
            self.proc_cost = c;
            d
        });
        if let Some(c) = turn_cost {
            self.session_cost += c;
        }
        if let Some(id) = v["session_id"].as_str() {
            self.session_id = Some(id.to_string());
        }
        if was_interrupt {
            self.end_turn_interrupted();
        } else {
            self.streaming = false;
            for b in &mut self.blocks {
                if let BlockKind::Tool(t) = &mut b.kind
                    && t.status == ToolStatus::Running {
                        t.status = ToolStatus::Done;
                        t.finished = Some(Instant::now());
                        b.version += 1;
                    }
            }
            let is_err = v["is_error"].as_bool() == Some(true)
                || v["subtype"].as_str().is_some_and(|s| s != "success");
            if is_err {
                let msg = v["result"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| v["subtype"].as_str().unwrap_or("error").replace('_', " "));
                self.push(BlockKind::Notice(msg, Level::Error));
            }
            if let Some(d) = v["permission_denials"].as_array().filter(|a| !a.is_empty()) {
                let names: HashSet<&str> = d.iter().filter_map(|x| x["tool_name"].as_str()).collect();
                let mut names: Vec<&str> = names.into_iter().collect();
                names.sort();
                self.push(BlockKind::Notice(
                    format!(
                        "Blocked: {} — press shift+tab to change permission mode",
                        names.join(", ")
                    ),
                    Level::Warn,
                ));
            }
            self.push(BlockKind::TurnEnd { secs, cost: turn_cost });
            if secs > 20.0 {
                util::bell();
            }
        }
        self.turn_started = None;
        self.refresh_sessions();
        if let Some((next, images)) = self.queue.pop_front() {
            self.send_message(next, images);
        }
    }

    // ───────────────────────── misc ─────────────────────────

    fn last_response(&self) -> Option<String> {
        let start = self.blocks.iter().rposition(|b| matches!(b.kind, BlockKind::User(_)))?;
        let parts: Vec<&str> = self.blocks[start..]
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Assistant(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    fn copy_last(&mut self) {
        match self.last_response() {
            Some(t) => {
                util::osc52_copy(&t);
                self.toast("Copied last response", Level::Success);
            }
            None => self.toast("Nothing to copy yet", Level::Warn),
        }
    }

    fn export(&mut self) {
        let mut md = String::new();
        md.push_str(&format!("# {}\n\n", self.session_title.as_deref().unwrap_or("Chat")));
        for b in &self.blocks {
            match &b.kind {
                BlockKind::User(t) => md.push_str(&format!("## You\n\n{t}\n\n")),
                BlockKind::Assistant(t) => md.push_str(&format!("{t}\n\n")),
                BlockKind::Tool(t) => md.push_str(&format!(
                    "> **{}** `{}`\n\n",
                    t.name,
                    crate::ui::blocks::tool_arg(&t.name, &t.input, &self.cwd)
                )),
                _ => {}
            }
        }
        let name = format!("phosphor-{}.md", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        let path = self.cwd.join(&name);
        match std::fs::write(&path, md) {
            Ok(_) => self.toast(format!("Exported to {name}"), Level::Success),
            Err(e) => self.toast(format!("Export failed: {e}"), Level::Error),
        }
    }
}

/// Subsequence fuzzy match; higher is better.
pub struct ProjectRow {
    pub path: PathBuf,
    pub name: String,
    pub sub: String,
    pub current: bool,
    /// a typed folder path rather than a known project
    pub typed: bool,
}

/// Picker rows for `query`: a typed folder path first, then fuzzy-matched projects.
pub fn project_rows(list: &[crate::projects::Project], query: &str, cwd: &std::path::Path) -> Vec<ProjectRow> {
    let mut rows = Vec::new();
    if let Some(p) = crate::projects::typed_dir(query) {
        rows.push(ProjectRow {
            name: format!("Open {}", util::shorten_home(&p.to_string_lossy())),
            sub: "folder".into(),
            current: p == cwd,
            typed: true,
            path: p,
        });
    }
    let q = query.to_lowercase();
    let mut scored: Vec<(i32, &crate::projects::Project)> = list
        .iter()
        .filter_map(|p| {
            if q.is_empty() {
                return Some((0, p));
            }
            let name = p.name().to_lowercase();
            let full = p.path.to_string_lossy().to_lowercase();
            let s = fuzzy(&name, &q).map(|s| s + 2000).or_else(|| fuzzy(&full, &q))?;
            Some((s, p))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0)); // stable: keeps recency order on ties
    for (_, p) in scored {
        if rows.iter().any(|r| r.path == p.path) {
            continue;
        }
        let sub = if p.chats == 0 {
            "no chats yet".to_string()
        } else {
            format!("{} chat{} · {}", p.chats, if p.chats == 1 { "" } else { "s" }, util::rel_time(p.last))
        };
        rows.push(ProjectRow { name: p.name(), sub, current: p.path == cwd, typed: false, path: p.path.clone() });
    }
    rows
}

fn fuzzy(hay: &str, needle: &str) -> Option<i32> {
    if hay.contains(needle) {
        return Some(1000 - hay.find(needle).unwrap_or(0) as i32);
    }
    let mut score = 0;
    let mut it = hay.chars().enumerate();
    let mut last = 0usize;
    for c in needle.chars() {
        loop {
            let (i, h) = it.next()?;
            if h == c {
                score += if i == last + 1 { 5 } else { 1 };
                last = i;
                break;
            }
        }
    }
    Some(score)
}

/// `/allow` argument → permission rule. `cargo build` → `Bash(cargo build:*)`;
/// rules (`Bash(git log:*)`) and bare tool names (`WebFetch`) pass through.
fn rule_from_arg(arg: &str) -> String {
    let is_tool = !arg.contains(' ') && arg.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    if arg.contains('(') || is_tool {
        arg.to_string()
    } else {
        format!("Bash({}:*)", arg.trim_end_matches(":*").trim_end_matches('*').trim())
    }
}

/// The CLI's permission suggestions, with rule additions moved to the project's local settings so
/// "always allow" survives this chat (as Claude Code's own "don't ask again" does).
fn persistent_updates(suggestions: &Value) -> Vec<Value> {
    let Some(arr) = suggestions.as_array() else { return Vec::new() };
    arr.iter()
        .map(|u| {
            let mut u = u.clone();
            if u["type"] == "addRules" || u["type"] == "addDirectories" {
                u["destination"] = Value::String("localSettings".into());
            }
            u
        })
        .collect()
}

/// Short description of what "always allow" will allow, from the CLI's suggestions.
pub fn always_label(tool: &str, suggestions: &Value) -> String {
    let mut parts = Vec::new();
    for u in suggestions.as_array().into_iter().flatten() {
        match u["type"].as_str() {
            Some("addRules") | Some("replaceRules") => {
                for r in u["rules"].as_array().into_iter().flatten() {
                    let name = r["toolName"].as_str().unwrap_or(tool);
                    match r["ruleContent"].as_str() {
                        Some(c) if name == "Bash" => parts.push(c.trim_end_matches(":*").trim_end_matches(" *").to_string()),
                        Some(c) => parts.push(format!("{name}({c})")),
                        None => parts.push(name.to_string()),
                    }
                }
            }
            Some("setMode") if u["mode"] == "acceptEdits" => parts.push("edits".into()),
            Some("addDirectories") => {
                for d in u["directories"].as_array().into_iter().flatten() {
                    parts.push(d.as_str().unwrap_or("dir").to_string());
                }
            }
            _ => {}
        }
    }
    if parts.is_empty() { crate::ui::blocks::display_name(tool) } else { parts.join(", ") }
}
