use std::time::Instant;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, Widget},
    Frame,
};
use serde_json::Value;

use crate::{
    app::{App, Modal, MODELS},
    markdown,
    theme::{mix, Theme, THEMES},
    ui::blocks::{display_name, tool_arg},
    util::{dim_area, fill, fill_line, sw, truncate, truncate_line},
};

fn panel(buf: &mut Buffer, r: Rect, th: &Theme, border: Color, title: &str) -> Rect {
    Clear.render(r, buf);
    let mut b = Block::bordered()
        .border_type(th.border_type())
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(th.surface).fg(th.text));
    if th.graphic {
        // graphic chrome: inverted uppercase label, accent corner ticks
        if !title.is_empty() {
            b = b.title(Line::from(Span::styled(
                format!(" {} ", title.to_uppercase()),
                Style::default().fg(th.bg).bg(border).add_modifier(Modifier::BOLD),
            )));
        }
    } else if !title.is_empty() {
        b = b.title(Line::from(Span::styled(
            format!(" {title} "),
            Style::default().fg(border).add_modifier(Modifier::BOLD),
        )));
    }
    let inner = b.inner(r);
    b.render(r, buf);
    if th.graphic && r.width > 4 && r.height > 2 {
        let st = Style::default().fg(th.accent);
        let (l, rt, t, bt) = (r.left(), r.right() - 1, r.top(), r.bottom() - 1);
        buf.set_string(l, bt, "┗━", st);
        buf.set_string(rt - 1, bt, "━┛", st);
        buf.set_string(rt - 1, t, "━┓", st);
        if let Some(c) = buf.cell_mut((l, t + 1)) {
            c.set_symbol("┃").set_fg(th.accent);
        }
        let code = format!("{:02X}", title.len() * 7 % 256);
        buf.set_string(rt.saturating_sub(4), bt, code, Style::default().fg(th.faint).bg(th.surface));
    }
    inner
}

fn row_bg(buf: &mut Buffer, inner: Rect, y: u16, sel: bool, th: &Theme) -> Color {
    let bg = if sel { th.surface2 } else { th.surface };
    fill(buf, Rect::new(inner.x, y, inner.width, 1), Style::default().bg(bg));
    if sel {
        buf.set_string(inner.x, y, "▌", Style::default().fg(th.accent).bg(bg));
    }
    bg
}

pub fn draw(f: &mut Frame, app: &mut App, now: Instant) {
    let th: &'static Theme = app.theme();
    let full = f.area();
    let toward = if th.dark { Color::Rgb(0, 0, 0) } else { mix(th.bg, Color::Rgb(0, 0, 0), 0.35) };
    dim_area(f.buffer_mut(), full, toward, 0.55 * app.modal_anim);
    let blink = (now.duration_since(app.started).as_millis() / 530).is_multiple_of(2);
    let border = mix(th.border, th.accent, 0.6);
    let buf = f.buffer_mut();

    app.layout.modal_items.clear();
    let Some(modal) = &app.modal else { return };
    let mut items: Vec<(Rect, usize)> = Vec::new();
    let mut plan_max = 0u16;
    let rect = match modal {
        Modal::Projects { query, sel, list } => {
            let rows = crate::app::project_rows(list, query, &app.cwd);
            let w = full.width.saturating_sub(4).min(76);
            let view = rows.len().clamp(1, 12);
            let h = view as u16 + 5;
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height / 6, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Projects");
            buf.set_string(inner.x + 1, inner.y, "❯ ", Style::default().fg(th.accent).add_modifier(Modifier::BOLD));
            if query.is_empty() {
                buf.set_string(inner.x + 4, inner.y, "Search projects, or type a path like ~/Repos/new…", Style::default().fg(th.faint));
            } else {
                buf.set_string(inner.x + 3, inner.y, query.as_str(), Style::default().fg(th.text));
            }
            if blink {
                let cx = inner.x + 3 + sw(query) as u16;
                buf.set_string(cx, inner.y, "▏", Style::default().fg(th.accent));
            }
            buf.set_string(inner.x, inner.y + 1, "─".repeat(inner.width as usize), Style::default().fg(th.border));
            if rows.is_empty() {
                buf.set_string(inner.x + 2, inner.y + 2, "No matching projects", Style::default().fg(th.faint));
            }
            let sel = (*sel).min(rows.len().saturating_sub(1));
            let first = if sel >= view { sel + 1 - view } else { 0 };
            for (i, row) in rows.iter().enumerate().skip(first).take(view) {
                let y = inner.y + 2 + (i - first) as u16;
                let s = i == sel;
                let bg = row_bg(buf, inner, y, s, th);
                let (icon, ic) = if row.typed { ("＋", th.success) } else if row.current { ("●", th.accent) } else { ("◆", th.faint) };
                buf.set_string(inner.x + 2, y, icon, Style::default().fg(ic).bg(bg));
                let name_w = (inner.width as usize).saturating_sub(40).max(12);
                let name = truncate(&row.name, name_w);
                let nfg = if s { th.text } else { th.muted };
                buf.set_string(inner.x + 5, y, &name, Style::default().fg(nfg).bg(bg).add_modifier(Modifier::BOLD));
                // dim parent folder after the name
                if !row.typed {
                    let parent = row.path.parent().map(|p| crate::util::shorten_home(&p.to_string_lossy())).unwrap_or_default();
                    let px = inner.x + 5 + sw(&name) as u16 + 2;
                    let room = inner.right().saturating_sub(px + sw(&row.sub) as u16 + 3) as usize;
                    if room > 4 {
                        buf.set_string(px, y, truncate(&parent, room), Style::default().fg(th.faint).bg(bg));
                    }
                }
                let sx = inner.right().saturating_sub(sw(&row.sub) as u16 + 1);
                let sc = if row.current { th.accent } else { th.faint };
                let sub = if row.current { "current" } else { row.sub.as_str() };
                let sx = if row.current { inner.right().saturating_sub(8) } else { sx };
                buf.set_string(sx, y, sub, Style::default().fg(sc).bg(bg));
                items.push((Rect::new(inner.x, y, inner.width, 1), i));
            }
            buf.set_string(
                inner.x + 2,
                inner.bottom() - 1,
                truncate("↑↓ select · enter open · type ~/path to open any folder · esc close", inner.width as usize - 3),
                Style::default().fg(th.faint),
            );
            r
        }
        Modal::Plan { input, sel, scroll, feedback, .. } => {
            draw_plan(buf, full, th, input, *sel, *scroll, feedback, blink, &mut items, &mut plan_max)
        }
        Modal::Question(q) => draw_question(buf, full, th, q, blink, &mut items),
        Modal::Palette { query, sel } => {
            let items = app.palette_items(query);
            let w = full.width.saturating_sub(4).min(66);
            let list_h = items.len().clamp(1, 14) as u16;
            let h = list_h + 4;
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height / 6, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Commands");
            buf.set_string(inner.x + 1, inner.y, "❯ ", Style::default().fg(th.accent).add_modifier(Modifier::BOLD));
            if query.is_empty() {
                buf.set_string(inner.x + 4, inner.y, "Type to search…", Style::default().fg(th.faint));
            } else {
                buf.set_string(inner.x + 3, inner.y, query.as_str(), Style::default().fg(th.text));
            }
            if blink {
                let cx = inner.x + 3 + sw(query) as u16;
                buf.set_string(cx, inner.y, "▏", Style::default().fg(th.accent));
            }
            buf.set_string(inner.x, inner.y + 1, "─".repeat(inner.width as usize), Style::default().fg(th.border));
            let sel = (*sel).min(items.len().saturating_sub(1));
            let view = list_h as usize;
            let first = if sel >= view { sel + 1 - view } else { 0 };
            if items.is_empty() {
                buf.set_string(inner.x + 2, inner.y + 2, "No matches", Style::default().fg(th.faint));
            }
            for (i, c) in items.iter().enumerate().skip(first).take(view) {
                let y = inner.y + 2 + (i - first) as u16;
                let s = i == sel;
                let bg = row_bg(buf, inner, y, s, th);
                let fg = if s { th.text } else { th.muted };
                buf.set_string(inner.x + 2, y, truncate(&c.label, inner.width as usize - 16), Style::default().fg(fg).bg(bg));
                let hx = inner.right().saturating_sub(sw(&c.hint) as u16 + 1);
                let hc = if c.hint == "current" { th.accent } else { th.faint };
                buf.set_string(hx, y, &c.hint, Style::default().fg(hc).bg(bg));
            }
            r
        }
        Modal::Models { sel } => {
            let w = full.width.saturating_sub(4).min(60);
            let h = MODELS.len() as u16 * 2 + 3;
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height / 5, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Model");
            for (i, m) in MODELS.iter().enumerate() {
                let y = inner.y + 1 + i as u16 * 2;
                let s = i == *sel;
                let bg = row_bg(buf, inner, y, s, th);
                let cur = i == app.model_idx;
                buf.set_string(inner.x + 2, y, format!("{}", i + 1), Style::default().fg(th.faint).bg(bg));
                buf.set_string(
                    inner.x + 5,
                    y,
                    m.name,
                    Style::default().fg(if s { th.text } else { th.muted }).bg(bg).add_modifier(Modifier::BOLD),
                );
                buf.set_string(inner.x + 18, y, truncate(m.desc, inner.width as usize - 22), Style::default().fg(th.faint).bg(bg));
                if cur {
                    buf.set_string(inner.right() - 2, y, "●", Style::default().fg(th.accent).bg(bg));
                }
            }
            r
        }
        Modal::Themes { sel, original_auto, .. } => {
            let w = full.width.saturating_sub(4).min(56);
            let h = THEMES.len() as u16 + 7;
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height / 5, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Theme");

            // Auto row: half dark / half light swatch
            let y = inner.y + 1;
            let s = *sel == 0;
            let bg = row_bg(buf, inner, y, s, th);
            let (d, l) = (&THEMES[app.dark_idx], &THEMES[app.light_idx]);
            let mut x = inner.x + 2;
            for c in [d.grad[0], d.bg, d.surface2, l.surface2, l.bg, l.grad[0]] {
                buf.set_string(x, y, "██", Style::default().fg(c).bg(bg));
                x += 2;
            }
            buf.set_string(x + 2, y, "Auto", Style::default().fg(if s { th.text } else { th.muted }).bg(bg).add_modifier(Modifier::BOLD));
            let now = match app.system_dark {
                Some(true) => "system: dark",
                Some(false) => "system: light",
                None => "system: unknown",
            };
            let nx = inner.right().saturating_sub(sw(now) as u16 + 3);
            buf.set_string(nx, y, now, Style::default().fg(th.faint).bg(bg));
            if *original_auto {
                buf.set_string(inner.right() - 2, y, "●", Style::default().fg(th.accent).bg(bg));
            }
            let sub = format!("follows desktop · {} / {}", d.name, l.name);
            buf.set_string(inner.x + 4, y + 1, truncate(&sub, inner.width as usize - 6), Style::default().fg(th.faint));

            for (i, t) in THEMES.iter().enumerate() {
                let y = inner.y + 3 + i as u16;
                let s = i + 1 == *sel;
                let bg = row_bg(buf, inner, y, s, th);
                let mut x = inner.x + 2;
                for c in t.grad.iter().chain([t.bg, t.surface2].iter()) {
                    buf.set_string(x, y, "██", Style::default().fg(*c).bg(bg));
                    x += 2;
                }
                buf.set_string(x + 2, y, t.name, Style::default().fg(if s { th.text } else { th.muted }).bg(bg));
                let tag = if i == app.dark_idx {
                    "dark pick"
                } else if i == app.light_idx {
                    "light pick"
                } else if t.dark {
                    "dark"
                } else {
                    "light"
                };
                let tx = inner.right().saturating_sub(sw(tag) as u16 + 3);
                buf.set_string(tx, y, tag, Style::default().fg(th.faint).bg(bg));
            }
            buf.set_string(
                inner.x + 2,
                inner.bottom() - 1,
                &truncate("↑↓ preview · enter apply · a pick fills its light/dark slot", inner.width as usize - 3),
                Style::default().fg(th.faint),
            );
            r
        }
        Modal::Help => {
            let keys: &[(&str, &str)] = &[
                ("enter", "send message"),
                ("shift/alt+enter", "new line"),
                ("esc", "interrupt Claude"),
                ("ctrl+k / ctrl+p", "command palette"),
                ("ctrl+b", "chat history sidebar"),
                ("alt+p", "open another project"),
                ("ctrl+n", "new chat"),
                ("shift+tab", "cycle permission mode"),
                ("alt+m", "switch model"),
                ("ctrl+t", "cycle theme"),
                ("ctrl+o", "expand all tool output"),
                ("click", "expand a tool card"),
                ("drag", "select & copy text"),
                ("ctrl+v", "paste image from clipboard"),
                ("@", "mention a file"),
                ("pgup/pgdn, wheel", "scroll"),
                ("ctrl+l", "jump to latest"),
                ("↑ / ↓", "prompt history"),
                ("ctrl+c ×2", "quit"),
            ];
            let w = full.width.saturating_sub(4).min(56);
            let h = keys.len() as u16 + 4;
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height.saturating_sub(h) / 2, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Keyboard shortcuts");
            for (i, (k, d)) in keys.iter().enumerate() {
                let y = inner.y + 1 + i as u16;
                if y >= inner.bottom() {
                    break;
                }
                buf.set_string(inner.x + 2, y, format!("{k:>18}"), Style::default().fg(th.accent2).add_modifier(Modifier::BOLD));
                buf.set_string(inner.x + 22, y, *d, Style::default().fg(th.muted));
            }
            r
        }
        Modal::Usage => {
            let w = full.width.saturating_sub(4).min(62);
            let n = app.usage.windows.len() as u16;
            let h = if n == 0 { 9 } else { n * 4 + 5 };
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height.saturating_sub(h) / 2, w, h).intersection(full);
            let inner = panel(buf, r, th, border, "Plan usage");
            let x = inner.x + 2;
            let iw = inner.width.saturating_sub(4);
            if app.usage.is_empty() {
                let lines = [
                    ("No usage data yet.", th.text),
                    ("", th.faint),
                    ("Limits are reported with each reply from Claude,", th.muted),
                    ("so send a message and check back.", th.muted),
                    ("", th.faint),
                    ("Only available when signed in with a claude.ai plan;", th.faint),
                    ("API-key sessions are billed per token (see /cost).", th.faint),
                ];
                for (i, (t, c)) in lines.iter().enumerate() {
                    buf.set_string(x, inner.y + i as u16, truncate(t, iw as usize), Style::default().fg(*c));
                }
            } else {
                let grow = crate::util::ease_out_cubic(app.modal_anim);
                for (i, win) in app.usage.windows.iter().enumerate() {
                    let y = inner.y + 1 + i as u16 * 4;
                    let c = super::usage_color(th, win.used);
                    buf.set_string(x, y, win.title(), Style::default().fg(th.text).add_modifier(Modifier::BOLD));
                    let pct = format!("{:.0}% used · {:.0}% left", win.used * 100.0, win.left() * 100.0);
                    let px = inner.x + 2 + iw.saturating_sub(sw(&pct) as u16);
                    buf.set_string(px, y, &pct, Style::default().fg(if win.used >= 0.8 { c } else { th.muted }));
                    usage_bar(buf, Rect::new(x, y + 1, iw, 1), win.used.min(1.0) * grow, th, c);
                    let mut sub = win.reset_text().unwrap_or_default();
                    match win.status.as_str() {
                        "rejected" => sub = format!("limit reached · {sub}"),
                        "allowed_warning" => sub = format!("approaching limit · {sub}"),
                        _ => {}
                    }
                    let sc = if win.status == "allowed" { th.faint } else { c };
                    buf.set_string(x, y + 2, truncate(&sub, iw as usize), Style::default().fg(sc));
                }
                let mut foot = Vec::new();
                if app.usage.using_overage {
                    foot.push("using extra usage".to_string());
                }
                if let Some(t) = app.usage.updated {
                    foot.push(format!("updated {} ago", crate::usage::fmt_dur(now.duration_since(t).as_secs() as i64)));
                }
                foot.push("refreshes after each reply".into());
                buf.set_string(x, inner.bottom() - 1, truncate(&foot.join(" · "), iw as usize), Style::default().fg(th.faint));
            }
            r
        }
        Modal::Permission { tool, input, suggestions, sel, .. } => {
            let w = full.width.saturating_sub(4).min(84);
            let cw = w.saturating_sub(6) as usize;
            let detail = permission_detail(tool, input, cw, th, &app.cwd);
            let h = (detail.len() as u16 + 8).min(full.height.saturating_sub(2));
            let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height.saturating_sub(h) / 2, w, h).intersection(full);
            let wc = th.warning;
            let inner = panel(buf, r, th, wc, "Permission");
            let title = Line::from(vec![
                Span::styled("⚠ ", Style::default().fg(wc).add_modifier(Modifier::BOLD)),
                Span::styled("Claude wants to use ", Style::default().fg(th.text)),
                Span::styled(display_name(tool), Style::default().fg(th.accent2).add_modifier(Modifier::BOLD)),
            ]);
            buf.set_line(inner.x + 2, inner.y + 1, &title, inner.width - 4);
            let max_rows = inner.height.saturating_sub(5) as usize;
            for (i, l) in detail.iter().take(max_rows).enumerate() {
                buf.set_line(inner.x + 2, inner.y + 3 + i as u16, l, inner.width - 4);
            }
            let by = inner.bottom() - 1;
            let labels = [
                ("y", "Allow once".to_string()),
                ("a", format!("Always allow {}", truncate(&crate::app::always_label(tool, suggestions), 30))),
                ("n", "Deny".to_string()),
            ];
            let mut x = inner.x + 2;
            for (i, (k, label)) in labels.iter().enumerate() {
                let s = i == *sel;
                let (fg, bg) = if s {
                    (th.bg, if i == 2 { th.error } else { th.accent })
                } else {
                    (th.muted, th.surface2)
                };
                let text = format!(" {k} · {label} ");
                buf.set_string(x, by, &text, Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD));
                x += sw(&text) as u16 + 2;
            }
            r
        }
    };
    app.layout.modal = rect;
    app.layout.modal_items = items;
    app.layout.plan_max_scroll = plan_max;
}

#[allow(clippy::too_many_arguments)]
fn draw_plan(
    buf: &mut Buffer,
    full: Rect,
    th: &Theme,
    input: &Value,
    sel: usize,
    scroll: u16,
    feedback: &str,
    blink: bool,
    items: &mut Vec<(Rect, usize)>,
    plan_max: &mut u16,
) -> Rect {
    let w = full.width.saturating_sub(4).min(100);
    let cw = w.saturating_sub(6) as usize;
    let plan = input["plan"].as_str().unwrap_or("(Claude sent an empty plan)");
    let lines = markdown::render(plan, cw, th);
    // chrome: border 2 + heading 2 + gap 1 + options 3 + gap 1 + hint 1
    let chrome = 10u16;
    let h = (lines.len() as u16 + chrome).clamp(chrome + 3, full.height.saturating_sub(2).max(chrome + 3));
    let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height.saturating_sub(h) / 2, w, h).intersection(full);
    let accent = th.info;
    let inner = panel(buf, r, th, mix(th.border, accent, 0.8), "Plan");
    let x = inner.x + 2;
    let iw = inner.width.saturating_sub(4);

    let head = Line::from(vec![
        Span::styled("◆ ", Style::default().fg(accent).add_modifier(Modifier::BOLD)),
        Span::styled("Claude's plan is ready. ", Style::default().fg(th.text).add_modifier(Modifier::BOLD)),
        Span::styled("Start coding?", Style::default().fg(th.muted)),
    ]);
    buf.set_line(x, inner.y, &head, iw);

    // scrollable plan body
    let body_top = inner.y + 2;
    let body_h = inner.height.saturating_sub(chrome - 2);
    *plan_max = (lines.len() as u16).saturating_sub(body_h);
    let scroll = scroll.min(*plan_max);
    for (i, l) in lines.iter().skip(scroll as usize).take(body_h as usize).enumerate() {
        buf.set_line(x, body_top + i as u16, l, iw);
    }
    if *plan_max > 0 {
        let pct = (scroll as f32 / *plan_max as f32 * 100.0).round();
        let tag = format!(" {pct:.0}% · ↑↓ scroll ");
        let tx = inner.right().saturating_sub(sw(&tag) as u16 + 1);
        buf.set_string(tx, body_top + body_h.saturating_sub(1), &tag, Style::default().fg(th.faint).bg(th.surface2));
    }

    // choices
    let oy = body_top + body_h + 1;
    let opts = ["Yes, and auto-accept edits", "Yes, and ask before each edit", "No, keep planning"];
    for (i, label) in opts.iter().enumerate() {
        let y = oy + i as u16;
        if y >= inner.bottom().saturating_sub(1) {
            break;
        }
        let s = i == sel;
        let bg = row_bg(buf, inner, y, s, th);
        let fg = if s { th.text } else { th.muted };
        buf.set_string(x, y, format!("{}.", i + 1), Style::default().fg(th.faint).bg(bg));
        let st = Style::default().fg(fg).bg(bg).add_modifier(if s { Modifier::BOLD } else { Modifier::empty() });
        buf.set_string(x + 3, y, *label, st);
        if i == 2 && s {
            let fx = x + 3 + sw(label) as u16;
            let room = inner.right().saturating_sub(fx + 4) as usize;
            if feedback.is_empty() {
                buf.set_string(fx, y, "  · type what to change (optional)", Style::default().fg(th.faint).bg(bg));
            } else {
                let tail: String = {
                    let n = feedback.chars().count();
                    feedback.chars().skip(n.saturating_sub(room.saturating_sub(3))).collect()
                };
                buf.set_string(fx, y, format!(": {tail}"), Style::default().fg(th.text).bg(bg));
                if blink {
                    let cx = (fx + 2 + sw(&tail) as u16).min(inner.right().saturating_sub(2));
                    buf.set_string(cx, y, "▏", Style::default().fg(th.accent).bg(bg));
                }
            }
        }
        items.push((Rect::new(inner.x, y, inner.width, 1), i));
    }
    let hint = "tab choose · enter confirm · 1/2 quick approve · esc keep planning";
    buf.set_string(x, inner.bottom() - 1, truncate(hint, iw as usize), Style::default().fg(th.faint));
    r
}

fn draw_question(
    buf: &mut Buffer,
    full: Rect,
    th: &Theme,
    st: &crate::app::QuestionState,
    blink: bool,
    items: &mut Vec<(Rect, usize)>,
) -> Rect {
    let w = full.width.saturating_sub(4).min(84);
    let cw = w.saturating_sub(6) as usize;
    let q = &st.qs[st.cur];
    let accent = th.accent;

    // question text
    let qlines = markdown::wrap(
        &[(q.question.clone(), Style::default().fg(th.text).add_modifier(Modifier::BOLD))],
        cw,
        &[],
        &[],
    );
    // option rows: (row index, lines)
    let mut rows: Vec<(usize, Vec<Line<'static>>)> = Vec::new();
    for (i, (label, desc)) in q.options.iter().enumerate() {
        let mut l = vec![Line::from(label.clone())];
        if !desc.is_empty() {
            l.extend(markdown::wrap(&[(desc.clone(), Style::default().fg(th.faint))], cw.saturating_sub(7), &[], &[]));
        }
        rows.push((i, l));
    }
    rows.push((q.options.len(), vec![Line::from("Other")]));

    let tabs = st.qs.len() > 1;
    let body: usize = rows.iter().map(|(_, l)| l.len()).sum::<usize>() + rows.len() - 1;
    let h = (qlines.len() + body + 6 + usize::from(tabs) * 2) as u16;
    let h = h.min(full.height.saturating_sub(2));
    let r = Rect::new(full.x + (full.width - w) / 2, full.y + full.height.saturating_sub(h) / 2, w, h).intersection(full);
    let inner = panel(buf, r, th, mix(th.border, accent, 0.8), "Claude has a question");
    let x = inner.x + 2;
    let iw = inner.width.saturating_sub(4);
    let mut y = inner.y + 1;
    let bottom = inner.bottom().saturating_sub(2);

    if tabs {
        let mut tx = x;
        for (i, t) in st.qs.iter().enumerate() {
            let mark = if t.answer.is_some() { "✔" } else { "○" };
            let name = if t.header.is_empty() { format!("Q{}", i + 1) } else { truncate(&t.header, 16) };
            let text = format!(" {mark} {name} ");
            let style = if i == st.cur {
                Style::default().fg(th.bg).bg(accent).add_modifier(Modifier::BOLD)
            } else if t.answer.is_some() {
                Style::default().fg(th.success).bg(th.surface2)
            } else {
                Style::default().fg(th.muted).bg(th.surface2)
            };
            if tx + sw(&text) as u16 > inner.right() {
                break;
            }
            buf.set_string(tx, y, &text, style);
            tx += sw(&text) as u16 + 1;
        }
        y += 2;
    } else if !q.header.is_empty() {
        let chip = format!(" {} ", q.header);
        buf.set_string(inner.right().saturating_sub(sw(&chip) as u16 + 2), inner.y, &chip, Style::default().fg(th.bg).bg(accent));
    }

    for l in &qlines {
        if y >= bottom {
            break;
        }
        buf.set_line(x, y, l, iw);
        y += 1;
    }
    y += 1;

    for (i, lines) in &rows {
        if y >= bottom {
            break;
        }
        let i = *i;
        let s = i == st.sel;
        let other = i == q.options.len();
        let top = y;
        let bg = if s { th.surface2 } else { th.surface };
        for (li, l) in lines.iter().enumerate() {
            if y >= bottom {
                break;
            }
            fill(buf, Rect::new(inner.x, y, inner.width, 1), Style::default().bg(bg));
            if s {
                buf.set_string(inner.x, y, "▌", Style::default().fg(accent).bg(bg));
            }
            if li == 0 {
                let picked = q.picked.get(i).copied().unwrap_or(false);
                let num = format!("{}.", i + 1);
                buf.set_string(x, y, &num, Style::default().fg(th.faint).bg(bg));
                let mut lx = x + 3;
                if q.multi && !other {
                    let (b, c) = if picked { ("◉", accent) } else { ("○", th.faint) };
                    buf.set_string(lx, y, b, Style::default().fg(c).bg(bg));
                    lx += 2;
                }
                let fg = if s { th.text } else { th.muted };
                if other {
                    buf.set_string(lx, y, "Other:", Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD));
                    let tx = lx + 7;
                    let room = inner.right().saturating_sub(tx + 2) as usize;
                    if q.other.is_empty() {
                        let hint = if s { "type your answer…" } else { "something else" };
                        buf.set_string(tx, y, hint, Style::default().fg(th.faint).bg(bg));
                    } else {
                        // show the tail when the answer outgrows the row
                        let w = sw(&q.other);
                        let shown: String = if w > room {
                            let mut acc = 0;
                            let mut v: Vec<char> = q.other.chars().rev().take_while(|c| { acc += crate::util::cw(*c); acc < room }).collect();
                            v.reverse();
                            format!("…{}", v.into_iter().collect::<String>())
                        } else {
                            q.other.clone()
                        };
                        buf.set_string(tx, y, &shown, Style::default().fg(th.text).bg(bg));
                    }
                    if s && blink {
                        let cx = tx + if q.other.is_empty() { 0 } else { sw(&q.other).min(room) as u16 + 1 };
                        buf.set_string(cx.min(inner.right() - 1), y, "▏", Style::default().fg(accent).bg(bg));
                    }
                } else {
                    let st_ = Style::default().fg(fg).bg(bg).add_modifier(if s { Modifier::BOLD } else { Modifier::empty() });
                    buf.set_line(lx, y, &Line::from(Span::styled(l.to_string(), st_)), inner.right().saturating_sub(lx + 1));
                }
            } else {
                let lx = x + if q.multi { 5 } else { 3 };
                let l = Line::from(l.spans.iter().map(|sp| Span::styled(sp.content.clone(), sp.style.bg(bg))).collect::<Vec<_>>());
                buf.set_line(lx, y, &l, inner.right().saturating_sub(lx + 1));
            }
            y += 1;
        }
        items.push((Rect::new(inner.x, top, inner.width, y - top), i));
        y += 1;
    }

    let hint = if q.multi {
        "↑↓ move · space toggle · enter confirm · tab next · esc dismiss"
    } else if tabs {
        "↑↓ move · enter choose · 1-9 quick pick · tab next · esc dismiss"
    } else {
        "↑↓ move · enter choose · 1-9 quick pick · esc dismiss"
    };
    buf.set_string(x, inner.bottom() - 1, truncate(hint, iw as usize), Style::default().fg(th.faint));
    r
}

fn permission_detail(tool: &str, input: &Value, w: usize, th: &Theme, cwd: &std::path::Path) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let code_bg = th.code_bg;
    let code = |s: &str, color: Color| -> Vec<Line<'static>> {
        s.lines()
            .take(14)
            .map(|l| {
                fill_line(
                    Line::from(vec![
                        Span::styled("  ", Style::default().bg(code_bg)),
                        Span::styled(l.replace('\t', "    "), Style::default().fg(color).bg(code_bg)),
                    ]),
                    w,
                    Style::default().bg(code_bg),
                )
            })
            .collect()
    };
    match tool {
        "Bash" => {
            out.extend(code(input["command"].as_str().unwrap_or(""), th.accent2));
            if let Some(d) = input["description"].as_str() {
                out.push(Line::default());
                out.push(Line::from(Span::styled(truncate(d, w), Style::default().fg(th.muted).add_modifier(Modifier::ITALIC))));
            }
        }
        "Edit" | "MultiEdit" | "Write" => {
            out.push(Line::from(Span::styled(
                tool_arg(tool, input, cwd),
                Style::default().fg(th.info).add_modifier(Modifier::UNDERLINED),
            )));
            out.push(Line::default());
            let del_bg = mix(th.bg, th.error, 0.16);
            let add_bg = mix(th.bg, th.success, 0.16);
            let mut pairs: Vec<(String, String)> = Vec::new();
            if tool == "Write" {
                pairs.push((String::new(), input["content"].as_str().unwrap_or("").to_string()));
            } else if tool == "Edit" {
                pairs.push((
                    input["old_string"].as_str().unwrap_or("").to_string(),
                    input["new_string"].as_str().unwrap_or("").to_string(),
                ));
            } else if let Some(edits) = input["edits"].as_array() {
                for e in edits {
                    pairs.push((
                        e["old_string"].as_str().unwrap_or("").to_string(),
                        e["new_string"].as_str().unwrap_or("").to_string(),
                    ));
                }
            }
            let mut n = 0;
            for (old, new) in pairs {
                for l in old.lines() {
                    out.push(fill_line(
                        Line::from(Span::styled(format!("- {l}"), Style::default().fg(th.error).bg(del_bg))),
                        w,
                        Style::default().bg(del_bg),
                    ));
                    n += 1;
                }
                for l in new.lines() {
                    out.push(fill_line(
                        Line::from(Span::styled(format!("+ {l}"), Style::default().fg(th.success).bg(add_bg))),
                        w,
                        Style::default().bg(add_bg),
                    ));
                    n += 1;
                }
                if n > 16 {
                    break;
                }
            }
            out.truncate(18);
        }
        _ => {
            let arg = tool_arg(tool, input, cwd);
            if !arg.is_empty() && !arg.starts_with('{') {
                out.extend(markdown::wrap(&[(arg, Style::default().fg(th.accent2))], w, &[], &[]));
            } else {
                let pretty = serde_json::to_string_pretty(input).unwrap_or_default();
                out.extend(code(&pretty, th.muted));
            }
        }
    }
    out.into_iter().map(|l| truncate_line(l, w)).collect()
}

/// Smooth horizontal meter with eighth-block precision and a gradient fill.
fn usage_bar(buf: &mut Buffer, r: Rect, frac: f32, th: &Theme, color: Color) {
    const EIGHTHS: [&str; 8] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let track = mix(th.surface, th.border, 0.6);
    let w = r.width as usize;
    let units = (frac.clamp(0.0, 1.0) * w as f32 * 8.0).round() as usize;
    for i in 0..w {
        let k = i as f32 / w.max(1) as f32;
        let fg = mix(mix(color, th.accent, 0.35), color, k);
        let (sym, fg) = match units.saturating_sub(i * 8) {
            0 => ("█", track),
            n if n >= 8 => ("█", fg),
            n => (EIGHTHS[n], fg),
        };
        if let Some(cell) = buf.cell_mut((r.x + i as u16, r.y)) {
            cell.set_symbol(sym).set_fg(fg).set_bg(track);
        }
    }
}
