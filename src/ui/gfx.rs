//! Hard-edged "graphic" effects for themes with `graphic: true`:
//! text that decodes out of noise, scan-bar wipes, row-shift glitches and a
//! CRT-style open. All are custom tachyonfx shaders over the drawn buffer.

use ratatui::{
    buffer::Cell,
    layout::Rect,
    style::Color,
};
use tachyonfx::{fx, Effect, Interpolation};

use crate::{
    theme::{mix, Theme},
    util::sw,
};

const NOISE: &[&str] = &[
    "▓", "▒", "░", "█", "▚", "▞", "▖", "▘", "▗", "▝", "/", "\\", "+", "=", "#", "%", "0", "1", "<", ">", "_",
    "|", "×", "◢", "◣",
];

fn hash(a: u32, b: u32, c: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

fn unit(h: u32) -> f32 {
    (h & 0xffff) as f32 / 65535.0
}

fn noise(h: u32) -> &'static str {
    NOISE[h as usize % NOISE.len()]
}

/// Only touch plain single-width cells; rewriting half of a wide glyph corrupts the row.
fn narrow(sym: &str) -> bool {
    !sym.is_empty() && sw(sym) == 1
}

fn blank(cell: &mut Cell, bg: Color) {
    cell.set_symbol(" ").set_bg(bg);
}

/// Every character resolves out of cycling noise glyphs, sweeping left to right.
pub fn decode(th: &Theme, ms: u32, seed: u32) -> Effect {
    let hot = th.accent;
    let hi = th.text;
    fx::effect_fn_buf((), (ms, Interpolation::Linear), move |_, ctx, buf| {
        let a = ctx.alpha();
        let area = ctx.area.intersection(buf.area);
        let tick = (a * ms as f32 / 40.0) as u32;
        let (w, h) = (area.width.max(1) as f32, area.height.max(1) as f32);
        for pos in area.positions() {
            let cell = &mut buf[pos];
            if cell.symbol() == " " || !narrow(cell.symbol()) {
                continue;
            }
            let dx = (pos.x - area.x) as f32 / w;
            let dy = (pos.y - area.y) as f32 / h;
            let r = unit(hash(pos.x as u32, pos.y as u32, seed));
            let start = (dx * 0.5 + dy * 0.2 + r * 0.18).min(0.82);
            let end = start + 0.14;
            if a < start {
                cell.set_symbol(" ");
            } else if a < end {
                let k = (a - start) / (end - start);
                cell.set_symbol(noise(hash(pos.x as u32, pos.y as u32, tick ^ seed)));
                cell.set_fg(mix(hot, hi, k * 0.6));
            }
        }
    })
}

#[derive(Clone, Copy)]
pub enum Scan {
    Right,
    Left,
    Down,
}

/// A solid accent bar sweeps across; content is revealed behind it with a glowing trail.
pub fn scan(th: &Theme, dir: Scan, ms: u32, hidden_bg: Color) -> Effect {
    let bar = th.accent;
    let ink = th.bg;
    fx::effect_fn_buf((), (ms, Interpolation::QuadInOut), move |_, ctx, buf| {
        let a = ctx.alpha();
        let area = ctx.area.intersection(buf.area);
        let (len, trail) = match dir {
            Scan::Down => (area.height as f32, 3.0),
            _ => (area.width as f32, 10.0),
        };
        let head = a * (len + trail + 1.0);
        for pos in area.positions() {
            let along = match dir {
                Scan::Right => (pos.x - area.x) as f32,
                Scan::Left => (area.right() - 1 - pos.x) as f32,
                Scan::Down => (pos.y - area.y) as f32,
            };
            let d = head - along; // >0: already passed by the bar
            let cell = &mut buf[pos];
            if d < 0.0 {
                blank(cell, hidden_bg);
            } else if d < 1.0 {
                if narrow(cell.symbol()) || cell.symbol() == " " {
                    cell.set_symbol(" ");
                }
                cell.set_bg(bar).set_fg(ink);
            } else if d < trail + 1.0 {
                let k = 1.0 - (d - 1.0) / trail;
                cell.set_fg(mix(cell.fg, bar, k * 0.85));
                cell.set_bg(mix(cell.bg, bar, k * k * 0.25));
            }
        }
    })
}

/// Rows tear sideways with chromatic tint and stray noise, settling over time.
pub fn glitch(th: &Theme, ms: u32, seed: u32, intensity: f32) -> Effect {
    let (c1, c2) = (th.accent2, th.info);
    fx::effect_fn_buf((), (ms, Interpolation::Linear), move |_, ctx, buf| {
        let a = ctx.alpha();
        let area = ctx.area.intersection(buf.area);
        let tick = (a * ms as f32 / 45.0) as u32;
        let strength = (1.0 - a).powf(1.4) * intensity;
        for y in area.top()..area.bottom() {
            if unit(hash(y as u32, tick, seed)) > strength * 0.6 {
                continue;
            }
            let shift = (hash(y as u32, tick, seed ^ 0x55) % 9) as i32 - 4;
            let tint = if hash(y as u32, tick, seed ^ 0x77) & 1 == 0 { c1 } else { c2 };
            let row: Vec<Cell> = (area.left()..area.right()).map(|x| buf[(x, y)].clone()).collect();
            for (i, x) in (area.left()..area.right()).enumerate() {
                let src = i as i32 - shift;
                let cell = &mut buf[(x, y)];
                if let Some(s) = usize::try_from(src).ok().and_then(|s| row.get(s)) {
                    *cell = s.clone();
                }
                if !narrow(cell.symbol()) {
                    cell.set_symbol(" ");
                }
                cell.set_fg(mix(cell.fg, tint, 0.75));
                if unit(hash(x as u32, y as u32, tick ^ seed)) < 0.05 * strength {
                    cell.set_symbol(noise(hash(x as u32, tick, seed))).set_fg(tint);
                }
            }
        }
    })
}

/// The area opens vertically out of a single bright line, like an old monitor.
pub fn crt_open(th: &Theme, ms: u32, hidden_bg: Color) -> Effect {
    let line = th.accent;
    fx::effect_fn_buf((), (ms, Interpolation::ExpoOut), move |_, ctx, buf| {
        let a = ctx.alpha();
        let area = ctx.area.intersection(buf.area);
        if area.height == 0 {
            return;
        }
        let cy = area.y as f32 + (area.height as f32 - 1.0) / 2.0;
        let half = a * (area.height as f32 / 2.0 + 0.5);
        // horizontally the line grows first
        let hw = ((a * 3.0).min(1.0)) * (area.width as f32 / 2.0 + 0.5);
        let cx = area.x as f32 + (area.width as f32 - 1.0) / 2.0;
        for pos in area.positions() {
            let dy = (pos.y as f32 - cy).abs();
            let dx = (pos.x as f32 - cx).abs();
            let cell = &mut buf[pos];
            if dx > hw || dy > half + 0.5 {
                blank(cell, hidden_bg);
            } else if dy > half - 0.5 && a < 0.97 {
                cell.set_symbol("━").set_fg(line);
            }
        }
    })
}

/// A short flash of the accent across a row, then back.
pub fn flash(th: &Theme, ms: u32) -> Effect {
    let hot = th.accent;
    fx::effect_fn_buf((), (ms, Interpolation::QuadOut), move |_, ctx, buf| {
        let k = 1.0 - ctx.alpha();
        let area = ctx.area.intersection(buf.area);
        for pos in area.positions() {
            let cell = &mut buf[pos];
            cell.set_bg(mix(cell.bg, hot, k * 0.35));
        }
    })
}

/// The colour that sits behind a modal (the dimmed screen), used for not-yet-revealed cells.
pub fn modal_backdrop(th: &Theme) -> Color {
    mix(th.bg, Color::Rgb(0, 0, 0), 0.55)
}

/// A rect clipped to the buffer; effects silently no-op on empty areas.
pub fn row(r: Rect, y: u16) -> Rect {
    Rect::new(r.x, y, r.width, 1).intersection(r)
}

/// Seed for one-off effects so repeated triggers don't look identical.
pub fn seed() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(7)
}

/// Combined modal entrance: CRT open, then the contents decode in.
pub fn modal_open(th: &Theme) -> Effect {
    fx::parallel(&[
        crt_open(th, 260, modal_backdrop(th)),
        fx::delay(150, decode(th, 420, seed())),
    ])
}

/// Full-screen theme change: scan wipe with a glitch tail.
pub fn theme_switch(th: &Theme) -> Effect {
    fx::parallel(&[scan(th, Scan::Right, 620, th.bg), fx::delay(380, glitch(th, 380, seed(), 1.0))])
}

/// Noise-glyph used by the working indicator.
pub fn noise_at(a: u32, b: u32) -> &'static str {
    noise(hash(a, b, 0x1234))
}

pub fn chance(a: u32, b: u32) -> f32 {
    unit(hash(a, b, 0xbeef))
}
