mod app;
mod clipboard;
mod files;
mod projects;
mod backend;
mod config;
mod input;
mod markdown;
mod model;
mod sessions;
mod system_theme;
mod theme;
mod ui;
mod usage;
mod util;

use std::time::{Duration, Instant};

use crossterm::{
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange,
        EnableMouseCapture, EventStream,
        KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{supports_keyboard_enhancement, BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use futures::StreamExt;
use ratatui::DefaultTerminal;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

use app::{App, AppEvent, Args, PermMode};

const USAGE: &str = "\
phosphor — a pretty terminal front-end for Claude Code

USAGE:
    phosphor [OPTIONS] [FOLDER]

    FOLDER                   Open this project folder (default: the current folder)

OPTIONS:
    -p, --projects           Start in the project picker
    -c, --continue           Continue the most recent chat in this folder
    -r, --resume <ID>        Resume a chat by session id
    -m, --model <MODEL>      Model to use (alias or full id)
        --mode <MODE>        Permission mode: default | acceptEdits | plan | bypassPermissions
    -h, --help               Show this help

ENVIRONMENT:
    PHOSPHOR_CLAUDE_BIN       Path to the claude binary (default: claude)
    PHOSPHOR_NO_PROMPT_TOOL   Disable interactive permission prompts
";

fn parse_args() -> Option<Args> {
    let mut a = Args { resume: None, continue_last: false, model: None, mode: None, pick_project: false };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return None,
            "-c" | "--continue" => a.continue_last = true,
            "-p" | "--projects" => a.pick_project = true,
            "-r" | "--resume" => a.resume = it.next(),
            "-m" | "--model" => a.model = it.next(),
            "--mode" => a.mode = it.next().and_then(|m| PermMode::parse(&m)),
            other if !other.starts_with('-') => {
                let dir = projects::typed_dir(other)
                    .or_else(|| std::fs::canonicalize(other).ok().filter(|p| p.is_dir()));
                match dir {
                    Some(d) => {
                        if let Err(e) = std::env::set_current_dir(&d) {
                            eprintln!("can't open {other}: {e}");
                            return None;
                        }
                    }
                    None => {
                        eprintln!("not a folder: {other}\n");
                        return None;
                    }
                }
            }
            other => {
                eprintln!("unknown argument: {other}\n");
                return None;
            }
        }
    }
    Some(a)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(args) = parse_args() else {
        print!("{USAGE}");
        return Ok(());
    };
    markdown::prewarm();
    let (tx, mut rx) = unbounded_channel::<AppEvent>();
    system_theme::watch(tx.clone());
    let mut app = App::new(tx, config::Config::load(), args);

    let mut terminal = ratatui::init();
    let mut out = std::io::stdout();
    let kb = matches!(supports_keyboard_enhancement(), Ok(true));
    let _ = execute!(out, EnableMouseCapture, EnableBracketedPaste, EnableFocusChange);
    if kb {
        let _ = execute!(
            out,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }

    let res = run(&mut terminal, &mut app, &mut rx).await;

    if kb {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableMouseCapture, DisableBracketedPaste, DisableFocusChange);
    ratatui::restore();
    if let Some(id) = &app.session_id {
        println!("\x1b[2mResume this chat with: phosphor --resume {id}\x1b[0m");
    }
    res
}

async fn run(terminal: &mut DefaultTerminal, app: &mut App, rx: &mut UnboundedReceiver<AppEvent>) -> anyhow::Result<()> {
    let mut events = EventStream::new();
    let mut last = Instant::now();
    let frame = Duration::from_millis(14);
    loop {
        let now = Instant::now();
        let dt = now - last;
        last = now;
        app.tick(dt);
        // Synchronized output: the terminal presents only the finished frame, so the
        // cursor never visibly jumps between cells mid-draw (no cursor-trail "laser show").
        let _ = execute!(std::io::stdout(), BeginSynchronizedUpdate);
        let drawn = terminal.draw(|f| ui::draw(f, app, dt));
        let _ = execute!(std::io::stdout(), EndSynchronizedUpdate);
        drawn?;
        app.after_draw();
        if app.quit {
            break;
        }

        let wait = if app.animating() { frame } else { Duration::from_millis(250) };
        tokio::select! {
            ev = events.next() => match ev {
                Some(Ok(ev)) => app.on_event(ev),
                Some(Err(e)) => return Err(e.into()),
                None => break,
            },
            Some(ev) = rx.recv() => app.on_app_event(ev),
            _ = tokio::time::sleep(wait) => {}
        }
        // cap the frame rate while streaming; batch everything that arrived meanwhile
        let since = last.elapsed();
        if since < frame {
            tokio::time::sleep(frame - since).await;
        }
        while let Ok(ev) = rx.try_recv() {
            app.on_app_event(ev);
        }
    }
    Ok(())
}
