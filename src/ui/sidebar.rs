use std::time::Instant;

use chrono::{DateTime, Local};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use crate::{
    app::{App, SideHit},
    theme::mix,
    util::{fill, rel_time, sw, truncate},
};

pub const WIDTH: u16 = 34;

fn group_of(t: std::time::SystemTime) -> &'static str {
    let d: DateTime<Local> = t.into();
    let today = Local::now().date_naive();
    let days = (today - d.date_naive()).num_days();
    match days {
        0 => "Today",
        1 => "Yesterday",
        2..=6 => "This week",
        7..=30 => "This month",
        _ => "Older",
    }
}

pub fn draw(buf: &mut Buffer, app: &mut App, area: Rect, now: Instant) {
    let th = app.theme();
    fill(buf, area, Style::default().bg(th.surface));
    // right edge
    let ex = area.right() - 1;
    for y in area.top()..area.bottom() {
        if let Some(c) = buf.cell_mut((ex, y)) {
            c.set_symbol("│").set_fg(th.border);
        }
    }
    // content is laid out at full width and clipped while the panel slides
    let full_w = WIDTH - 1;
    let x = area.right().saturating_sub(1 + full_w).max(area.x);
    let clip = Rect::new(area.x, area.y, area.width.saturating_sub(1), area.height);
    let w = full_w as usize;
    let focus = app.sidebar_focus;
    let opened = app.sidebar_opened.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(10.0);

    let put = |buf: &mut Buffer, y: u16, x: u16, s: &str, st: Style| {
        if y >= clip.bottom() {
            return;
        }
        let mut cx = x;
        for ch in s.chars() {
            let cw = crate::util::cw(ch) as u16;
            if cx >= clip.left() && cx + cw <= clip.right() {
                buf.set_string(cx, y, ch.to_string(), st);
            }
            cx += cw.max(1);
        }
    };

    let mut y = area.y + 1;
    put(buf, y, x + 2, "Chats", Style::default().fg(th.text).bg(th.surface).add_modifier(Modifier::BOLD));
    put(buf, y, x + full_w - 8, "ctrl+b", Style::default().fg(th.faint).bg(th.surface));
    y += 2;

    // new chat button
    let sel0 = focus && app.sidebar_sel == 0;
    let bbg = if sel0 { mix(th.surface, th.accent, 0.25) } else { mix(th.surface, th.accent, 0.1) };
    let brect = Rect::new(x + 1, y, full_w - 2, 1).intersection(clip);
    fill(buf, brect, Style::default().bg(bbg));
    put(buf, y, x + 2, "＋ New chat", Style::default().fg(th.accent).bg(bbg).add_modifier(Modifier::BOLD));
    put(buf, y, x + full_w - 8, "ctrl+n", Style::default().fg(mix(th.accent, th.surface, 0.4)).bg(bbg));
    app.layout.sidebar_items.push((brect, SideHit::New));
    y += 2;

    if app.sessions.is_empty() {
        let msg = if app.sessions_loading { "Loading chats…" } else { "No chats in this folder yet" };
        put(buf, y, x + 2, msg, Style::default().fg(th.faint).bg(th.surface).add_modifier(Modifier::ITALIC));
        return;
    }

    // rows: (group header | item)
    enum Row {
        Group(&'static str),
        Item(usize),
    }
    let mut rows = Vec::new();
    let mut last = "";
    for (i, s) in app.sessions.iter().enumerate() {
        let g = group_of(s.modified);
        if g != last {
            rows.push(Row::Group(g));
            last = g;
        }
        rows.push(Row::Item(i));
    }
    let footer = if focus { 2 } else { 0 };
    let view = area.bottom().saturating_sub(y + footer) as usize;
    let sel_row = rows
        .iter()
        .position(|r| matches!(r, Row::Item(i) if *i + 1 == app.sidebar_sel))
        .unwrap_or(0);
    let first = (sel_row + 2).saturating_sub(view);

    for (ri, row) in rows.iter().enumerate().skip(first).take(view) {
        // staggered fade-in after opening
        let a = ((opened - ri as f32 * 0.025) / 0.3).clamp(0.0, 1.0);
        match row {
            Row::Group(g) => {
                let c = mix(th.surface, th.faint, a);
                put(buf, y, x + 2, &g.to_uppercase(), Style::default().fg(c).bg(th.surface).add_modifier(Modifier::BOLD));
            }
            Row::Item(i) => {
                let s = &app.sessions[*i];
                let selected = focus && app.sidebar_sel == i + 1;
                let current = app.session_id.as_deref() == Some(s.id.as_str());
                let bg = if selected {
                    th.surface2
                } else if current {
                    mix(th.surface, th.accent, 0.08)
                } else {
                    th.surface
                };
                let r = Rect::new(x + 1, y, full_w - 2, 1).intersection(clip);
                fill(buf, r, Style::default().bg(bg));
                if selected || current {
                    put(buf, y, x + 1, "▌", Style::default().fg(th.accent).bg(bg));
                }
                let time = rel_time(s.modified);
                let room = w.saturating_sub(6 + sw(&time));
                let fg = if current { th.accent2 } else if selected { th.text } else { th.muted };
                put(buf, y, x + 3, &truncate(&s.title, room), Style::default().fg(mix(th.surface, fg, a)).bg(bg));
                put(buf, y, x + full_w - 2 - sw(&time) as u16, &time, Style::default().fg(mix(th.surface, th.faint, a)).bg(bg));
                app.layout.sidebar_items.push((r, SideHit::Item(*i)));
            }
        }
        y += 1;
    }
    if focus {
        put(
            buf,
            area.bottom() - 1,
            x + 2,
            "↑↓ · enter · n new · r refresh",
            Style::default().fg(th.faint).bg(th.surface),
        );
    }
}
