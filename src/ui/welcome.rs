use std::time::Instant;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use crate::{
    app::App,
    theme::{gradient, mix},
    util::{rel_time, sw, truncate},
};

const PHOS: [&str; 6] = [
    "██████╗ ██╗  ██╗ ██████╗ ███████╗",
    "██╔══██╗██║  ██║██╔═══██╗██╔════╝",
    "██████╔╝███████║██║   ██║███████╗",
    "██╔═══╝ ██╔══██║██║   ██║╚════██║",
    "██║     ██║  ██║╚██████╔╝███████║",
    "╚═╝     ╚═╝  ╚═╝ ╚═════╝ ╚══════╝",
];

const PHOR: [&str; 6] = [
    "██████╗ ██╗  ██╗ ██████╗ ██████╗ ",
    "██╔══██╗██║  ██║██╔═══██╗██╔══██╗",
    "██████╔╝███████║██║   ██║██████╔╝",
    "██╔═══╝ ██╔══██║██║   ██║██╔══██╗",
    "██║     ██║  ██║╚██████╔╝██║  ██║",
    "╚═╝     ╚═╝  ╚═╝ ╚═════╝ ╚═╝  ╚═╝",
];

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Draws the empty-state screen. Returns the logo rect (for effects).
pub fn draw(buf: &mut Buffer, app: &App, area: Rect, now: Instant) -> Rect {
    let th = app.theme();
    let t = now.duration_since(app.started).as_secs_f32();

    // pick a logo that fits
    let wide = area.width >= 72;
    let (rows, logo_w): (Vec<String>, u16) = if wide {
        let r: Vec<String> = PHOS.iter().zip(PHOR.iter()).map(|(a, b)| format!("{a}{b}")).collect();
        let w = r.iter().map(|s| sw(s)).max().unwrap_or(0) as u16;
        (r, w)
    } else if area.width >= 40 {
        let r: Vec<String> = PHOS.iter().map(|s| s.to_string()).collect();
        let w = r.iter().map(|s| sw(s)).max().unwrap_or(0) as u16;
        (r, w)
    } else {
        (vec!["✻ phosphor".to_string()], 10)
    };
    let small = !wide && area.width >= 40;
    let logo_h = rows.len() as u16 + if small { 2 } else { 0 };
    let block_h = logo_h + 12;
    let top = area.y + area.height.saturating_sub(block_h) / 3;
    let lx = area.x + area.width.saturating_sub(logo_w) / 2;
    let logo_rect = Rect::new(lx, top, logo_w, logo_h).intersection(area);
    let cw_ = logo_w.max(64);
    let content = Rect::new(
        area.x + area.width.saturating_sub(cw_) / 2,
        top.saturating_sub(1),
        cw_ + 2,
        block_h + 6,
    )
    .intersection(area);

    // twinkling starfield
    let n = (area.width as u32 * area.height as u32) / 45;
    for k in 0..n {
        let h = hash(k.wrapping_mul(2654435761).wrapping_add(17));
        let x = area.x + (h % area.width.max(1) as u32) as u16;
        let y = area.y + ((h >> 12) % area.height.max(1) as u32) as u16;
        let speed = 0.4 + ((h >> 4) & 0xff) as f32 / 255.0 * 1.2;
        let phase = ((h >> 20) & 0xff) as f32 / 255.0 * std::f32::consts::TAU;
        let b = ((t * speed + phase).sin() * 0.5 + 0.5).powi(3);
        let glyph = if b > 0.8 { "✦" } else if b > 0.45 { "✧" } else { "·" };
        let color = mix(th.bg, gradient(&th.grad, (h & 0xff) as f32 / 255.0), 0.12 + b * 0.5);
        if content.contains(ratatui::layout::Position::new(x, y)) {
            continue;
        }
        if let Some(c) = buf.cell_mut((x, y)) {
            c.set_symbol(glyph).set_fg(color);
        }
    }


    for (ry, row) in rows.iter().enumerate() {
        let y = top + ry as u16;
        if y >= area.bottom() {
            break;
        }
        let mut x = lx;
        for ch in row.chars() {
            if ch != ' ' && x < area.right() {
                let g = gradient(&th.grad, (x - lx) as f32 / logo_w.max(1) as f32 * 0.8 + ry as f32 * 0.04 - t * 0.12);
                let color = if ch == '█' { g } else { mix(g, th.bg, 0.6) };
                buf.set_string(x, y, ch.to_string(), Style::default().fg(color).add_modifier(Modifier::BOLD));
            }
            x += 1;
        }
    }
    let mut y = top + rows.len() as u16;
    if small {
        let s = "p  h  o  r";
        let sx = area.x + area.width.saturating_sub(sw(s) as u16) / 2;
        for (i, ch) in s.chars().enumerate() {
            let g = gradient(&th.grad, i as f32 / 10.0 * 0.8 - t * 0.12);
            buf.set_string(sx + i as u16, y + 1, ch.to_string(), Style::default().fg(g).add_modifier(Modifier::BOLD));
        }
        y += 2;
    }

    let center = |buf: &mut Buffer, y: u16, s: &str, st: Style| {
        if y < area.bottom() {
            let s = truncate(s, area.width as usize);
            let x = area.x + area.width.saturating_sub(sw(&s) as u16) / 2;
            buf.set_string(x, y, s, st);
        }
    };

    y += 2;
    center(buf, y, "Claude Code, in a nicer coat.", Style::default().fg(th.muted).add_modifier(Modifier::ITALIC));
    y += 1;
    let info = format!(
        "{}  ·  {}  ·  {} {}",
        crate::util::shorten_home(&app.cwd.to_string_lossy()),
        app.model_label(),
        app.mode.glyph(),
        app.mode.label()
    );
    center(buf, y, &info, Style::default().fg(th.faint));
    y += 2;

    let tips = [
        ("ctrl+k", "command palette", "ctrl+b", "chat history"),
        ("shift+tab", "permission mode", "ctrl+o", "expand tool output"),
        ("/", "slash commands", "ctrl+t", "cycle theme"),
    ];
    let col_w = 46u16;
    let tx = area.x + area.width.saturating_sub(col_w) / 2;
    for (k1, d1, k2, d2) in tips {
        if y >= area.bottom() {
            break;
        }
        buf.set_string(tx, y, format!("{k1:>9}"), Style::default().fg(th.accent2).add_modifier(Modifier::BOLD));
        buf.set_string(tx + 10, y, d1, Style::default().fg(th.muted));
        buf.set_string(tx + 27, y, format!("{k2:>6}"), Style::default().fg(th.accent2).add_modifier(Modifier::BOLD));
        buf.set_string(tx + 34, y, d2, Style::default().fg(th.muted));
        y += 1;
    }

    // recent chats
    if !app.sessions.is_empty() && y + 4 < area.bottom() {
        y += 1;
        center(buf, y, "─── recent ───", Style::default().fg(th.faint));
        y += 1;
        for s in app.sessions.iter().take(3) {
            if y >= area.bottom() {
                break;
            }
            let line = format!("{}  ·  {}", truncate(&s.title, 44), rel_time(s.modified));
            center(buf, y, &line, Style::default().fg(th.muted));
            y += 1;
        }
    }
    logo_rect
}
