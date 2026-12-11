use std::time::Instant;

use ratatui::text::Line;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolStatus {
    Running,
    Done,
    Error,
    Interrupted,
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub partial: String,
    pub result: Option<String>,
    pub status: ToolStatus,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub sub_steps: u32,
    pub sub_last: Option<String>,
}

impl ToolCall {
    pub fn new(id: String, name: String, running: bool) -> Self {
        Self {
            id,
            name,
            input: Value::Null,
            partial: String::new(),
            result: None,
            status: if running { ToolStatus::Running } else { ToolStatus::Done },
            started: Instant::now(),
            finished: None,
            sub_steps: 0,
            sub_last: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum BlockKind {
    User(String),
    Assistant(String),
    Thinking(String),
    Tool(ToolCall),
    Notice(String, Level),
    TurnEnd { secs: f64, cost: Option<f64> },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CacheKey {
    pub width: u16,
    pub theme: usize,
    pub expanded: bool,
    pub version: u64,
    pub frame: u64,
    pub header: bool,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: BlockKind,
    pub version: u64,
    pub expanded: bool,
    pub cache: Option<(CacheKey, Vec<Line<'static>>)>,
}

impl Block {
    pub fn new(kind: BlockKind) -> Self {
        Self { kind, version: 0, expanded: false, cache: None }
    }

    pub fn touch(&mut self) {
        self.version += 1;
    }

    pub fn is_running_tool(&self) -> bool {
        matches!(&self.kind, BlockKind::Tool(t) if t.status == ToolStatus::Running)
    }
}
