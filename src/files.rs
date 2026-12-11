//! Project file index for `@` mentions.

use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
};

const CAP: usize = 50_000;
const SKIP_DIRS: &[&str] = &["target", "node_modules", "__pycache__", "dist", "build", ".venv", "venv"];

/// Paths relative to `cwd`; directories end with `/`. Uses git (respecting .gitignore) when
/// possible, otherwise a bounded directory walk.
pub fn list(cwd: &Path) -> Vec<String> {
    let mut files = git_files(cwd).unwrap_or_else(|| {
        let mut v = Vec::new();
        walk(cwd, cwd, &mut v);
        v
    });
    files.truncate(CAP);
    let mut dirs = BTreeSet::new();
    for f in &files {
        let mut p = f.as_str();
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            if !dirs.insert(format!("{p}/")) {
                break;
            }
        }
    }
    let mut out: Vec<String> = dirs.into_iter().collect();
    out.extend(files);
    out
}

fn git_files(cwd: &Path) -> Option<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut v: Vec<String> = out
        .stdout
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    v.sort();
    v.dedup();
    Some(v)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= CAP {
            return;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(root, &path, out);
            }
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().into_owned());
        }
    }
}

/// Best matches for `query`, preferring hits in the file name and shorter paths.
pub fn matches<'a>(all: &'a [String], query: &str, limit: usize) -> Vec<&'a str> {
    let q = query.to_lowercase();
    if q.is_empty() {
        // top level first
        let mut top: Vec<&str> = all
            .iter()
            .map(|s| s.as_str())
            .filter(|s| !s.trim_end_matches('/').contains('/'))
            .collect();
        top.sort_by_key(|s| (!s.ends_with('/'), *s));
        top.truncate(limit);
        return top;
    }
    let mut scored: Vec<(i32, &str)> = all
        .iter()
        .filter_map(|p| {
            let lower = p.to_lowercase();
            if lower == q {
                return None;
            }
            let base = lower.trim_end_matches('/').rsplit('/').next().unwrap_or(&lower);
            let mut s = fuzzy(&lower, &q)?;
            if base.starts_with(&q) {
                s += 800;
            } else if base.contains(&q) {
                s += 500;
            }
            // a query that is a path prefix ("src/ui/") should list that folder's contents
            if lower.starts_with(&q) {
                s += 300;
            }
            Some((s - p.len() as i32, p.as_str()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    scored.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn fuzzy(hay: &str, needle: &str) -> Option<i32> {
    if let Some(i) = hay.find(needle) {
        return Some(1000 - i as i32);
    }
    let mut score = 0;
    let mut it = hay.chars().enumerate();
    let mut last = usize::MAX;
    for c in needle.chars() {
        loop {
            let (i, h) = it.next()?;
            if h == c {
                score += if last != usize::MAX && i == last + 1 { 6 } else { 1 };
                last = i;
                break;
            }
        }
    }
    Some(score)
}
