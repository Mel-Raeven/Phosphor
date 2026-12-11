use std::{path::Path, time::Instant};

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;

use crate::{
    markdown::{self, Piece},
    model::{Block, BlockKind, Level, ToolCall, ToolStatus},
    theme::{mix, Theme},
    util::{clean_output, fill_line, fmt_secs, line_width, sw, truncate, truncate_line},
};

pub const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn rel(p: &str, cwd: &Path) -> String {
    let cwd_s = cwd.to_string_lossy();
    if let Some(r) = p.strip_prefix(cwd_s.as_ref()) {
        return r.trim_start_matches('/').to_string();
    }
    crate::util::shorten_home(p)
}

pub fn display_name(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("mcp__") {
        let mut parts = rest.splitn(2, "__");
        let server = parts.next().unwrap_or("");
        let tool = parts.next().unwrap_or("");
        return format!("{server} · {tool}");
    }
    name.to_string()
}

pub fn tool_icon(name: &str) -> &'static str {
    match name {
        "Bash" | "BashOutput" | "KillShell" => "❯",
        "Read" => "◱",
        "Write" => "✎",
        "Edit" | "MultiEdit" | "NotebookEdit" => "✎",
        "Grep" | "Glob" => "⌕",
        "WebFetch" | "WebSearch" => "◍",
        "Task" | "Agent" => "◈",
        "TodoWrite" => "☰",
        n if n.starts_with("mcp__") => "⬡",
        _ => "◆",
    }
}

pub fn tool_arg(name: &str, input: &Value, cwd: &Path) -> String {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    match name {
        "Bash" => s("command").lines().next().unwrap_or("").to_string(),
        "Read" | "Write" | "Edit" | "MultiEdit" => rel(&s("file_path"), cwd),
        "NotebookEdit" => rel(&s("notebook_path"), cwd),
        "Grep" => {
            let path = s("path");
            if path.is_empty() {
                format!("\"{}\"", s("pattern"))
            } else {
                format!("\"{}\" in {}", s("pattern"), rel(&path, cwd))
            }
        }
        "Glob" => s("pattern"),
        "WebFetch" => s("url"),
        "WebSearch" => s("query"),
        "Task" | "Agent" => s("description"),
        "TodoWrite" => String::new(),
        _ => {
            if input.is_null() {
                String::new()
            } else {
                let mut j = input.to_string();
                if j == "{}" {
                    j.clear();
                }
                j
            }
        }
    }
}

fn plain(s: impl Into<String>, st: Style) -> Line<'static> {
    Line::from(Span::styled(s.into(), st))
}

/// Render a block into lines at width `w`.
pub fn render(b: &Block, header: bool, w: usize, th: &Theme, expanded: bool, now: Instant, cwd: &Path) -> Vec<Line<'static>> {
    match &b.kind {
        BlockKind::User(text) => user_bubble(text, w, th),
        BlockKind::Assistant(text) => {
            let mut out = Vec::new();
            if header {
                out.push(Line::from(vec![
                    Span::styled("✻ ", Style::default().fg(th.accent).add_modifier(Modifier::BOLD)),
                    Span::styled("Claude", Style::default().fg(th.text).add_modifier(Modifier::BOLD)),
                ]));
            }
            for l in markdown::render(text, w.saturating_sub(2), th) {
                let mut spans = vec![Span::raw("  ")];
                spans.extend(l.spans);
                out.push(Line::from(spans));
            }
            out
        }
        BlockKind::Thinking(text) => {
            let st = Style::default().fg(th.muted).add_modifier(Modifier::ITALIC);
            let mut out = vec![];
            let n = text.lines().count();
            let head = if expanded { "▾" } else { "▸" };
            let mut spans = vec![
                Span::styled(format!("  {head} "), Style::default().fg(th.faint)),
                Span::styled("∴ Thinking", st),
            ];
            if !expanded {
                let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                spans.push(Span::styled(
                    format!("  {}", truncate(first, w.saturating_sub(18))),
                    Style::default().fg(th.faint).add_modifier(Modifier::ITALIC),
                ));
            } else {
                spans.push(Span::styled(format!("  {n} lines"), Style::default().fg(th.faint)));
            }
            out.push(Line::from(spans));
            if expanded {
                let pre: Vec<Piece> = vec![("    │ ".into(), Style::default().fg(th.faint))];
                out.extend(markdown::wrap(&[(text.clone(), st)], w, &pre, &pre));
            }
            out
        }
        BlockKind::Tool(t) => tool_card(t, w, th, expanded, now, cwd),
        BlockKind::Notice(text, level) => {
            let (icon, color) = match level {
                Level::Info => ("ℹ", th.info),
                Level::Success => ("✓", th.success),
                Level::Warn => ("⚠", th.warning),
                Level::Error => ("✗", th.error),
            };
            let pre = vec![(format!("  {icon} "), Style::default().fg(color).add_modifier(Modifier::BOLD))];
            let rest = vec![("    ".to_string(), Style::default())];
            markdown::wrap(&[(text.clone(), Style::default().fg(color))], w, &pre, &rest)
        }
        BlockKind::TurnEnd { secs, cost } => {
            let mut s = format!("✓ {}", fmt_secs(*secs));
            if let Some(c) = cost {
                s.push_str(&format!(" · ${c:.4}"));
            }
            let pad = w.saturating_sub(sw(&s) + 1);
            vec![Line::from(vec![
                Span::raw(" ".repeat(pad)),
                Span::styled(s, Style::default().fg(th.faint)),
            ])]
        }
    }
}

fn user_bubble(text: &str, w: usize, th: &Theme) -> Vec<Line<'static>> {
    let max_bw = (w * 4 / 5).clamp(16.min(w), w);
    let inner_max = max_bw.saturating_sub(4).max(4);
    let st = Style::default().fg(th.text).bg(th.user_bg);
    // `[Image #n]` attachment tags get the accent colour
    let tag = st.fg(th.accent).add_modifier(Modifier::BOLD);
    let mut pieces = Vec::new();
    let mention = st.fg(th.accent2);
    let mut plain = String::new();
    let mut rest = text.trim_end();
    while let Some(c) = rest.chars().next() {
        let at_word_start = plain.is_empty() || plain.ends_with(char::is_whitespace);
        if let Some(r) = rest.strip_prefix("[Image #")
            && let Some(j) = r.find(']')
        {
            if !plain.is_empty() {
                pieces.push((std::mem::take(&mut plain), st));
            }
            pieces.push((format!("▣ Image #{}", &r[..j]), tag));
            rest = &r[j + 1..];
        } else if c == '@' && at_word_start && rest.len() > 1 {
            // `@path` file mention, up to the next whitespace
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            if !plain.is_empty() {
                pieces.push((std::mem::take(&mut plain), st));
            }
            pieces.push((rest[..end].to_string(), mention));
            rest = &rest[end..];
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        pieces.push((plain, st));
    }
    let wrapped = markdown::wrap(&pieces, inner_max, &[], &[]);
    let cw = wrapped.iter().map(line_width).max().unwrap_or(0).max(1);
    let bw = cw + 4;
    let pad = " ".repeat(w.saturating_sub(bw));
    let edge = Style::default().fg(th.user_bg);
    let bg = Style::default().bg(th.user_bg);
    let mut out = vec![Line::from(vec![
        Span::raw(pad.clone()),
        Span::styled(format!("▗{}▖", "▄".repeat(bw - 2)), edge),
    ])];
    for l in wrapped {
        let mut spans = vec![Span::raw(pad.clone()), Span::styled("  ", bg)];
        let lw = line_width(&l);
        spans.extend(l.spans);
        spans.push(Span::styled(" ".repeat(cw - lw.min(cw) + 2), bg));
        out.push(Line::from(spans));
    }
    out.push(Line::from(vec![
        Span::raw(pad),
        Span::styled(format!("▝{}▘", "▀".repeat(bw - 2)), edge),
    ]));
    out
}

fn status_glyph(t: &ToolCall, th: &Theme, now: Instant) -> Span<'static> {
    match t.status {
        ToolStatus::Running => {
            let i = (now.duration_since(t.started).as_millis() / 80) as usize % SPINNER.len();
            Span::styled(SPINNER[i], Style::default().fg(th.accent).add_modifier(Modifier::BOLD))
        }
        ToolStatus::Done => Span::styled("✓", Style::default().fg(th.success).add_modifier(Modifier::BOLD)),
        ToolStatus::Error => Span::styled("✗", Style::default().fg(th.error).add_modifier(Modifier::BOLD)),
        ToolStatus::Interrupted => Span::styled("■", Style::default().fg(th.warning)),
    }
}

fn diff_lines(old: &str, new: &str, th: &Theme, inner: usize) -> Vec<Line<'static>> {
    let del_bg = mix(th.bg, th.error, 0.16);
    let add_bg = mix(th.bg, th.success, 0.16);
    let mut out = Vec::new();
    for l in old.lines() {
        out.push(fill_line(
            Line::from(vec![
                Span::styled("- ", Style::default().fg(th.error).bg(del_bg)),
                Span::styled(l.replace('\t', "    "), Style::default().fg(mix(th.text, th.error, 0.35)).bg(del_bg)),
            ]),
            inner,
            Style::default().bg(del_bg),
        ));
    }
    for l in new.lines() {
        out.push(fill_line(
            Line::from(vec![
                Span::styled("+ ", Style::default().fg(th.success).bg(add_bg)),
                Span::styled(l.replace('\t', "    "), Style::default().fg(mix(th.text, th.success, 0.35)).bg(add_bg)),
            ]),
            inner,
            Style::default().bg(add_bg),
        ));
    }
    out
}

fn output_lines(text: &str, th: &Theme, inner: usize, limit: usize, color: Color) -> Vec<Line<'static>> {
    let cleaned = clean_output(text);
    let lines: Vec<&str> = cleaned.trim_end().lines().collect();
    let mut out = Vec::new();
    if lines.is_empty() || (lines.len() == 1 && lines[0].trim().is_empty()) {
        out.push(Line::from(vec![
            Span::styled("⎿ ", Style::default().fg(th.faint)),
            Span::styled("(no output)", Style::default().fg(th.faint).add_modifier(Modifier::ITALIC)),
        ]));
        return out;
    }
    for (i, l) in lines.iter().take(limit).enumerate() {
        let pre = if i == 0 { "⎿ " } else { "  " };
        out.push(truncate_line(
            Line::from(vec![
                Span::styled(pre, Style::default().fg(th.faint)),
                Span::styled(l.to_string(), Style::default().fg(color)),
            ]),
            inner,
        ));
    }
    if lines.len() > limit {
        out.push(plain(
            format!("  … +{} lines  (ctrl+o or click to expand)", lines.len() - limit),
            Style::default().fg(th.faint).add_modifier(Modifier::ITALIC),
        ));
    }
    out
}

fn tool_card(t: &ToolCall, w: usize, th: &Theme, expanded: bool, now: Instant, cwd: &Path) -> Vec<Line<'static>> {
    let inner = w.saturating_sub(4).max(8);
    let input = if t.input.is_null() {
        serde_json::from_str::<Value>(&t.partial).unwrap_or(Value::Null)
    } else {
        t.input.clone()
    };
    // header
    let name = display_name(&t.name);
    let arg = tool_arg(&t.name, &input, cwd);
    let dur = match (t.status, t.finished) {
        (ToolStatus::Running, _) => fmt_secs(now.duration_since(t.started).as_secs_f64()),
        (_, Some(f)) => fmt_secs(f.duration_since(t.started).as_secs_f64()),
        _ => String::new(),
    };
    let fixed = 2 + sw(&name) + 2 + 2 + sw(&dur) + 1;
    let arg_room = inner.saturating_sub(fixed);
    let mut head = vec![
        status_glyph(t, th, now),
        Span::raw(" "),
        Span::styled(format!("{} ", tool_icon(&t.name)), Style::default().fg(th.accent2)),
        Span::styled(name, Style::default().fg(th.text).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(truncate(&arg, arg_room), Style::default().fg(th.muted)),
    ];
    let used: usize = head.iter().map(|s| sw(&s.content)).sum();
    head.push(Span::raw(" ".repeat(inner.saturating_sub(used + sw(&dur)))));
    head.push(Span::styled(dur, Style::default().fg(th.faint)));
    let mut body: Vec<Line<'static>> = vec![Line::from(head)];

    let limit = if expanded { 400 } else { 5 };
    let result = t.result.as_deref();
    let err = t.status == ToolStatus::Error;
    match t.name.as_str() {
        "Edit" if !err => {
            let d = diff_lines(
                input["old_string"].as_str().unwrap_or(""),
                input["new_string"].as_str().unwrap_or(""),
                th,
                inner,
            );
            push_limited(&mut body, d, if expanded { 400 } else { 12 }, th);
        }
        "MultiEdit" if !err => {
            let mut d = Vec::new();
            if let Some(edits) = input["edits"].as_array() {
                for e in edits {
                    d.extend(diff_lines(
                        e["old_string"].as_str().unwrap_or(""),
                        e["new_string"].as_str().unwrap_or(""),
                        th,
                        inner,
                    ));
                }
            }
            push_limited(&mut body, d, if expanded { 400 } else { 12 }, th);
        }
        "Write" if !err => {
            let content = input["content"].as_str().unwrap_or("");
            let n = content.lines().count();
            body.push(plain(format!("⎿ {n} lines"), Style::default().fg(th.muted)));
            if expanded {
                let d = diff_lines("", content, th, inner);
                push_limited(&mut body, d, 400, th);
            }
        }
        "Read" if !err => {
            if let Some(r) = result {
                let n = r.lines().count();
                body.push(plain(format!("⎿ Read {n} lines"), Style::default().fg(th.muted)));
                if expanded {
                    body.extend(output_lines(r, th, inner, 200, th.muted));
                }
            }
        }
        "TodoWrite" => {
            if let Some(todos) = input["todos"].as_array() {
                for td in todos {
                    let content = td["content"].as_str().unwrap_or("");
                    let (g, st) = match td["status"].as_str().unwrap_or("") {
                        "completed" => ("☑", Style::default().fg(th.faint).add_modifier(Modifier::CROSSED_OUT)),
                        "in_progress" => ("◐", Style::default().fg(th.accent).add_modifier(Modifier::BOLD)),
                        _ => ("☐", Style::default().fg(th.text)),
                    };
                    let gs = if g == "☑" { Style::default().fg(th.success) } else { st };
                    body.push(truncate_line(
                        Line::from(vec![Span::styled(format!("{g} "), gs), Span::styled(content.to_string(), st)]),
                        inner,
                    ));
                }
            }
        }
        "Task" | "Agent" => {
            if t.status == ToolStatus::Running {
                let last = t.sub_last.clone().unwrap_or_else(|| "starting…".into());
                body.push(truncate_line(
                    Line::from(vec![
                        Span::styled("⎿ ", Style::default().fg(th.faint)),
                        Span::styled(format!("{} tool uses", t.sub_steps), Style::default().fg(th.accent2)),
                        Span::styled(format!(" · {last}"), Style::default().fg(th.muted)),
                    ]),
                    inner,
                ));
            } else if let Some(r) = result {
                body.extend(output_lines(r, th, inner, if expanded { 400 } else { 4 }, th.muted));
            }
        }
        _ => {
            if t.name == "Bash" && expanded {
                let cmd = input["command"].as_str().unwrap_or("");
                if cmd.lines().count() > 1 {
                    for l in cmd.lines() {
                        body.push(truncate_line(plain(format!("$ {l}"), Style::default().fg(th.accent2)), inner));
                    }
                }
            }
            if let Some(r) = result {
                let color = if err { th.error } else { th.muted };
                body.extend(output_lines(r, th, inner, limit, color));
            }
        }
    }
    if err && matches!(t.name.as_str(), "Edit" | "MultiEdit" | "Write" | "Read")
        && let Some(r) = result {
            body.extend(output_lines(r, th, inner, limit, th.error));
        }

    let border = match t.status {
        ToolStatus::Running => {
            let p = (now.duration_since(t.started).as_secs_f32() * 3.0).sin() * 0.5 + 0.5;
            mix(th.border, th.accent, 0.25 + 0.5 * p)
        }
        ToolStatus::Error => mix(th.border, th.error, 0.5),
        _ => th.border,
    };
    boxed(body, w, border, th)
}

fn push_limited(body: &mut Vec<Line<'static>>, lines: Vec<Line<'static>>, limit: usize, th: &Theme) {
    let n = lines.len();
    body.extend(lines.into_iter().take(limit));
    if n > limit {
        body.push(plain(
            format!("… +{} lines  (ctrl+o or click to expand)", n - limit),
            Style::default().fg(th.faint).add_modifier(Modifier::ITALIC),
        ));
    }
}

fn boxed(content: Vec<Line<'static>>, w: usize, border: Color, th: &Theme) -> Vec<Line<'static>> {
    let inner = w.saturating_sub(4);
    let bs = Style::default().fg(border);
    let bg = Style::default().bg(th.surface);
    let [tl, tr, bl, br] = th.corners();
    let mut out = vec![plain(format!("{tl}{}{tr}", "─".repeat(w.saturating_sub(2))), bs)];
    for l in content {
        let l = fill_line(l, inner, bg);
        let mut spans = vec![Span::styled("│", bs), Span::styled(" ", bg)];
        spans.extend(l.spans.into_iter().map(|s| {
            let st = if s.style.bg.is_none() { s.style.bg(th.surface) } else { s.style };
            Span::styled(s.content, st)
        }));
        spans.push(Span::styled(" ", bg));
        spans.push(Span::styled("│", bs));
        out.push(Line::from(spans));
    }
    out.push(plain(format!("{bl}{}{br}", "─".repeat(w.saturating_sub(2))), bs));
    out
}
