//! Projects: every folder you've used Claude Code in, found from ~/.claude/projects,
//! plus folders opened through phosphor (kept in the config).

use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Debug)]
pub struct Project {
    pub path: PathBuf,
    pub last: SystemTime,
    pub chats: usize,
}

impl Project {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
}

/// The real folder a session ran in (the `cwd` field of its first entries).
fn session_cwd(path: &Path) -> Option<PathBuf> {
    let f = File::open(path).ok()?;
    for line in BufReader::new(f).lines().take(60).map_while(Result::ok) {
        if let Some(i) = line.find("\"cwd\":\"") {
            let rest = &line[i + 7..];
            let end = rest.find('"')?;
            return Some(PathBuf::from(rest[..end].replace("\\\\", "\\")));
        }
    }
    None
}

fn hidden(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.starts_with("/tmp") || s.contains("/.cache/") || s.contains("scratchpad")
}

/// Projects sorted by most recently used. `extra` are folders opened in phosphor
/// that may not have any chats yet.
pub fn discover(extra: &[String]) -> Vec<Project> {
    let mut by_path: HashMap<PathBuf, Project> = HashMap::new();
    if let Some(root) = dirs::home_dir().map(|h| h.join(".claude").join("projects"))
        && let Ok(rd) = std::fs::read_dir(root)
    {
        for dir in rd.flatten() {
            let Ok(files) = std::fs::read_dir(dir.path()) else { continue };
            let mut chats: Vec<(PathBuf, SystemTime)> = files
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
                .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
                .collect();
            if chats.is_empty() {
                continue;
            }
            chats.sort_by_key(|c| std::cmp::Reverse(c.1));
            let Some(cwd) = chats.iter().take(5).find_map(|(p, _)| session_cwd(p)) else { continue };
            if hidden(&cwd) || !cwd.is_dir() {
                continue;
            }
            let e = by_path.entry(cwd.clone()).or_insert(Project { path: cwd, last: SystemTime::UNIX_EPOCH, chats: 0 });
            e.chats += chats.len();
            e.last = e.last.max(chats[0].1);
        }
    }
    for s in extra {
        let p = PathBuf::from(s);
        if p.is_dir() {
            by_path.entry(p.clone()).or_insert(Project { path: p, last: SystemTime::UNIX_EPOCH, chats: 0 });
        }
    }
    let mut v: Vec<Project> = by_path.into_values().collect();
    // phosphor-opened folders keep their order (most recent first) among the chat-less ones
    let rank = |p: &Project| extra.iter().position(|e| Path::new(e) == p.path).unwrap_or(usize::MAX);
    v.sort_by(|a, b| b.last.cmp(&a.last).then(rank(a).cmp(&rank(b))));
    v
}

/// Expand `~` and resolve a typed folder path; `None` unless it's an existing directory.
pub fn typed_dir(q: &str) -> Option<PathBuf> {
    let q = q.trim();
    if !(q.starts_with('/') || q.starts_with('~') || q.starts_with('.')) {
        return None;
    }
    let p = match q.strip_prefix('~') {
        Some(rest) => dirs::home_dir()?.join(rest.trim_start_matches('/')),
        None => PathBuf::from(q),
    };
    let p = std::fs::canonicalize(p).ok()?;
    p.is_dir().then_some(p)
}
