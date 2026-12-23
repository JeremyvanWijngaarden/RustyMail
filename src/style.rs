//! The look from the RustyMail design: colors (light and dark), fonts, and shared elements.

use gpui::{Div, Rgba, Svg, div, prelude::*, px, svg};

pub type Color = Rgba;

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    /// Behind panels, such as the settings page's content.
    pub bg: Color,
    pub panel: Color,
    pub panel2: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub sel: Color,
    /// (background, text) per calendar, in the design's order: rust, blue, green, purple.
    pub events: [(Color, Color); 4],
}

/// The calendar checkboxes in the sidebar, in the same order as `Colors::events`.
pub const SWATCHES: [Color; 4] = [hex(0xC2541F), hex(0x2F6BC4), hex(0x2E8B57), hex(0x7A4FC9)];

pub const fn hex(rgb: u32) -> Color {
    Rgba {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

pub const LIGHT: Colors = Colors {
    bg: hex(0xF4F4F2),
    panel: hex(0xFFFFFF),
    panel2: hex(0xF0F0EE),
    line: hex(0xE2E2DF),
    text: hex(0x1B1C1F),
    muted: hex(0x5E6168),
    accent: hex(0xC2541F),
    accent_soft: hex(0xF8E6DC),
    on_accent: hex(0xFFFFFF),
    sel: hex(0xECE8E4),
    events: [
        (hex(0xF8E6DC), hex(0x8A3712)),
        (hex(0xE2ECFA), hex(0x1F4A8A)),
        (hex(0xE0F1E7), hex(0x1D5E3B)),
        (hex(0xEDE5FA), hex(0x53308F)),
    ],
};

pub const DARK: Colors = Colors {
    bg: hex(0x0E0F11),
    panel: hex(0x121316),
    panel2: hex(0x18191D),
    line: hex(0x26282E),
    text: hex(0xE8E8EA),
    muted: hex(0x9A9DA5),
    accent: hex(0xE8804A),
    accent_soft: hex(0x3A2418),
    on_accent: hex(0x121316),
    sel: hex(0x22242A),
    events: [
        (hex(0x3A2418), hex(0xF3B48F)),
        (hex(0x1C2A3F), hex(0xA9C6F2)),
        (hex(0x1D3027), hex(0xA8DDBF)),
        (hex(0x2C2240), hex(0xCDB8F2)),
    ],
};

/// Inter and JetBrains Mono when installed; the system's sans and mono otherwise.
pub const SANS: &str = "Inter";
pub const MONO: &str = "JetBrains Mono";

/// An icon from `icons`, drawn in `color`. `Icons` in main.rs turns the paths into an SVG.
pub fn icon(paths: &'static str, size: f32, color: Color) -> Svg {
    svg()
        .path(paths)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

const AVATARS: [u32; 7] = [
    0xF2C6A8, 0xF0DFA6, 0xC9D3EE, 0xD5D9DE, 0xE6CFE8, 0xC7E3E8, 0xBFD8C9,
];

/// "Sanne de Vries" → "SV": first letters of the first and last word.
/// "Sanne de Vries" → "SV": first letters of the first and last word.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|word| word.chars().next().is_some_and(char::is_alphanumeric))
        .collect();
    let first = |word: &&str| word.chars().next().map(|c| c.to_uppercase().to_string());
    match words.as_slice() {
        [] => "?".into(),
        [only] => first(only).unwrap_or_default(),
        [one, .., last] => first(one).unwrap_or_default() + &first(last).unwrap_or_default(),
    }
}

/// A round badge with the name's initials, tinted by the name.
pub fn avatar(name: &str, size: f32) -> Div {
    let tint = hex(AVATARS[name.bytes().map(usize::from).sum::<usize>() % AVATARS.len()]);
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(tint)
        .text_size(px(size * 0.375))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(hex(0x1B1C1F))
        .child(initials(name))
}

/// Cuts `text` to `max` characters with an ellipsis; iced has no text overflow of its own.
/// Line breaks and runs of spaces become one space, so a preview stays on one line.
pub fn clip(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text,
    }
}

pub mod icons {
    pub const MAIL: &str =
        r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3 7 9 6 9-6"/>"#;
    pub const INBOX: &str = r#"<path d="M3 13h5l1.5 3h5L16 13h5"/><path d="M5 5h14l2 8v6H3v-6z"/>"#;
    pub const SENT: &str = r#"<path d="M21 3 10 14"/><path d="M21 3l-7 18-4-7-7-4z"/>"#;
    pub const DRAFT: &str = r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#;
    pub const ARCHIVE: &str =
        r#"<rect x="3" y="4" width="18" height="5" rx="1"/><path d="M5 9v10h14V9M10 13h4"/>"#;
    pub const FOLDER: &str =
        r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#;
    pub const CHEVRON_RIGHT: &str = r#"<path d="m9 6 6 6-6 6"/>"#;
    pub const CHEVRON_LEFT: &str = r#"<path d="m15 6-6 6 6 6"/>"#;
    pub const CALENDAR: &str =
        r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M16 3v4M8 3v4M3 10h18"/>"#;
    pub const PEOPLE: &str = r#"<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M16 4.6a3.5 3.5 0 0 1 0 6.8M18 14.2a6.5 6.5 0 0 1 3.5 5.8"/>"#;
    pub const PHONE: &str = r#"<path d="M5 3h4l2 5-2.5 1.5a11 11 0 0 0 6 6L16 13l5 2v4a2 2 0 0 1-2 2A16 16 0 0 1 3 5a2 2 0 0 1 2-2z"/>"#;
    pub const IMAGE: &str = r#"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-5-5L5 21"/>"#;
    pub const CLOCK: &str = r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#;
    pub const PIN: &str = r#"<path d="M12 21s-7-6.2-7-11.5a7 7 0 0 1 14 0C19 14.8 12 21 12 21z"/><circle cx="12" cy="9.5" r="2.5"/>"#;
    pub const PLUS: &str = r#"<path d="M12 5v14M5 12h14"/>"#;
    pub const CHECK: &str = r#"<path d="m5 12 5 5 9-10"/>"#;
    pub const REPEAT: &str = r#"<path d="M17 2l3 3-3 3"/><path d="M4 11V9a4 4 0 0 1 4-4h12"/><path d="M7 22l-3-3 3-3"/><path d="M20 13v2a4 4 0 0 1-4 4H4"/>"#;
    pub const BELL: &str = r#"<path d="M6 16V11a6 6 0 0 1 12 0v5l2 2H4z"/><path d="M10 21h4"/>"#;
    pub const VIDEO: &str =
        r#"<rect x="3" y="6" width="13" height="12" rx="2"/><path d="m16 10 5-3v10l-5-3"/>"#;
    pub const CHEVRON_DOWN: &str = r#"<path d="m6 9 6 6 6-6"/>"#;
    pub const DOWNLOAD: &str =
        r#"<path d="M12 4v11"/><path d="m7 10 5 5 5-5"/><path d="M5 20h14"/>"#;
    pub const JUNK: &str = r#"<circle cx="12" cy="12" r="9"/><path d="M5.6 5.6l12.8 12.8"/>"#;
    pub const TRASH: &str = r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"/>"#;
    pub const PEN: &str = r#"<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="m13.5 6.5 4 4"/>"#;
    pub const REFRESH: &str = r#"<path d="M20 11a8 8 0 0 0-14.5-4.5L4 8"/><path d="M4 4v4h4"/><path d="M4 13a8 8 0 0 0 14.5 4.5L20 16"/><path d="M20 20v-4h-4"/>"#;
    pub const REPLY: &str = r#"<path d="M10 8 5 12l5 4"/><path d="M5 12h9a5 5 0 0 1 5 5v1"/>"#;
    pub const REPLY_ALL: &str =
        r#"<path d="M11 8l-4 4 4 4"/><path d="M7 8l-4 4 4 4"/><path d="M7 12h8a5 5 0 0 1 5 5v1"/>"#;
    pub const FORWARD: &str = r#"<path d="M14 8l5 4-5 4"/><path d="M19 12h-9a5 5 0 0 0-5 5v1"/>"#;
    pub const FLAG: &str = r#"<path d="M5 21V4M5 4h11l-2 4 2 4H5"/>"#;
    pub const SETTINGS: &str = r#"<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>"#;
    pub const SEARCH: &str = r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#;
    pub const MINIMIZE: &str = r#"<path d="M6 12h12"/>"#;
    pub const MAXIMIZE: &str = r#"<rect x="6" y="6" width="12" height="12" rx="1.5"/>"#;
    pub const CLOSE: &str = r#"<path d="M6 6l12 12M18 6 6 18"/>"#;
    pub const ATTACHMENT: &str = r#"<path d="M20 11.5 12 19.5a5 5 0 0 1-7-7l8.5-8.5a3.5 3.5 0 0 1 5 5L10 17.5a2 2 0 0 1-3-3l7.5-7.5"/>"#;
    /// Not in the design: a box with an arrow out, for "Openen in browser".
    pub const EXTERNAL: &str = r#"<path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4"/>"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_initials() {
        assert_eq!(initials("Sanne de Vries"), "SV");
        assert_eq!(initials("Jenkins"), "J");
        assert_eq!(initials("(onbekend)"), "?");
        assert_eq!(initials("hans@feka.nl"), "H");
    }

    #[test]
    fn clips_long_text() {
        assert_eq!(clip("kort", 10), "kort");
        assert_eq!(clip("een lange regel", 8), "een lang…");
        assert_eq!(clip("Hoi,\n\n  tot  zo", 20), "Hoi, tot zo");
    }
}
