use std::sync::OnceLock;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    easy::HighlightLines,
    highlighting::ThemeSet,
    parsing::SyntaxSet,
    util::LinesWithEndings,
};

use crate::theme::{mix, Theme};
use crate::util::{cw, pad_to, sw, truncate};

static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
static THEMESET: OnceLock<ThemeSet> = OnceLock::new();

pub fn prewarm() {
    std::thread::spawn(|| {
        SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
        THEMESET.get_or_init(ThemeSet::load_defaults);
    });
}

pub type Piece = (String, Style);

enum Tok<'a> {
    Word(&'a str),
    Space(&'a str),
    Newline,
}

fn tokenize(s: &str) -> Vec<Tok<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut kind: Option<bool> = None; // Some(true) = space run
    for (i, c) in s.char_indices() {
        if c == '\n' {
            if let Some(k) = kind {
                out.push(if k { Tok::Space(&s[start..i]) } else { Tok::Word(&s[start..i]) });
            }
            out.push(Tok::Newline);
            kind = None;
            start = i + 1;
            continue;
        }
        let is_space = c == ' ';
        match kind {
            Some(k) if k == is_space => {}
            Some(k) => {
                out.push(if k { Tok::Space(&s[start..i]) } else { Tok::Word(&s[start..i]) });
                start = i;
                kind = Some(is_space);
            }
            None => {
                start = i;
                kind = Some(is_space);
            }
        }
    }
    if let Some(k) = kind {
        out.push(if k { Tok::Space(&s[start..]) } else { Tok::Word(&s[start..]) });
    }
    out
}

fn push_piece(line: &mut Vec<Piece>, s: &str, style: Style) {
    if let Some(last) = line.last_mut()
        && last.1 == style {
            last.0.push_str(s);
            return;
        }
    line.push((s.to_string(), style));
}

pub fn to_line(pieces: Vec<Piece>) -> Line<'static> {
    Line::from(
        pieces
            .into_iter()
            .map(|(s, st)| Span::styled(s, st))
            .collect::<Vec<_>>(),
    )
}

fn pw(p: &[Piece]) -> usize {
    p.iter().map(|(s, _)| sw(s)).sum()
}

/// Word-wrap styled pieces to `width`, with prefixes for the first and following lines.
pub fn wrap(pieces: &[Piece], width: usize, first: &[Piece], rest: &[Piece]) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut cur: Vec<Piece> = first.to_vec();
    let mut cur_w = 0usize;
    let mut avail = width.saturating_sub(pw(first)).max(1);
    let rest_avail = width.saturating_sub(pw(rest)).max(1);

    macro_rules! newline {
        () => {{
            out.push(to_line(std::mem::replace(&mut cur, rest.to_vec())));
            cur_w = 0;
            avail = rest_avail;
        }};
    }

    for (text, style) in pieces {
        for tok in tokenize(text) {
            match tok {
                Tok::Newline => newline!(),
                Tok::Space(s) => {
                    if cur_w == 0 {
                        continue;
                    }
                    let w = sw(s);
                    if cur_w + w > avail {
                        newline!();
                    } else {
                        push_piece(&mut cur, s, *style);
                        cur_w += w;
                    }
                }
                Tok::Word(s) => {
                    let w = sw(s);
                    if cur_w > 0 && cur_w + w > avail {
                        newline!();
                    }
                    if w > avail {
                        let mut buf = String::new();
                        for ch in s.chars() {
                            let x = cw(ch);
                            if cur_w + x > avail && cur_w > 0 {
                                push_piece(&mut cur, &buf, *style);
                                buf.clear();
                                newline!();
                            }
                            buf.push(ch);
                            cur_w += x;
                        }
                        push_piece(&mut cur, &buf, *style);
                    } else {
                        push_piece(&mut cur, s, *style);
                        cur_w += w;
                    }
                }
            }
        }
    }
    out.push(to_line(cur));
    out
}

pub fn highlight(code: &str, lang: &str, dark: bool, fallback: Color) -> Vec<Vec<(String, Color)>> {
    let ss = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    let ts = THEMESET.get_or_init(ThemeSet::load_defaults);
    let token = match lang {
        "ts" | "typescript" | "tsx" | "jsx" => "js",
        "sh" | "shell" | "zsh" | "bash" | "console" => "bash",
        "toml" => "ini",
        "yml" => "yaml",
        l => l,
    };
    let syn = ss
        .find_syntax_by_token(token)
        .unwrap_or_else(|| ss.find_syntax_plain_text());
    let theme_name = if dark { "base16-ocean.dark" } else { "InspiredGitHub" };
    let Some(theme) = ts.themes.get(theme_name) else {
        return code.lines().map(|l| vec![(l.to_string(), fallback)]).collect();
    };
    let mut h = HighlightLines::new(syn, theme);
    let mut out = Vec::new();
    for line in LinesWithEndings::from(code) {
        let ranges = match h.highlight_line(line, ss) {
            Ok(r) => r
                .into_iter()
                .map(|(st, s)| {
                    (
                        s.trim_end_matches(['\n', '\r']).replace('\t', "    "),
                        Color::Rgb(st.foreground.r, st.foreground.g, st.foreground.b),
                    )
                })
                .filter(|(s, _)| !s.is_empty())
                .collect(),
            Err(_) => vec![(line.trim_end().to_string(), fallback)],
        };
        out.push(ranges);
    }
    out
}

struct TableState {
    rows: Vec<Vec<String>>,
    cell: String,
    in_head: bool,
}

struct Ctx<'a> {
    th: &'a Theme,
    width: usize,
    out: Vec<Line<'static>>,
    inline: Vec<Piece>,
    styles: Vec<Style>,
    lists: Vec<Option<u64>>,
    bullet: Option<String>,
    quote: usize,
    code: Option<(String, String)>,
    heading: Option<HeadingLevel>,
    links: Vec<String>,
    table: Option<TableState>,
}

impl<'a> Ctx<'a> {
    fn style(&self) -> Style {
        *self.styles.last().unwrap_or(&Style::default().fg(self.th.text))
    }

    fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        let s = f(self.style());
        self.styles.push(s);
    }

    fn blank(&mut self) {
        let has_content = |l: &Line| l.spans.iter().any(|s| s.content.chars().any(|c| !c.is_whitespace() && c != '▎'));
        if self.out.last().is_some_and(has_content) {
            self.out.push(Line::from(self.quote_prefix()));
        }
    }

    fn quote_prefix(&self) -> Vec<Span<'static>> {
        (0..self.quote)
            .map(|_| Span::styled("▎ ", Style::default().fg(self.th.accent2)))
            .collect()
    }

    fn prefixes(&mut self) -> (Vec<Piece>, Vec<Piece>) {
        let mut base: Vec<Piece> = Vec::new();
        for _ in 0..self.quote {
            base.push(("▎ ".into(), Style::default().fg(self.th.accent2)));
        }
        let depth = self.lists.len();
        if depth == 0 {
            return (base.clone(), base);
        }
        let indent = "  ".repeat(depth - 1);
        let mut first = base.clone();
        let mut rest = base;
        first.push((indent.clone(), Style::default()));
        rest.push((indent, Style::default()));
        if let Some(b) = self.bullet.take() {
            let w = sw(&b);
            let color = if b.contains('☑') { self.th.success } else { self.th.accent };
            first.push((b, Style::default().fg(color)));
            rest.push((" ".repeat(w), Style::default()));
        } else {
            first.push(("  ".into(), Style::default()));
            rest.push(("  ".into(), Style::default()));
        }
        (first, rest)
    }

    fn flush(&mut self) {
        if self.inline.is_empty() {
            if self.bullet.is_some() {
                // empty list item
                let (f, _) = self.prefixes();
                self.out.push(to_line(f));
            }
            return;
        }
        let pieces = std::mem::take(&mut self.inline);
        let (first, rest) = self.prefixes();
        let lines = wrap(&pieces, self.width, &first, &rest);
        self.out.extend(lines);
    }

    fn text(&mut self, t: &str) {
        if let Some(tbl) = &mut self.table {
            tbl.cell.push_str(t);
            return;
        }
        if let Some((_, buf)) = &mut self.code {
            buf.push_str(t);
            return;
        }
        let st = self.style();
        self.inline.push((t.to_string(), st));
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        let th = self.th;
        let (mut first, _) = self.prefixes();
        // prefix for code lines is the continuation indent
        let indent_w = pw(&first);
        first.iter_mut().for_each(|p| {
            if p.0.trim().chars().any(|c| c != '▎') {
                p.0 = " ".repeat(sw(&p.0));
            }
        });
        let prefix = first;
        let w = self.width.saturating_sub(indent_w).max(12);
        let bg = th.code_bg;
        let base = Style::default().bg(bg);
        let label = if lang.is_empty() { "code".to_string() } else { lang.to_string() };

        // header bar
        let mut header = prefix.clone();
        header.push((" ".into(), base));
        header.push(("● ● ●".into(), base.fg(mix(bg, th.muted, 0.45))));
        let right = format!("{label} ");
        let used = 1 + 5 + sw(&right);
        header.push((" ".repeat(w.saturating_sub(used)), base));
        header.push((right, base.fg(th.muted).add_modifier(Modifier::ITALIC)));
        self.out.push(to_line(header));

        let code = code.strip_suffix('\n').unwrap_or(code);
        let hl = highlight(code, lang, th.dark, th.text);
        let inner = w.saturating_sub(4).max(4);
        for ranges in hl {
            // hard-wrap highlighted ranges at `inner`
            let mut rows: Vec<Vec<Piece>> = vec![vec![]];
            let mut cur = 0usize;
            for (s, color) in ranges {
                let st = base.fg(color);
                let mut buf = String::new();
                for ch in s.chars() {
                    let x = cw(ch);
                    if cur + x > inner {
                        push_piece(rows.last_mut().unwrap(), &buf, st);
                        buf.clear();
                        rows.push(vec![]);
                        cur = 0;
                    }
                    buf.push(ch);
                    cur += x;
                }
                push_piece(rows.last_mut().unwrap(), &buf, st);
            }
            for row in rows {
                let mut l = prefix.clone();
                l.push(("  ".into(), base));
                let rw = pw(&row);
                l.extend(row);
                l.push((" ".repeat(w.saturating_sub(2 + rw)), base));
                self.out.push(to_line(l));
            }
        }
        let mut bottom = prefix.clone();
        bottom.push((" ".repeat(w), base));
        self.out.push(to_line(bottom));
    }

    fn render_table(&mut self, tbl: TableState) {
        let th = self.th;
        let rows = tbl.rows;
        if rows.is_empty() {
            return;
        }
        let ncols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
        if ncols == 0 {
            return;
        }
        let mut widths = vec![1usize; ncols];
        for r in &rows {
            for (i, c) in r.iter().enumerate() {
                widths[i] = widths[i].max(sw(c.trim()));
            }
        }
        let avail = self.width.saturating_sub(ncols * 3 + 1).max(ncols * 3);
        let mut total: usize = widths.iter().sum();
        while total > avail {
            let (imax, _) = widths.iter().enumerate().max_by_key(|(_, w)| **w).unwrap();
            if widths[imax] <= 3 {
                break;
            }
            widths[imax] -= 1;
            total -= 1;
        }
        let bs = Style::default().fg(th.border);
        let mk = |l: &str, m: &str, r: &str| -> Line<'static> {
            let mut s = String::from(l);
            for (i, w) in widths.iter().enumerate() {
                s.push_str(&"─".repeat(w + 2));
                s.push_str(if i + 1 == ncols { r } else { m });
            }
            Line::from(Span::styled(s, bs))
        };
        let [tl, tr, bl, br] = th.corners();
        self.out.push(mk(tl, "┬", tr));
        for (ri, r) in rows.iter().enumerate() {
            let mut spans = vec![Span::styled("│", bs)];
            for (i, w) in widths.iter().enumerate() {
                let cell = r.get(i).map(|s| s.trim()).unwrap_or("");
                let st = if ri == 0 {
                    Style::default().fg(th.accent2).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(th.text)
                };
                spans.push(Span::styled(format!(" {} ", pad_to(&truncate(cell, *w), *w)), st));
                spans.push(Span::styled("│", bs));
            }
            self.out.push(Line::from(spans));
            if ri == 0 && rows.len() > 1 {
                self.out.push(mk("├", "┼", "┤"));
            }
        }
        self.out.push(mk(bl, "┴", br));
    }
}

pub fn render(md: &str, width: usize, th: &Theme) -> Vec<Line<'static>> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let parser = Parser::new_ext(md, opts);
    let mut c = Ctx {
        th,
        width: width.max(10),
        out: Vec::new(),
        inline: Vec::new(),
        styles: vec![Style::default().fg(th.text)],
        lists: Vec::new(),
        bullet: None,
        quote: 0,
        code: None,
        heading: None,
        links: Vec::new(),
        table: None,
    };

    for ev in parser {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    if c.lists.is_empty() {
                        c.blank();
                    }
                }
                Tag::Heading { level, .. } => {
                    c.flush();
                    c.blank();
                    c.heading = Some(level);
                    let th = c.th;
                    c.push_style(|_| match level {
                        HeadingLevel::H1 => Style::default().fg(th.accent).add_modifier(Modifier::BOLD),
                        HeadingLevel::H2 => Style::default().fg(th.accent2).add_modifier(Modifier::BOLD),
                        _ => Style::default().fg(th.text).add_modifier(Modifier::BOLD),
                    });
                    if level == HeadingLevel::H3 || level == HeadingLevel::H4 {
                        let st = Style::default().fg(th.accent);
                        c.inline.push(("› ".into(), st));
                    }
                }
                Tag::BlockQuote(_) => {
                    c.flush();
                    c.blank();
                    c.quote += 1;
                    let muted = c.th.muted;
                    c.push_style(|s| s.fg(muted).add_modifier(Modifier::ITALIC));
                }
                Tag::CodeBlock(kind) => {
                    c.flush();
                    if c.lists.is_empty() {
                        c.blank();
                    }
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    c.code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    c.flush();
                    if c.lists.is_empty() {
                        c.blank();
                    }
                    c.lists.push(start);
                }
                Tag::Item => {
                    c.flush();
                    let depth = c.lists.len();
                    let b = match c.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{n}. ");
                            *n += 1;
                            s
                        }
                        _ => match depth {
                            1 => "• ".to_string(),
                            2 => "◦ ".to_string(),
                            _ => "▪ ".to_string(),
                        },
                    };
                    c.bullet = Some(b);
                }
                Tag::Emphasis => c.push_style(|s| s.add_modifier(Modifier::ITALIC)),
                Tag::Strong => c.push_style(|s| s.add_modifier(Modifier::BOLD)),
                Tag::Strikethrough => {
                    let f = c.th.faint;
                    c.push_style(|s| s.add_modifier(Modifier::CROSSED_OUT).fg(f))
                }
                Tag::Link { dest_url, .. } => {
                    let info = c.th.info;
                    c.links.push(dest_url.to_string());
                    c.push_style(|s| s.fg(info).add_modifier(Modifier::UNDERLINED));
                }
                Tag::Table(_) => {
                    c.flush();
                    c.blank();
                    c.table = Some(TableState { rows: vec![], cell: String::new(), in_head: false });
                }
                Tag::TableHead => {
                    if let Some(t) = &mut c.table {
                        t.in_head = true;
                        t.rows.push(vec![]);
                    }
                }
                Tag::TableRow => {
                    if let Some(t) = &mut c.table {
                        t.rows.push(vec![]);
                    }
                }
                Tag::TableCell => {
                    if let Some(t) = &mut c.table {
                        t.cell.clear();
                    }
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => c.flush(),
                TagEnd::Heading(level) => {
                    c.flush();
                    c.styles.pop();
                    c.heading = None;
                    if level == HeadingLevel::H1 {
                        let w = c.out.last().map(crate::util::line_width).unwrap_or(10).min(c.width);
                        let st = Style::default().fg(mix(c.th.accent, c.th.bg, 0.5));
                        c.out.push(Line::from(Span::styled("━".repeat(w), st)));
                    }
                }
                TagEnd::BlockQuote(_) => {
                    c.flush();
                    c.quote = c.quote.saturating_sub(1);
                    c.styles.pop();
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, code)) = c.code.take() {
                        c.code_block(&lang, &code);
                    }
                }
                TagEnd::List(_) => {
                    c.flush();
                    c.lists.pop();
                }
                TagEnd::Item => c.flush(),
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    c.styles.pop();
                }
                TagEnd::Link => {
                    c.styles.pop();
                    if let Some(url) = c.links.pop() {
                        let shown: String = c.inline.iter().rev().take(1).map(|p| p.0.clone()).collect();
                        if !url.is_empty() && shown.trim() != url && !url.starts_with('#') {
                            let f = c.th.faint;
                            c.inline.push((format!(" ↗ {}", truncate(&url, 48)), Style::default().fg(f)));
                        }
                    }
                }
                TagEnd::TableCell => {
                    if let Some(t) = &mut c.table {
                        let cell = std::mem::take(&mut t.cell);
                        if let Some(r) = t.rows.last_mut() {
                            r.push(cell);
                        }
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = &mut c.table {
                        t.in_head = false;
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = c.table.take() {
                        c.render_table(t);
                    }
                }
                _ => {}
            },
            Event::Text(t) => c.text(&t),
            Event::Code(t) => {
                if let Some(tbl) = &mut c.table {
                    tbl.cell.push_str(&t);
                } else {
                    let st = Style::default().fg(c.th.accent2).bg(c.th.surface2);
                    c.inline.push((format!("{t}"), st));
                }
            }
            Event::SoftBreak => c.text(" "),
            Event::HardBreak => c.text("\n"),
            Event::Rule => {
                c.flush();
                c.blank();
                let st = Style::default().fg(c.th.border);
                let w = c.width;
                c.out.push(Line::from(Span::styled("─".repeat(w), st)));
            }
            Event::TaskListMarker(done) => {
                c.bullet = Some(if done { "☑ ".into() } else { "☐ ".into() });
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                let st = Style::default().fg(c.th.muted);
                c.inline.push((h.to_string(), st));
            }
            Event::FootnoteReference(f) => c.text(&format!("[{f}]")),
            _ => {}
        }
    }
    c.flush();
    if let Some((lang, code)) = c.code.take() {
        c.code_block(&lang, &code);
    }
    // trim leading blank lines
    while c.out.first().is_some_and(|l| l.spans.iter().all(|s| s.content.trim().is_empty())) {
        c.out.remove(0);
    }
    c.out
}
