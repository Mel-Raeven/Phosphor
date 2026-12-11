pub mod blocks;
mod gfx;
mod modal;
mod sidebar;
mod welcome;

use std::time::{Duration, Instant};

use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block as WBlock, Clear, Widget},
    Frame,
};
use tachyonfx::{fx, pattern::RadialPattern, Interpolation, Motion};

use crate::{
    app::{App, FxReq, PermMode},
    model::{BlockKind, CacheKey, Level},
    theme::{gradient, mix, Theme},
    util::{self, fill, fmt_tokens, sw, truncate},
};

pub fn draw(f: &mut Frame, app: &mut App, dt: Duration) {
    let now = Instant::now();
    let th: &'static Theme = app.theme();
    let full = f.area();
    app.layout.full = full;
    fill(f.buffer_mut(), full, Style::default().bg(th.bg).fg(th.text));

    let [header, body, status] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)]).areas(full);

    // sidebar slides in
    let sw_ = (app.sidebar_anim * sidebar::WIDTH as f32).round() as u16;
    let sw_ = sw_.min(body.width.saturating_sub(30));
    let [side, main] = Layout::horizontal([Constraint::Length(sw_), Constraint::Min(10)]).areas(body);
    app.layout.sidebar = side;
    app.layout.sidebar_items.clear();
    if side.width > 2 {
        sidebar::draw(f.buffer_mut(), app, side, now);
    }

    // input box height
    let content_w = main.width.saturating_sub(4).min(112);
    let input_inner = content_w.saturating_sub(6) as usize;
    let (rows, _) = app.input.layout(input_inner.max(4));
    let input_h = rows.len().clamp(1, 8) as u16 + 2;
    let [chat, gap, input_row, hint] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(input_h),
        Constraint::Length(1),
    ])
    .areas(main);
    let _ = gap;
    app.layout.chat = chat;

    draw_chat(f.buffer_mut(), app, chat, now);

    if app.snapshot_req {
        let mut snap = Buffer::empty(chat);
        let buf = f.buffer_mut();
        for y in chat.top()..chat.bottom() {
            for x in chat.left()..chat.right() {
                if let (Some(src), Some(dst)) = (buf.cell((x, y)), snap.cell_mut((x, y))) {
                    *dst = src.clone();
                }
            }
        }
        app.snapshot = Some((snap, now + Duration::from_millis(850)));
        app.snapshot_req = false;
    }

    let input_area = Rect::new(main.x + (main.width - content_w) / 2, input_row.y, content_w, input_row.height);
    app.layout.input = input_area;
    draw_input(f, app, input_area, now);
    draw_hint(f.buffer_mut(), app, Rect::new(input_area.x, hint.y, input_area.width, 1), th);
    draw_header(f.buffer_mut(), app, header, now);
    draw_status(f.buffer_mut(), app, status, th);

    if app.slash_popup_visible() && app.modal.is_none() {
        draw_slash(f.buffer_mut(), app, input_area, th);
    } else if app.at_popup_visible() {
        draw_at(f.buffer_mut(), app, input_area, th);
    }

    if app.modal.is_some() {
        modal::draw(f, app, now);
    } else {
        app.layout.modal = Rect::default();
    }
    draw_toasts(f.buffer_mut(), app, full, now, th);

    resolve_fx(app, th, now);
    app.effects.process_effects(dt.into(), f.buffer_mut(), full);
}

fn resolve_fx(app: &mut App, th: &Theme, now: Instant) {
    if th.graphic {
        return resolve_fx_graphic(app, th, now);
    }
    let reqs = std::mem::take(&mut app.fx_queue);
    for r in reqs {
        match r {
            FxReq::Startup => {
                app.effects.add_unique_effect(
                    "startup",
                    fx::fade_from(th.bg, th.bg, (500, Interpolation::QuadOut)).with_area(app.layout.full),
                );
                if app.blocks.is_empty() && app.layout.logo.area() > 0 {
                    app.effects.add_unique_effect(
                        "logo",
                        fx::coalesce((1100, Interpolation::ExpoOut))
                            .with_pattern(RadialPattern::center())
                            .with_area(app.layout.logo),
                    );
                }
            }
            FxReq::Welcome => {
                if app.layout.logo.area() > 0 {
                    app.effects.add_unique_effect(
                        "logo",
                        fx::coalesce((900, Interpolation::ExpoOut))
                            .with_pattern(RadialPattern::center())
                            .with_area(app.layout.logo),
                    );
                }
            }
            FxReq::ModalOpen => {
                if app.layout.modal.area() > 0 {
                    app.effects.add_unique_effect(
                        "modal",
                        fx::coalesce((320, Interpolation::QuadOut)).with_area(app.layout.modal),
                    );
                }
            }
            FxReq::ThemeSwitch => {
                app.effects.add_unique_effect(
                    "theme",
                    fx::sweep_in(Motion::LeftToRight, 30, 12, th.bg, (750, Interpolation::QuadInOut))
                        .with_area(app.layout.full),
                );
            }
            FxReq::NewBlock(i) => {
                let Some(&(rect, _)) = app.layout.blocks.iter().find(|(_, b)| *b == i) else { continue };
                let effect = match app.blocks.get(i).map(|b| &b.kind) {
                    Some(BlockKind::User(_)) => {
                        fx::sweep_in(Motion::RightToLeft, 14, 0, th.bg, (380, Interpolation::QuadOut))
                    }
                    Some(BlockKind::Tool(_)) => {
                        fx::sweep_in(Motion::LeftToRight, 12, 0, th.bg, (320, Interpolation::QuadOut))
                    }
                    _ => fx::fade_from_fg(th.bg, (420, Interpolation::QuadOut)),
                };
                app.effects.add_effect(effect.with_area(rect));
            }
            FxReq::ToolDone(i) => {
                let Some(&(rect, _)) = app.layout.blocks.iter().find(|(_, b)| *b == i) else { continue };
                let row = Rect::new(rect.x, rect.y + 1, rect.width, 1).intersection(rect);
                if row.area() > 0 {
                    app.effects
                        .add_effect(fx::ping_pong(fx::lighten_fg(0.45, (180, Interpolation::SineOut))).with_area(row));
                }
            }
            FxReq::Clear => {
                app.effects.add_unique_effect(
                    "clear",
                    fx::parallel(&[
                        fx::explode(10.0, 3.0, (800, Interpolation::QuadIn)),
                        fx::fade_to(th.bg, th.bg, (800, Interpolation::QuadIn)),
                    ])
                    .with_area(app.layout.chat),
                );
            }
            FxReq::SessionLoad => {
                app.effects.add_unique_effect(
                    "session",
                    fx::sweep_in(Motion::UpToDown, 16, 4, th.bg, (520, Interpolation::QuadOut))
                        .with_area(app.layout.chat),
                );
            }
            FxReq::SidebarOpen => app.sidebar_opened = Some(Instant::now()),
        }
    }
}

/// Effect set for hard-edged "graphic" themes: decode, scan, glitch, CRT.
fn resolve_fx_graphic(app: &mut App, th: &Theme, _now: Instant) {
    let reqs = std::mem::take(&mut app.fx_queue);
    for r in reqs {
        match r {
            FxReq::Startup | FxReq::Welcome => {
                if matches!(r, FxReq::Startup) {
                    app.effects.add_unique_effect(
                        "startup",
                        fx::parallel(&[gfx::scan(th, gfx::Scan::Down, 420, th.bg), gfx::glitch(th, 600, gfx::seed(), 1.0)])
                            .with_area(app.layout.full),
                    );
                }
                if app.layout.logo.area() > 0 {
                    app.effects.add_unique_effect(
                        "logo",
                        fx::parallel(&[gfx::decode(th, 1100, gfx::seed()), gfx::glitch(th, 1300, gfx::seed(), 0.8)])
                            .with_area(app.layout.logo),
                    );
                }
            }
            FxReq::ModalOpen => {
                if app.layout.modal.area() > 0 {
                    app.effects.add_unique_effect("modal", gfx::modal_open(th).with_area(app.layout.modal));
                }
            }
            FxReq::ThemeSwitch => {
                app.effects.add_unique_effect("theme", gfx::theme_switch(th).with_area(app.layout.full));
            }
            FxReq::NewBlock(i) => {
                let Some(&(rect, _)) = app.layout.blocks.iter().find(|(_, b)| *b == i) else { continue };
                let effect = match app.blocks.get(i).map(|b| &b.kind) {
                    Some(BlockKind::User(_)) => fx::parallel(&[
                        gfx::scan(th, gfx::Scan::Left, 300, th.bg),
                        fx::delay(220, gfx::glitch(th, 260, gfx::seed(), 0.7)),
                    ]),
                    Some(BlockKind::Tool(_)) => gfx::decode(th, 300, gfx::seed()),
                    _ => gfx::decode(th, 520, gfx::seed()),
                };
                app.effects.add_effect(effect.with_area(rect));
            }
            FxReq::ToolDone(i) => {
                let Some(&(rect, _)) = app.layout.blocks.iter().find(|(_, b)| *b == i) else { continue };
                let row = gfx::row(rect, rect.y);
                if row.area() > 0 {
                    app.effects.add_effect(
                        fx::parallel(&[gfx::flash(th, 320), gfx::glitch(th, 220, gfx::seed(), 1.0)]).with_area(row),
                    );
                }
            }
            FxReq::Clear => {
                app.effects.add_unique_effect(
                    "clear",
                    fx::parallel(&[
                        gfx::glitch(th, 800, gfx::seed(), 1.4),
                        fx::delay(300, gfx::scan(th, gfx::Scan::Down, 500, th.bg).reversed()),
                    ])
                    .with_area(app.layout.chat),
                );
            }
            FxReq::SessionLoad => {
                app.effects.add_unique_effect(
                    "session",
                    fx::parallel(&[gfx::scan(th, gfx::Scan::Down, 480, th.bg), gfx::decode(th, 620, gfx::seed())])
                        .with_area(app.layout.chat),
                );
            }
            FxReq::SidebarOpen => app.sidebar_opened = Some(Instant::now()),
        }
    }
}

// ───────────────────────── chat ─────────────────────────

fn gap_before(app: &App, i: usize) -> usize {
    if i == 0 {
        return 0;
    }
    match (&app.blocks[i - 1].kind, &app.blocks[i].kind) {
        (_, BlockKind::TurnEnd { .. }) => 0,
        (BlockKind::Tool(_), BlockKind::Tool(_)) => 0,
        _ => 1,
    }
}

fn needs_header(app: &App, i: usize) -> bool {
    i > 0
        && matches!(app.blocks[i - 1].kind, BlockKind::User(_))
        && !matches!(app.blocks[i].kind, BlockKind::User(_))
}

fn claude_header(th: &Theme, app: &App, now: Instant) -> Line<'static> {
    let star = if app.streaming {
        let t = now.duration_since(app.started).as_secs_f32();
        gradient(&th.grad, t * 0.6)
    } else {
        th.accent
    };
    Line::from(vec![
        Span::styled("✻ ", Style::default().fg(star).add_modifier(Modifier::BOLD)),
        Span::styled("Claude", Style::default().fg(th.text).add_modifier(Modifier::BOLD)),
    ])
}

fn draw_chat(buf: &mut Buffer, app: &mut App, area: Rect, now: Instant) {
    let th: &'static Theme = app.theme();
    let cw = area.width.saturating_sub(4).min(112);
    let x0 = area.x + (area.width - cw) / 2;
    app.layout.blocks.clear();
    app.layout.view_h = area.height;
    app.layout.chat_x0 = x0;
    app.layout.chat_cw = cw;
    app.layout.chat_start = 0;
    app.layout.spans.clear();

    if app.blocks.is_empty() {
        app.layout.max_scroll = 0.0;
        app.layout.total_lines = 0;
        if let Some((snap, _)) = &app.snapshot {
            buf.merge(snap);
            app.layout.logo = Rect::default();
        } else {
            app.layout.logo = welcome::draw(buf, app, area, now);
        }
        return;
    }
    app.layout.logo = Rect::default();

    // refresh caches
    let cwd = app.cwd.clone();
    let bucket = (now.duration_since(app.started).as_millis() / 80) as u64;
    for i in 0..app.blocks.len() {
        let expanded = app.expand_all || app.blocks[i].expanded;
        let running = app.blocks[i].is_running_tool();
        let key = CacheKey {
            width: cw,
            theme: app.theme_idx,
            expanded,
            version: app.blocks[i].version,
            frame: if running { bucket } else { 0 },
            header: false,
        };
        let b = &mut app.blocks[i];
        if b.cache.as_ref().map(|c| &c.0) != Some(&key) {
            let lines = blocks::render(b, false, cw as usize, th, expanded, now, &cwd);
            b.cache = Some((key, lines));
        }
    }

    // measure
    let mut spans: Vec<(usize, usize, usize)> = Vec::with_capacity(app.blocks.len()); // (start, header, len)
    let mut total = 0usize;
    for i in 0..app.blocks.len() {
        total += gap_before(app, i);
        let h = usize::from(needs_header(app, i));
        let len = app.blocks[i].cache.as_ref().map(|c| c.1.len()).unwrap_or(0);
        spans.push((total, h, len));
        total += h + len;
    }
    app.layout.spans = spans.clone();
    let indicator = app.streaming;
    if indicator {
        total += 2;
    }

    let view_h = area.height as usize;
    let max_scroll = total.saturating_sub(view_h);
    if total > app.layout.total_lines && app.scroll > 0.0 && app.layout.total_lines > 0 {
        let d = (total - app.layout.total_lines) as f32;
        app.scroll += d;
        app.scroll_f += d;
    }
    app.layout.total_lines = total;
    app.layout.max_scroll = max_scroll as f32;
    let offset = (app.scroll_f.round().max(0.0) as usize).min(max_scroll);
    let start = max_scroll - offset;
    let end = start + view_h;
    app.layout.chat_start = start;

    let header_line = claude_header(th, app, now);
    for (i, &(s, h, len)) in spans.iter().enumerate() {
        let block_end = s + h + len;
        if block_end <= start || s >= end {
            continue;
        }
        if h == 1 && s >= start && s < end {
            buf.set_line(x0, area.y + (s - start) as u16, &header_line, cw);
        }
        let lines = &app.blocks[i].cache.as_ref().unwrap().1;
        for (li, line) in lines.iter().enumerate() {
            let abs = s + h + li;
            if abs < start || abs >= end {
                continue;
            }
            buf.set_line(x0, area.y + (abs - start) as u16, line, cw);
        }
        let top = (s + h).max(start);
        let bot = block_end.min(end);
        if bot > top {
            app.layout.blocks.push((
                Rect::new(x0, area.y + (top - start) as u16, cw, (bot - top) as u16),
                i,
            ));
        }
    }

    if indicator {
        let abs = total - 1;
        if abs >= start && abs < end {
            let line = thinking_line(app, th, now);
            buf.set_line(x0, area.y + (abs - start) as u16, &line, cw);
        }
    }

    // graphic themes: the newest characters of a streaming reply flicker in as noise
    if th.graphic
        && app.streaming
        && let Some(&(rect, i)) = app.layout.blocks.last()
        && i + 1 == app.blocks.len()
        && matches!(app.blocks[i].kind, BlockKind::Assistant(_))
    {
        let tick = (now.duration_since(app.started).as_millis() / 45) as u32;
        let mut left = 5u32;
        'rows: for y in (rect.top()..rect.bottom()).rev() {
            for x in (rect.left()..rect.right()).rev() {
                let Some(c) = buf.cell_mut((x, y)) else { continue };
                if c.symbol() == " " || sw(c.symbol()) != 1 {
                    continue;
                }
                let k = left as f32 / 5.0;
                c.set_symbol(gfx::noise_at(tick, x as u32 * 31 + y as u32)).set_fg(mix(th.text, th.accent, k));
                left -= 1;
                if left == 0 {
                    break 'rows;
                }
            }
            if left < 5 {
                break;
            }
        }
    }

    // mouse selection highlight
    if let Some(sel) = app.selection {
        let hl = mix(th.bg, th.accent, 0.38);
        for abs in start..end {
            let Some((c0, c1)) = sel.cols(abs) else { continue };
            let y = area.y + (abs - start) as u16;
            let x_end = (x0 as u32 + c1.min(cw) as u32).min(x0 as u32 + cw as u32) as u16;
            for x in (x0 + c0.min(cw))..x_end {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_bg(hl).set_fg(th.text);
                }
            }
        }
    }

    // scrollbar
    if max_scroll > 0 {
        let track = area.height as usize;
        let thumb = (track * track / total).max(1);
        let pos = (start * (track - thumb)) / max_scroll.max(1);
        let x = area.right().saturating_sub(1);
        for y in 0..track {
            let (sym, color) = if y >= pos && y < pos + thumb {
                ("┃", mix(th.border, th.accent, 0.45))
            } else {
                ("│", mix(th.bg, th.border, 0.5))
            };
            if let Some(c) = buf.cell_mut((x, area.y + y as u16)) {
                c.set_symbol(sym).set_fg(color);
            }
        }
    }

    // jump-to-bottom pill
    if offset > 2 {
        let label = if app.streaming { " ↓ new output · ctrl+l " } else { " ↓ jump to latest · ctrl+l " };
        let w = sw(label) as u16;
        let r = Rect::new(area.x + (area.width.saturating_sub(w)) / 2, area.bottom() - 1, w, 1);
        buf.set_string(r.x, r.y, label, Style::default().fg(th.text).bg(th.surface2));
    }
}

fn thinking_line(app: &App, th: &Theme, now: Instant) -> Line<'static> {
    if th.graphic {
        return thinking_line_graphic(app, th, now);
    }
    const STARS: &[&str] = &["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];
    let start = app.turn_started.unwrap_or(now);
    let el = now.duration_since(start).as_secs_f32();
    let ms = now.duration_since(app.started).as_millis();
    let star = STARS[(ms / 110) as usize % STARS.len()];
    let mut spans = vec![Span::styled(
        format!("{star} "),
        Style::default().fg(gradient(&th.grad, el * 0.4)).add_modifier(Modifier::BOLD),
    )];
    let verb = format!("{}…", app.verb);
    let n = verb.chars().count() as f32;
    let pos = (el * 14.0) % (n + 10.0) - 5.0;
    for (i, c) in verb.chars().enumerate() {
        let d = (i as f32 - pos).abs();
        let k = (1.0 - d / 3.5).max(0.0);
        let hi = if th.dark { Color::Rgb(255, 255, 255) } else { th.text };
        let color = mix(th.accent, hi, k * 0.85);
        spans.push(Span::styled(c.to_string(), Style::default().fg(color).add_modifier(Modifier::BOLD)));
    }
    let toks = fmt_tokens((app.out_chars / 4) as u64);
    let mut meta = format!("  {} · ↓ {toks} tokens · esc to interrupt", util::fmt_secs(el as f64));
    if !app.queue.is_empty() {
        meta.push_str(&format!(" · {} queued", app.queue.len()));
    }
    spans.push(Span::styled(meta, Style::default().fg(th.faint)));
    Line::from(spans)
}

/// `◢ ▰▰▰▱▱▱▱▱▱▱  WEAVING  //  T+00:12.4  //  ↓ 1.2k TOK  //  ESC ABORT`
fn thinking_line_graphic(app: &App, th: &Theme, now: Instant) -> Line<'static> {
    let start = app.turn_started.unwrap_or(now);
    let el = now.duration_since(start).as_secs_f32();
    let tick = (now.duration_since(app.started).as_millis() / 70) as u32;
    let bold = Modifier::BOLD;
    let mut spans = vec![Span::styled("◢ ", Style::default().fg(th.accent).add_modifier(bold))];
    const SEGS: u32 = 12;
    for i in 0..SEGS {
        let lit = (i + SEGS * 4 - tick % (SEGS * 2)) % (SEGS * 2) < 4;
        let (sym, c) = if lit { ("▰", th.accent) } else { ("▱", th.border) };
        spans.push(Span::styled(sym, Style::default().fg(c)));
    }
    spans.push(Span::raw("  "));
    // verb, with the odd character glitching to noise
    let verb = app.verb.to_uppercase();
    let glitch_tick = tick / 2;
    for (i, c) in verb.chars().enumerate() {
        if gfx::chance(glitch_tick, i as u32) < 0.06 {
            spans.push(Span::styled(gfx::noise_at(glitch_tick, i as u32), Style::default().fg(th.accent2).add_modifier(bold)));
        } else {
            spans.push(Span::styled(c.to_string(), Style::default().fg(th.text).add_modifier(bold)));
        }
    }
    let sep = Span::styled("  //  ", Style::default().fg(th.border));
    let toks = fmt_tokens((app.out_chars / 4) as u64).to_uppercase();
    let mins = (el / 60.0) as u32;
    let secs = el % 60.0;
    let mut meta = vec![format!("T+{mins:02}:{secs:04.1}"), format!("↓ {toks} TOK"), "ESC ABORT".to_string()];
    if !app.queue.is_empty() {
        meta.push(format!("{} QUEUED", app.queue.len()));
    }
    for m in meta {
        spans.push(sep.clone());
        spans.push(Span::styled(m, Style::default().fg(th.muted)));
    }
    Line::from(spans)
}

// ───────────────────────── input ─────────────────────────

fn perimeter(r: Rect) -> Vec<(u16, u16)> {
    let mut v = Vec::new();
    if r.width < 2 || r.height < 2 {
        return v;
    }
    for x in r.left()..r.right() {
        v.push((x, r.top()));
    }
    for y in r.top() + 1..r.bottom() {
        v.push((r.right() - 1, y));
    }
    for x in (r.left()..r.right() - 1).rev() {
        v.push((x, r.bottom() - 1));
    }
    for y in (r.top() + 1..r.bottom() - 1).rev() {
        v.push((r.left(), y));
    }
    v
}

fn draw_input(f: &mut Frame, app: &App, area: Rect, now: Instant) {
    let th = app.theme();
    let focused = !app.sidebar_focus && app.modal.is_none();
    let base = if focused { mix(th.border, th.accent, 0.45) } else { th.border };
    let block = WBlock::bordered()
        .border_type(th.border_type())
        .border_style(Style::default().fg(base))
        .style(Style::default().bg(th.surface));
    let inner = block.inner(area);
    block.render(area, f.buffer_mut());

    // flowing gradient border while Claude works
    if app.streaming {
        let t = now.duration_since(app.started).as_secs_f32();
        let per = perimeter(area);
        let n = per.len().max(1) as f32;
        let buf = f.buffer_mut();
        if th.graphic {
            // two data packets chasing round the frame
            let head = t * 46.0;
            for (k, (x, y)) in per.iter().enumerate() {
                let mut glow: f32 = 0.0;
                for off in [0.0, n / 2.0] {
                    let d = (head + off - k as f32).rem_euclid(n);
                    if d < 10.0 {
                        glow = glow.max(1.0 - d / 10.0);
                    }
                }
                if let Some(cell) = buf.cell_mut((*x, *y)) {
                    cell.set_fg(mix(th.border, th.accent, glow));
                }
            }
        } else {
            for (k, (x, y)) in per.iter().enumerate() {
                let c = gradient(&th.grad, k as f32 / n * 2.0 - t * 0.35);
                if let Some(cell) = buf.cell_mut((*x, *y)) {
                    cell.set_fg(c);
                }
            }
        }
    }

    // mode tag on the top border
    let mode_tag = format!(" {} {} ", app.mode.glyph(), app.mode.label());
    let mc = mode_color(app.mode, th);
    let mx = area.right().saturating_sub(sw(&mode_tag) as u16 + 2);
    if app.mode != PermMode::Default {
        f.buffer_mut().set_string(mx, area.y, &mode_tag, Style::default().fg(mc).bg(th.surface));
    }

    let text_x = inner.x + 3;
    let text_w = inner.width.saturating_sub(4) as usize;
    let (rows, (cr, cc)) = app.input.layout(text_w.max(4));
    let vis = inner.height as usize;
    let first = if cr >= vis { cr + 1 - vis } else { 0 };
    let buf = f.buffer_mut();
    let prompt_color = if app.streaming { th.faint } else { th.accent };
    buf.set_string(inner.x + 1, inner.y, "❯", Style::default().fg(prompt_color).add_modifier(Modifier::BOLD));
    if app.input.is_empty() {
        let ph = if app.streaming {
            "Claude is working… type to queue a follow-up"
        } else {
            "Ask Claude anything…   / commands · ctrl+k palette · shift+enter newline"
        };
        buf.set_string(text_x, inner.y, truncate(ph, text_w), Style::default().fg(th.faint).bg(th.surface));
    } else {
        for (i, row) in rows.iter().skip(first).take(vis).enumerate() {
            buf.set_string(text_x, inner.y + i as u16, row, Style::default().fg(th.text).bg(th.surface));
        }
    }
    if focused {
        f.set_cursor_position((text_x + cc as u16, inner.y + (cr - first) as u16));
    }
}

fn draw_hint(buf: &mut Buffer, app: &App, area: Rect, th: &Theme) {
    let left = if app.sidebar_focus {
        "↑↓ select · enter open · n new chat · tab back to input · esc close"
    } else if app.streaming {
        "esc interrupt · ctrl+o expand tools · enter to queue"
    } else {
        "enter send · shift+enter newline · ctrl+b chats · shift+tab mode · F1 help"
    };
    buf.set_string(area.x + 1, area.y, truncate(left, area.width as usize - 2), Style::default().fg(th.faint));
}

fn mode_color(m: PermMode, th: &Theme) -> Color {
    match m {
        PermMode::Default => th.muted,
        PermMode::AcceptEdits => th.success,
        PermMode::Auto => th.accent,
        PermMode::Plan => th.info,
        PermMode::Bypass => th.error,
    }
}

// ───────────────────────── chrome ─────────────────────────

fn draw_header(buf: &mut Buffer, app: &App, area: Rect, now: Instant) {
    let th = app.theme();
    fill(buf, area, Style::default().bg(th.surface));
    let t = now.duration_since(app.started).as_secs_f32();
    let phase = if app.streaming { t * 0.5 } else { 0.0 };
    let name = " ✻ phosphor";
    let mut x = area.x;
    if th.graphic {
        let label = " ◢ PHOSPHOR ";
        buf.set_string(x, area.y, label, Style::default().fg(th.bg).bg(th.accent).add_modifier(Modifier::BOLD));
        x += sw(label) as u16;
        // live hex ticker while working, static code when idle
        let code = if app.streaming {
            let v = (t * 997.0) as u32;
            format!(" {:04X}.{:02X} ", v & 0xffff, (v >> 3) & 0xff)
        } else {
            " SYS.IDLE ".to_string()
        };
        let c = if app.streaming { th.accent2 } else { th.faint };
        buf.set_string(x, area.y, &code, Style::default().fg(c).bg(th.surface));
        x += sw(&code) as u16;
    }
    for (i, c) in name.chars().enumerate().filter(|_| !th.graphic) {
        let col = gradient(&th.grad, i as f32 / 14.0 * 0.6 - phase);
        buf.set_string(x, area.y, c.to_string(), Style::default().fg(col).bg(th.surface).add_modifier(Modifier::BOLD));
        x += util::cw(c) as u16;
    }
    // model badge on the right, with a theme-mode marker
    let badge = format!(" ◆ {} ", app.model_label());
    let tmark = if app.follow_system { " ◐ auto " } else { " ◑ fixed " };
    let tmx = area.right().saturating_sub((sw(&badge) + sw(tmark)) as u16 + 2);
    buf.set_string(tmx, area.y, tmark, Style::default().fg(th.faint).bg(th.surface));
    let bx = area.right().saturating_sub(sw(&badge) as u16 + 1);
    buf.set_string(bx, area.y, &badge, Style::default().fg(th.accent2).bg(mix(th.surface, th.accent2, 0.15)));
    // title centered
    let title = app.session_title.as_deref().unwrap_or("New chat");
    let room = (tmx.saturating_sub(x + 4)) as usize;
    let title = truncate(title, room);
    let tw = sw(&title) as u16;
    let tx = (area.x + (area.width.saturating_sub(tw)) / 2).max(x + 2);
    buf.set_string(tx, area.y, &title, Style::default().fg(th.muted).bg(th.surface));
}

fn draw_status(buf: &mut Buffer, app: &App, area: Rect, th: &Theme) {
    fill(buf, area, Style::default().bg(th.surface));
    let mc = mode_color(app.mode, th);
    let pill = format!(" {} {} ", app.mode.glyph(), app.mode.label());
    buf.set_string(area.x, area.y, &pill, Style::default().fg(th.bg).bg(mc).add_modifier(Modifier::BOLD));
    let mut x = area.x + sw(&pill) as u16 + 1;
    let cwd = util::shorten_home(&app.cwd.to_string_lossy());
    buf.set_string(x, area.y, format!(" {cwd}"), Style::default().fg(th.muted).bg(th.surface));
    x += sw(&cwd) as u16 + 2;

    let mut right = Vec::new();
    if app.ctx_tokens > 0 {
        right.push(format!("ctx {}", fmt_tokens(app.ctx_tokens)));
    }
    if app.session_cost > 0.0 {
        right.push(format!("${:.3}", app.session_cost));
    }
    right.push("ctrl+k commands".into());
    let r = format!("{} ", right.join("  ·  "));
    let rx = area.right().saturating_sub(sw(&r) as u16);
    if rx > x {
        buf.set_string(rx, area.y, &r, Style::default().fg(th.faint).bg(th.surface));
    }

    // plan usage meters, just left of the right-hand stats
    let meters = usage_meters(app, th);
    let mw = util::line_width(&meters) as u16;
    if mw > 0 && rx > x + mw + 5 {
        let mx = rx - mw - 5;
        buf.set_line(mx, area.y, &meters, mw);
        buf.set_string(mx + mw, area.y, "  ·  ", Style::default().fg(th.faint).bg(th.surface));
    }
}

/// green → amber → red as a window fills up
pub fn usage_color(th: &Theme, used: f32) -> Color {
    if used < 0.5 {
        th.success
    } else if used < 0.8 {
        mix(th.success, th.warning, (used - 0.5) / 0.3)
    } else {
        mix(th.warning, th.error, ((used - 0.8) / 0.2).min(1.0))
    }
}

fn usage_meters(app: &App, th: &Theme) -> Line<'static> {
    const CELLS: usize = 6;
    let bg = th.surface;
    let mut spans = Vec::new();
    for (i, w) in app.usage.windows.iter().take(2).enumerate() {
        if i > 0 {
            spans.push(Span::styled("  ", Style::default().bg(bg)));
        }
        let c = usage_color(th, w.used);
        let filled = ((w.used.min(1.0) * CELLS as f32).round() as usize).min(CELLS);
        spans.push(Span::styled(format!("{} ", w.short()), Style::default().fg(th.muted).bg(bg)));
        spans.push(Span::styled("━".repeat(filled), Style::default().fg(c).bg(bg)));
        spans.push(Span::styled("─".repeat(CELLS - filled), Style::default().fg(th.border).bg(bg)));
        spans.push(Span::styled(
            format!(" {:.0}% left", w.left() * 100.0),
            Style::default().fg(if w.used >= 0.8 { c } else { th.faint }).bg(bg),
        ));
    }
    Line::from(spans)
}

fn draw_slash(buf: &mut Buffer, app: &App, input: Rect, th: &Theme) {
    let items = app.slash_matches();
    let h = items.len().min(10) as u16 + 2;
    let w = input.width.min(56);
    let r = Rect::new(input.x, input.y.saturating_sub(h), w, h);
    Clear.render(r, buf);
    let block = WBlock::bordered()
        .border_type(th.border_type())
        .border_style(Style::default().fg(mix(th.border, th.accent, 0.4)))
        .style(Style::default().bg(th.surface));
    let inner = block.inner(r);
    block.render(r, buf);
    for (i, (cmd, desc)) in items.iter().take(10).enumerate() {
        let y = inner.y + i as u16;
        let sel = i == app.slash_sel.min(items.len() - 1);
        let bg = if sel { th.surface2 } else { th.surface };
        fill(buf, Rect::new(inner.x, y, inner.width, 1), Style::default().bg(bg));
        if sel {
            buf.set_string(inner.x, y, "▌", Style::default().fg(th.accent).bg(bg));
        }
        buf.set_string(inner.x + 2, y, *cmd, Style::default().fg(if sel { th.accent } else { th.text }).bg(bg).add_modifier(Modifier::BOLD));
        buf.set_string(
            inner.x + 13,
            y,
            truncate(desc, inner.width.saturating_sub(14) as usize),
            Style::default().fg(th.muted).bg(bg),
        );
    }
}

fn draw_at(buf: &mut Buffer, app: &App, input: Rect, th: &Theme) {
    let items = app.at_matches();
    let h = items.len().max(1) as u16 + 2;
    let w = input.width.min(72);
    let r = Rect::new(input.x, input.y.saturating_sub(h), w, h);
    Clear.render(r, buf);
    let title = if th.graphic { " FILES " } else { " Files " };
    let block = WBlock::bordered()
        .border_type(th.border_type())
        .border_style(Style::default().fg(mix(th.border, th.accent, 0.4)))
        .title(Span::styled(title, Style::default().fg(th.faint)))
        .style(Style::default().bg(th.surface));
    let inner = block.inner(r);
    block.render(r, buf);
    if items.is_empty() {
        buf.set_string(inner.x + 2, inner.y, "Indexing files…", Style::default().fg(th.faint));
        return;
    }
    for (i, path) in items.iter().enumerate() {
        let y = inner.y + i as u16;
        let sel = i == app.at_sel.min(items.len() - 1);
        let bg = if sel { th.surface2 } else { th.surface };
        fill(buf, Rect::new(inner.x, y, inner.width, 1), Style::default().bg(bg));
        if sel {
            buf.set_string(inner.x, y, "▌", Style::default().fg(th.accent).bg(bg));
        }
        let is_dir = path.ends_with('/');
        let trimmed = path.trim_end_matches('/');
        let (dir, name) = match trimmed.rfind('/') {
            Some(k) => (&trimmed[..=k], &trimmed[k + 1..]),
            None => ("", trimmed),
        };
        let (icon, icon_c) = if is_dir { ("▸", th.info) } else { ("·", th.faint) };
        buf.set_string(inner.x + 2, y, icon, Style::default().fg(icon_c).bg(bg));
        let room = inner.width.saturating_sub(5) as usize;
        let name = if is_dir { format!("{name}/") } else { name.to_string() };
        let name_c = if is_dir { th.info } else if sel { th.accent } else { th.text };
        let nw = sw(&name).min(room);
        buf.set_string(inner.x + 4, y, truncate(&name, room), Style::default().fg(name_c).bg(bg).add_modifier(Modifier::BOLD));
        if !dir.is_empty() && nw + 2 < room {
            let d = truncate_left(dir, room - nw - 2);
            buf.set_string(inner.x + 4 + nw as u16 + 2, y, d, Style::default().fg(th.faint).bg(bg));
        }
    }
}

/// Keep the end of a long path: `…/ui/widgets/`.
fn truncate_left(s: &str, max: usize) -> String {
    if sw(s) <= max {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut w = 1;
    for c in s.chars().rev() {
        w += util::cw(c);
        if w > max {
            break;
        }
        out.push(c);
    }
    out.reverse();
    format!("…{}", out.into_iter().collect::<String>())
}

fn draw_toasts(buf: &mut Buffer, app: &App, full: Rect, now: Instant, th: &Theme) {
    let mut y = full.y + 2;
    for t in app.toasts.iter().rev() {
        let age = now.duration_since(t.born).as_secs_f32();
        let remaining = t.life - age;
        let (icon, color) = match t.level {
            Level::Info => ("●", th.info),
            Level::Success => ("✓", th.success),
            Level::Warn => ("▲", th.warning),
            Level::Error => ("✗", th.error),
        };
        let text = truncate(&t.text, 76);
        let w = sw(&text) as u16 + 6;
        let slide = 1.0 - util::ease_out_cubic(age / 0.35);
        let fade = if remaining < 0.45 { 1.0 - remaining / 0.45 } else { 0.0 };
        let x = full.right().saturating_sub(w + 2) + ((w + 2) as f32 * slide) as u16;
        let r = Rect::new(x, y, w.min(full.right().saturating_sub(x)), 3).intersection(full);
        if r.width > 2 {
            let bg = mix(th.surface2, th.bg, fade);
            let border = mix(mix(th.border, color, 0.5), th.bg, fade);
            Clear.render(r, buf);
            let block = WBlock::bordered()
                .border_type(th.border_type())
                .border_style(Style::default().fg(border))
                .style(Style::default().bg(bg));
            let inner = block.inner(r);
            block.render(r, buf);
            buf.set_string(inner.x + 1, inner.y, icon, Style::default().fg(mix(color, th.bg, fade)).bg(bg));
            let room = inner.width.saturating_sub(3) as usize;
            buf.set_string(inner.x + 3, inner.y, truncate(&text, room), Style::default().fg(mix(th.text, th.bg, fade)).bg(bg));
        }
        y += 3;
    }
}

/// Plain text of chat content line `abs` (empty for gaps and headers).
fn content_line_text(app: &App, abs: usize) -> String {
    for (i, &(s, h, len)) in app.layout.spans.iter().enumerate() {
        if abs >= s + h && abs < s + h + len {
            if let Some((_, lines)) = &app.blocks[i].cache
                && let Some(l) = lines.get(abs - s - h)
            {
                return l.spans.iter().map(|sp| sp.content.as_ref()).collect();
            }
            break;
        }
    }
    String::new()
}

/// Characters of `text` whose display columns start inside [from, to).
fn slice_cols(text: &str, from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut col = 0usize;
    for c in text.chars() {
        let w = util::cw(c);
        if col >= to {
            break;
        }
        if col >= from || (w == 0 && col > from) {
            out.push(c);
        }
        col += w;
    }
    out
}

/// The text covered by a mouse selection, with trailing blanks and common indent removed.
pub fn selection_text(app: &App, sel: &crate::app::Selection) -> String {
    let ((l0, _), (l1, _)) = sel.ordered();
    let mut lines: Vec<String> = (l0..=l1)
        .map(|abs| {
            let (from, to) = sel.cols(abs).unwrap_or((0, 0));
            slice_cols(&content_line_text(app, abs), from as usize, to as usize).trim_end().to_string()
        })
        .collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    while lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    if lines.len() > 1 {
        let indent = lines
            .iter()
            .skip(1)
            .filter(|l| !l.is_empty())
            .map(|l| l.len() - l.trim_start_matches(' ').len())
            .min()
            .unwrap_or(0);
        for l in lines.iter_mut().skip(1) {
            let n = indent.min(l.len() - l.trim_start_matches(' ').len());
            l.drain(..n);
        }
        let first = &mut lines[0];
        let n = indent.min(first.len() - first.trim_start_matches(' ').len());
        first.drain(..n);
    }
    lines.join("\n")
}
