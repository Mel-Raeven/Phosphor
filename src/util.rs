use std::io::Write;
use std::time::SystemTime;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::theme::mix;

pub fn sw(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

pub fn cw(c: char) -> usize {
    UnicodeWidthChar::width(c).unwrap_or(0)
}

/// Truncate to a display width, appending an ellipsis if cut.
pub fn truncate(s: &str, max: usize) -> String {
    if sw(s) <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let x = cw(c);
        if w + x + 1 > max {
            break;
        }
        out.push(c);
        w += x;
    }
    out.push('…');
    out
}

pub fn pad_to(s: &str, w: usize) -> String {
    let cur = sw(s);
    if cur >= w {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(w - cur))
    }
}

/// Strip ANSI escapes and control chars, expand tabs.
pub fn clean_output(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                // CSI: ESC [ ... final byte in @..~ ; OSC: ESC ] ... BEL/ST
                match chars.peek() {
                    Some('[') => {
                        chars.next();
                        for d in chars.by_ref() {
                            if ('@'..='~').contains(&d) {
                                break;
                            }
                        }
                    }
                    Some(']') => {
                        chars.next();
                        while let Some(d) = chars.next() {
                            if d == '\x07' {
                                break;
                            }
                            if d == '\x1b' {
                                chars.next();
                                break;
                            }
                        }
                    }
                    _ => {
                        chars.next();
                    }
                }
            }
            '\t' => out.push_str("    "),
            '\r' => {}
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn line_width(line: &Line) -> usize {
    line.spans.iter().map(|s| sw(&s.content)).sum()
}

/// Cut a line to at most `max` display columns.
pub fn truncate_line(line: Line<'static>, max: usize) -> Line<'static> {
    if line_width(&line) <= max {
        return line;
    }
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut w = 0;
    for span in line.spans {
        let sw_ = sw(&span.content);
        if w + sw_ <= max.saturating_sub(1) {
            w += sw_;
            out.push(span);
            continue;
        }
        let mut s = String::new();
        for c in span.content.chars() {
            let x = cw(c);
            if w + x + 1 > max {
                break;
            }
            s.push(c);
            w += x;
        }
        s.push('…');
        out.push(Span::styled(s, span.style));
        break;
    }
    Line::from(out)
}

/// Pad a line with styled spaces to exactly `w` columns (after truncation).
pub fn fill_line(line: Line<'static>, w: usize, style: Style) -> Line<'static> {
    let mut line = truncate_line(line, w);
    let cur = line_width(&line);
    if cur < w {
        line.spans.push(Span::styled(" ".repeat(w - cur), style));
    }
    line
}

/// Blend every cell in `area` toward `toward` by `amt` (0..1).
pub fn dim_area(buf: &mut Buffer, area: Rect, toward: Color, amt: f32) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                let fg = cell.fg;
                let bg = cell.bg;
                cell.set_fg(mix(fg, toward, amt));
                cell.set_bg(mix(bg, toward, amt));
            }
        }
    }
}

pub fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_symbol(" ");
                cell.set_style(style);
            }
        }
    }
}

pub fn rel_time(t: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(t)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match secs {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        86_400..=604_799 => format!("{}d", secs / 86_400),
        _ => format!("{}w", secs / 604_800),
    }
}

pub fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

pub fn fmt_secs(s: f64) -> String {
    if s < 60.0 {
        format!("{s:.1}s")
    } else {
        format!("{}m {:02}s", (s / 60.0) as u64, (s % 60.0) as u64)
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Copy text to the system clipboard via the OSC 52 terminal escape.
pub fn osc52_copy(text: &str) {
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
}

/// Desktop notification via the freedesktop notification service (KDE, GNOME, …),
/// falling back to the terminal's own OSC 777 notification.
pub fn notify(title: &str, body: &str) {
    // GVariant string literal: quoted, with escapes, on one line
    let lit = |s: &str| {
        let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    };
    let spawned = tokio::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            "\"phosphor\"",
            "0",
            "\"dialog-question\"",
            &lit(title),
            &lit(body),
            "[]",
            "{'desktop-entry': <'com.mitchellh.ghostty'>, 'urgency': <byte 1>}",
            // expire timeout in ms (a bare "-1" would be read as a command-line flag)
            "8000",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if spawned.is_err() {
        let clean = |s: &str| s.replace([';', '\x07', '\x1b'], " ");
        let mut out = std::io::stdout();
        let _ = write!(out, "\x1b]777;notify;{};{}\x07", clean(title), clean(body));
        let _ = out.flush();
    }
}

pub fn bell() {
    let mut out = std::io::stdout();
    let _ = write!(out, "\x07");
    let _ = out.flush();
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Frame-rate independent exponential approach.
pub fn approach(cur: f32, target: f32, dt: f32, speed: f32) -> f32 {
    let k = 1.0 - (-dt * speed).exp();
    let v = cur + (target - cur) * k;
    if (v - target).abs() < 0.002 { target } else { v }
}

pub fn shorten_home(p: &str) -> String {
    if let Some(home) = dirs::home_dir() {
        let h = home.to_string_lossy();
        if let Some(rest) = p.strip_prefix(h.as_ref()) {
            return format!("~{rest}");
        }
    }
    p.to_string()
}
