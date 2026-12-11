use ratatui::{style::Color, widgets::BorderType};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    pub bg: Color,
    pub surface: Color,
    pub surface2: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub accent2: Color,
    pub user_bg: Color,
    pub success: Color,
    pub error: Color,
    pub warning: Color,
    pub info: Color,
    pub code_bg: Color,
    pub grad: [Color; 3],
    /// Hard-edged "graphic" chrome with glitch/decode animations instead of soft fades.
    pub graphic: bool,
}

pub const fn hex(v: u32) -> Color {
    Color::Rgb(((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "Ember",
        dark: true,
        bg: hex(0x1a1918),
        surface: hex(0x22211f),
        surface2: hex(0x2d2b28),
        border: hex(0x3d3a36),
        text: hex(0xece9e4),
        muted: hex(0x9b958c),
        faint: hex(0x5f5a54),
        accent: hex(0xd97757),
        accent2: hex(0xf0b27a),
        user_bg: hex(0x34302c),
        success: hex(0x9cc98a),
        error: hex(0xe8737b),
        warning: hex(0xe5c07b),
        info: hex(0x8ab4f8),
        code_bg: hex(0x131211),
        grad: [hex(0xff8a5c), hex(0xf5c26b), hex(0xd4577b)],
        graphic: false,
    },
    Theme {
        name: "Midnight",
        dark: true,
        bg: hex(0x0f1117),
        surface: hex(0x151924),
        surface2: hex(0x1d2230),
        border: hex(0x2a3142),
        text: hex(0xe3e8f2),
        muted: hex(0x8a93a8),
        faint: hex(0x4a5266),
        accent: hex(0x7aa2f7),
        accent2: hex(0xbb9af7),
        user_bg: hex(0x1f2638),
        success: hex(0x9ece6a),
        error: hex(0xf7768e),
        warning: hex(0xe0af68),
        info: hex(0x7dcfff),
        code_bg: hex(0x0a0c11),
        grad: [hex(0x7aa2f7), hex(0xbb9af7), hex(0x7dcfff)],
        graphic: false,
    },
    Theme {
        name: "Synthwave",
        dark: true,
        bg: hex(0x150e22),
        surface: hex(0x1d1430),
        surface2: hex(0x281a3d),
        border: hex(0x3b2757),
        text: hex(0xf5e9ff),
        muted: hex(0xa58fc2),
        faint: hex(0x5d4a7a),
        accent: hex(0xff4fa3),
        accent2: hex(0x36f9f6),
        user_bg: hex(0x2e1d47),
        success: hex(0x72f1b8),
        error: hex(0xfe4450),
        warning: hex(0xfede5d),
        info: hex(0x36f9f6),
        code_bg: hex(0x100a1b),
        grad: [hex(0xff4fa3), hex(0xfede5d), hex(0x36f9f6)],
        graphic: false,
    },
    Theme {
        name: "Forest",
        dark: true,
        bg: hex(0x111814),
        surface: hex(0x17201b),
        surface2: hex(0x1f2b24),
        border: hex(0x2c3b32),
        text: hex(0xe2ece5),
        muted: hex(0x8fa597),
        faint: hex(0x4d6155),
        accent: hex(0x7fd1a0),
        accent2: hex(0xd8c47a),
        user_bg: hex(0x23322a),
        success: hex(0x9ad97f),
        error: hex(0xe57b6f),
        warning: hex(0xe0c36b),
        info: hex(0x7cc4d8),
        code_bg: hex(0x0c120e),
        grad: [hex(0x7fd1a0), hex(0xd8c47a), hex(0x5bb5c9)],
        graphic: false,
    },
    Theme {
        name: "Paper",
        dark: false,
        bg: hex(0xfaf9f5),
        surface: hex(0xf1efe7),
        surface2: hex(0xe8e5db),
        border: hex(0xd6d2c4),
        text: hex(0x2b2926),
        muted: hex(0x77736a),
        faint: hex(0xb3aea0),
        accent: hex(0xc15f3c),
        accent2: hex(0x8a5cf6),
        user_bg: hex(0xebe5d8),
        success: hex(0x3f8f4f),
        error: hex(0xc0392b),
        warning: hex(0xb7791f),
        info: hex(0x2f6fd0),
        code_bg: hex(0xf2efe6),
        grad: [hex(0xc15f3c), hex(0xd99a3e), hex(0x8a5cf6)],
        graphic: false,
    },
    Theme {
        name: "Daylight",
        dark: false,
        bg: hex(0xf6f7fb),
        surface: hex(0xeceef5),
        surface2: hex(0xe1e5ef),
        border: hex(0xcdd3e1),
        text: hex(0x1f2430),
        muted: hex(0x636b80),
        faint: hex(0xa6adbf),
        accent: hex(0x4f6bed),
        accent2: hex(0xb0499a),
        user_bg: hex(0xe3e8f6),
        success: hex(0x2e8b57),
        error: hex(0xd0394b),
        warning: hex(0xb8860b),
        info: hex(0x1f7ab8),
        code_bg: hex(0xeef0f6),
        grad: [hex(0x4f6bed), hex(0xb0499a), hex(0xe0803a)],
        graphic: false,
    },
    Theme {
        name: "Signal",
        dark: true,
        bg: hex(0x0a0a0b),
        surface: hex(0x121214),
        surface2: hex(0x1d1e20),
        border: hex(0x34363a),
        text: hex(0xf1f1ec),
        muted: hex(0x9c9d96),
        faint: hex(0x55565a),
        accent: hex(0xc6ff1a),
        accent2: hex(0xff2d6f),
        user_bg: hex(0x181c0e),
        success: hex(0x7dffa0),
        error: hex(0xff3b3b),
        warning: hex(0xffd000),
        info: hex(0x34e7ff),
        code_bg: hex(0x060607),
        grad: [hex(0xc6ff1a), hex(0x34e7ff), hex(0xff2d6f)],
        graphic: true,
    },
];

impl Theme {
    pub fn border_type(&self) -> BorderType {
        if self.graphic { BorderType::Plain } else { BorderType::Rounded }
    }

    /// top-left, top-right, bottom-left, bottom-right
    pub fn corners(&self) -> [&'static str; 4] {
        if self.graphic { ["┌", "┐", "└", "┘"] } else { ["╭", "╮", "╰", "╯"] }
    }
}

pub fn rgb(c: Color) -> (f32, f32, f32) {
    match c {
        Color::Rgb(r, g, b) => (r as f32, g as f32, b as f32),
        Color::White => (255.0, 255.0, 255.0),
        Color::Black | Color::Reset => (0.0, 0.0, 0.0),
        Color::Gray => (192.0, 192.0, 192.0),
        Color::DarkGray => (110.0, 110.0, 110.0),
        _ => (160.0, 160.0, 160.0),
    }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = rgb(a);
    let (br, bg, bb) = rgb(b);
    Color::Rgb(
        (ar + (br - ar) * t).round() as u8,
        (ag + (bg - ag) * t).round() as u8,
        (ab + (bb - ab) * t).round() as u8,
    )
}

/// Cyclic smooth gradient through the stops; `t` wraps around.
pub fn gradient(stops: &[Color], t: f32) -> Color {
    let n = stops.len();
    let t = t.rem_euclid(1.0) * n as f32;
    let i = (t.floor() as usize) % n;
    let f = t.fract();
    let f = f * f * (3.0 - 2.0 * f);
    mix(stops[i], stops[(i + 1) % n], f)
}

pub fn find(name: &str) -> Option<usize> {
    THEMES.iter().position(|t| t.name.eq_ignore_ascii_case(name))
}

pub fn index_of(name: &str) -> usize {
    THEMES
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(name))
        .unwrap_or(0)
}
