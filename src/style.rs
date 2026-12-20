//! The look from the RustyMail design: colors (light and dark), fonts, and widget styles.

use iced::widget::{button, container, rule, svg, text_editor, text_input};
use iced::{Background, Border, Color, Element, Font, Length, Theme, font, theme::Palette};

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub panel: Color,
    pub panel2: Color,
    pub line: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub sel: Color,
}

const fn hex(rgb: u32) -> Color {
    Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const LIGHT: Colors = Colors {
    panel: hex(0xFFFFFF),
    panel2: hex(0xF0F0EE),
    line: hex(0xE2E2DF),
    text: hex(0x1B1C1F),
    muted: hex(0x5E6168),
    accent: hex(0xC2541F),
    accent_soft: hex(0xF8E6DC),
    on_accent: hex(0xFFFFFF),
    sel: hex(0xECE8E4),
};

pub const DARK: Colors = Colors {
    panel: hex(0x121316),
    panel2: hex(0x18191D),
    line: hex(0x26282E),
    text: hex(0xE8E8EA),
    muted: hex(0x9A9DA5),
    accent: hex(0xE8804A),
    accent_soft: hex(0x3A2418),
    on_accent: hex(0x121316),
    sel: hex(0x22242A),
};

/// Inter and JetBrains Mono when installed; the system's sans and mono otherwise.
pub const SANS: Font = Font::with_name("Inter");
pub const MONO: Font = Font::with_name("JetBrains Mono");

pub fn weight(font: Font, weight: font::Weight) -> Font {
    Font { weight, ..font }
}

pub fn theme(dark: bool) -> Theme {
    let c = if dark { DARK } else { LIGHT };
    let palette = Palette {
        background: c.panel,
        text: c.text,
        primary: c.accent,
        success: hex(0x1D5E3B),
        warning: hex(0x8A3712),
        danger: hex(0xB3261E),
    };
    Theme::custom(
        if dark {
            "RustyMail donker"
        } else {
            "RustyMail licht"
        },
        palette,
    )
}

pub fn pane(background: Color, c: Colors) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(background.into()),
        text_color: Some(c.text),
        ..container::Style::default()
    }
}

pub fn rounded(background: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(background.into()),
        border: Border::default().rounded(radius),
        ..container::Style::default()
    }
}

/// A folder or message row: tinted when selected or hovered.
pub fn row_button(
    c: Colors,
    selected: bool,
    radius: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let tinted =
            selected || matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: tinted.then_some(Background::Color(c.sel)),
            text_color: c.text,
            border: Border::default().rounded(radius),
            ..button::Style::default()
        }
    }
}

pub fn accent_button(c: Colors) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let background = match status {
            button::Status::Hovered | button::Status::Pressed => c.accent.scale_alpha(0.88),
            button::Status::Disabled => c.accent.scale_alpha(0.6),
            button::Status::Active => c.accent,
        };
        button::Style {
            background: Some(background.into()),
            text_color: c.on_accent,
            border: Border::default().rounded(8),
            ..button::Style::default()
        }
    }
}

pub fn outline_button(c: Colors) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: Some(
            match status {
                button::Status::Hovered | button::Status::Pressed => c.panel2,
                _ => c.panel,
            }
            .into(),
        ),
        text_color: if status == button::Status::Disabled {
            c.muted
        } else {
            c.text
        },
        border: Border {
            color: c.line,
            width: 1.0,
            radius: 7.0.into(),
        },
        ..button::Style::default()
    }
}

pub fn icon_button(c: Colors) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then_some(Background::Color(c.panel2)),
        text_color: c.muted,
        border: Border::default().rounded(8),
        ..button::Style::default()
    }
}

/// A box with a thin border, like the search field and key hints.
pub fn boxed(background: Color, c: Colors, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(background.into()),
        text_color: Some(c.muted),
        border: Border {
            color: c.line,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

pub fn line(c: Colors) -> impl Fn(&Theme) -> rule::Style {
    move |_| rule::Style {
        color: c.line,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

/// A text field drawn into its row, without a box of its own.
pub fn bare_input(c: Colors) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_, _| text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        icon: c.muted,
        placeholder: c.muted,
        value: c.text,
        selection: c.accent_soft,
    }
}

pub fn bare_editor(c: Colors) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        placeholder: c.muted,
        value: c.text,
        selection: c.accent_soft,
    }
}

/// A stroke icon from the design (24×24 paths), drawn in `color`.
pub fn icon<'a, Message: 'a>(paths: &str, size: f32, color: Color) -> Element<'a, Message> {
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{paths}</svg>"#
    );
    svg(svg::Handle::from_memory(source.into_bytes()))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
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
    pub const SEARCH: &str = r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#;
    pub const MINIMIZE: &str = r#"<path d="M6 12h12"/>"#;
    pub const MAXIMIZE: &str = r#"<rect x="6" y="6" width="12" height="12" rx="1.5"/>"#;
    pub const CLOSE: &str = r#"<path d="M6 6l12 12M18 6 6 18"/>"#;
    pub const ATTACHMENT: &str = r#"<path d="M20 11.5 12 19.5a5 5 0 0 1-7-7l8.5-8.5a3.5 3.5 0 0 1 5 5L10 17.5a2 2 0 0 1-3-3l7.5-7.5"/>"#;
    /// Not in the design: a box with an arrow out, for "Openen in browser".
    pub const EXTERNAL: &str = r#"<path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4"/>"#;
}

const AVATARS: [u32; 7] = [
    0xF2C6A8, 0xF0DFA6, 0xC9D3EE, 0xD5D9DE, 0xE6CFE8, 0xC7E3E8, 0xBFD8C9,
];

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

/// A round avatar with initials; the same name always gets the same pastel.
pub fn avatar<'a, Message: 'a>(name: &str, size: f32) -> Element<'a, Message> {
    let tint = hex(AVATARS[name.bytes().map(usize::from).sum::<usize>() % AVATARS.len()]);
    container(
        iced::widget::text(initials(name))
            .size(size * 0.375)
            .font(weight(SANS, font::Weight::Semibold))
            .color(hex(0x1B1C1F)),
    )
    .center(Length::Fixed(size))
    .style(rounded(tint, size / 2.0))
    .into()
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
