//! Reads Claude Code's saved sessions from ~/.claude/projects.

use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde_json::Value;

use crate::model::{Block, BlockKind, ToolCall, ToolStatus};

#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub modified: SystemTime,
    pub path: PathBuf,
}

pub fn project_dir(cwd: &Path) -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let esc: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    Some(home.join(".claude").join("projects").join(esc))
}

pub fn list(cwd: &Path, limit: usize) -> Vec<SessionInfo> {
    let Some(dir) = project_dir(cwd) else { return vec![] };
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut files: Vec<(PathBuf, SystemTime)> = rd
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let m = e.metadata().ok()?.modified().ok()?;
            Some((e.path(), m))
        })
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files
        .into_iter()
        .take(limit * 2)
        .filter_map(|(path, modified)| {
            let title = extract_title(&path)?;
            let id = path.file_stem()?.to_string_lossy().to_string();
            Some(SessionInfo { id, title, modified, path })
        })
        .take(limit)
        .collect()
}

fn user_text(v: &Value) -> Option<String> {
    if v["isMeta"].as_bool() == Some(true) || v["isSidechain"].as_bool() == Some(true) {
        return None;
    }
    let c = &v["message"]["content"];
    let t = if let Some(s) = c.as_str() {
        s.to_string()
    } else {
        c.as_array()?
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let t = t.trim();
    if t.is_empty() || t.starts_with('<') {
        return None;
    }
    Some(t.to_string())
}

fn extract_title(path: &Path) -> Option<String> {
    let f = File::open(path).ok()?;
    let mut first: Option<String> = None;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        if line.contains("\"type\":\"ai-title\"") {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && let Some(t) = v["aiTitle"].as_str() {
                    return Some(t.to_string());
                }
        } else if first.is_none() && line.contains("\"type\":\"user\"")
            && let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["type"] == "user" {
                    first = user_text(&v).map(|t| t.lines().next().unwrap_or("").to_string());
                }
    }
    first
}

pub fn result_text(c: &Value) -> String {
    if let Some(s) = c.as_str() {
        return s.to_string();
    }
    if let Some(arr) = c.as_array() {
        return arr
            .iter()
            .map(|b| {
                if b["type"] == "text" {
                    b["text"].as_str().unwrap_or("").to_string()
                } else if b["type"] == "image" {
                    "[image]".to_string()
                } else {
                    String::new()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    String::new()
}

pub fn load(path: &Path) -> Vec<Block> {
    let Ok(f) = File::open(path) else { return vec![] };
    let mut blocks: Vec<Block> = Vec::new();
    let mut tools: HashMap<String, usize> = HashMap::new();
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let is_user = line.contains("\"type\":\"user\"");
        let is_asst = line.contains("\"type\":\"assistant\"");
        if !is_user && !is_asst {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        match v["type"].as_str() {
            Some("user") => {
                if let Some(arr) = v["message"]["content"].as_array() {
                    for b in arr {
                        if b["type"] == "tool_result" {
                            let id = b["tool_use_id"].as_str().unwrap_or("");
                            if let Some(&i) = tools.get(id)
                                && let BlockKind::Tool(t) = &mut blocks[i].kind {
                                    t.result = Some(result_text(&b["content"]));
                                    if b["is_error"].as_bool() == Some(true) {
                                        t.status = ToolStatus::Error;
                                    }
                                }
                        }
                    }
                }
                if let Some(t) = user_text(&v) {
                    blocks.push(Block::new(BlockKind::User(t)));
                }
            }
            Some("assistant") => {
                let Some(arr) = v["message"]["content"].as_array() else { continue };
                for b in arr {
                    match b["type"].as_str() {
                        Some("text") => {
                            let t = b["text"].as_str().unwrap_or("").to_string();
                            if !t.trim().is_empty() {
                                blocks.push(Block::new(BlockKind::Assistant(t)));
                            }
                        }
                        Some("thinking") => {
                            let t = b["thinking"].as_str().unwrap_or("").to_string();
                            if !t.trim().is_empty() {
                                blocks.push(Block::new(BlockKind::Thinking(t)));
                            }
                        }
                        Some("tool_use") => {
                            let mut tc = ToolCall::new(
                                b["id"].as_str().unwrap_or("").to_string(),
                                b["name"].as_str().unwrap_or("tool").to_string(),
                                false,
                            );
                            tc.input = b["input"].clone();
                            tools.insert(tc.id.clone(), blocks.len());
                            blocks.push(Block::new(BlockKind::Tool(tc)));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    blocks
}
