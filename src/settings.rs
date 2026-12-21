//! The user's choices, and the settings dialog from the design (SettingsGeneral, SettingsStorage).
//! The choices are kept outside the cache, so clearing it leaves them alone. The dialog shows only
//! sections whose settings exist; the design's others (accounts, density, tray…) come with them.

use std::borrow::Cow;

use iced::widget::{
    button, column, container, mouse_area, row, rule, scrollable, space, stack, text, text_input,
    toggler,
};
use iced::{Alignment, Element, Length, Padding, font};
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::style::{self, Colors, MONO, SANS, icon, icons, weight};
use crate::{App, Message, update};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A desktop notification for new unread mail in the inbox.
    pub notifications: bool,
    pub theme: Theme,
    /// External images load without asking; they tell the sender the mail was opened.
    pub load_images: bool,
    /// Addresses of shared mailboxes shown below the user's own folders.
    pub shared: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            notifications: true,
            theme: Theme::System,
            load_images: false,
            shared: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Theme {
    Light,
    Dark,
    #[default]
    System,
}

impl Theme {
    pub fn dark(self, system_dark: bool) -> bool {
        match self {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => system_dark,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Section {
    #[default]
    General,
    Notifications,
    Storage,
    About,
}

fn file() -> Option<std::path::PathBuf> {
    Some(update::data_dir().ok()?.join("rustymail/settings.json"))
}

pub fn load() -> Settings {
    crate::cache::load(file()).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    crate::cache::save(file(), settings);
}

/// The dialog over the dimmed app; a click beside it closes it.
pub fn dialog(app: &App, c: Colors) -> Element<'_, Message> {
    let line = || rule::horizontal(1).style(style::line(c));
    let header = container(
        row![
            icon(icons::SETTINGS, 17.0, c.accent),
            text(t!("settings.title"))
                .size(15)
                .font(weight(SANS, font::Weight::Bold)),
            space::horizontal(),
            container(text("Ctrl ,").size(11).font(MONO).color(c.muted))
                .padding([3, 6])
                .style(style::boxed(c.panel2, c, 5.0)),
            crate::icon_button(
                icons::CLOSE,
                t!("settings.close"),
                Some(Message::ToggleSettings),
                c
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .center_y(52)
    .padding(Padding::ZERO.left(20.0).right(12.0));

    let body = row![
        nav(app.settings_section, c),
        rule::vertical(1).style(style::line(c)),
        container(scrollable(section(app, c)).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::pane(c.bg, c)),
    ];
    let panel = container(column![header, line(), body.height(Length::Fill)])
        .max_width(920)
        .max_height(800)
        .style(style::floating(c, c.panel, 14.0));
    // The panel swallows its own clicks, so only one beside it reaches the backdrop.
    let panel = mouse_area(panel).on_press(Message::Noop);
    let backdrop = mouse_area(
        container(space())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::backdrop),
    )
    .on_press(Message::ToggleSettings);
    stack![
        backdrop,
        container(panel)
            .center_x(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::new(24.0).top(40.0)),
    ]
    .into()
}

fn nav<'a>(chosen: Section, c: Colors) -> Element<'a, Message> {
    let item = |section: Section, paths: &'static str, label: Cow<'static, str>| {
        let on = section == chosen;
        button(
            row![
                icon(paths, 16.0, if on { c.accent } else { c.muted }),
                text(label).font(weight(
                    SANS,
                    if on {
                        font::Weight::Semibold
                    } else {
                        font::Weight::Medium
                    }
                )),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(34)
        .padding([0, 10])
        .style(style::nav_button(c, on))
        .on_press(Message::SettingsSection(section))
    };
    container(
        column![
            item(Section::General, icons::SETTINGS, t!("settings.general")),
            item(
                Section::Notifications,
                icons::BELL,
                t!("settings.notifications_section")
            ),
            item(Section::Storage, icons::ARCHIVE, t!("settings.storage")),
            item(Section::About, icons::DRAFT, t!("settings.about")),
            space::vertical(),
            row![
                icon(icons::CHECK, 13.0, c.muted),
                text(t!("settings.autosave")).size(11.5).color(c.muted),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .padding([8, 10]),
        ]
        .spacing(2),
    )
    .width(220)
    .height(Length::Fill)
    .padding([14, 10])
    .style(style::pane(c.panel2, c))
    .into()
}

fn section(app: &App, c: Colors) -> Element<'_, Message> {
    let (title, groups): (Cow<'static, str>, Vec<Element<'_, Message>>) = match app.settings_section
    {
        Section::General => (
            t!("settings.general"),
            vec![
                group(
                    t!("settings.appearance"),
                    vec![theme_picker(app.prefs.theme, c)],
                    c,
                ),
                group(t!("settings.shared"), shared(app, c), c),
                group(
                    t!("settings.reading"),
                    vec![setting(
                        t!("settings.load_images"),
                        t!("settings.load_images_hint"),
                        switch(app.prefs.load_images, Message::SetLoadImages, c),
                        c,
                    )],
                    c,
                ),
            ],
        ),
        Section::Notifications => (
            t!("settings.notifications_section"),
            vec![group(
                t!("settings.mail"),
                vec![setting(
                    t!("settings.notifications"),
                    t!("settings.notifications_hint"),
                    switch(app.prefs.notifications, Message::SetNotifications, c),
                    c,
                )],
                c,
            )],
        ),
        Section::Storage => (t!("settings.storage"), storage(app, c)),
        Section::About => (t!("settings.about"), vec![about(c)]),
    };
    let mut page = column![
        text(title)
            .size(18)
            .font(weight(SANS, font::Weight::Bold))
            .color(c.text)
    ]
    .spacing(18)
    .padding([22, 28]);
    for group in groups {
        page = page.push(group);
    }
    page.into()
}

/// A titled card of rows, ruled between them, as in the design.
fn group<'a>(
    title: Cow<'static, str>,
    rows: Vec<Element<'a, Message>>,
    c: Colors,
) -> Element<'a, Message> {
    let mut card = column![];
    for (at, item) in rows.into_iter().enumerate() {
        if at > 0 {
            card = card.push(rule::horizontal(1).style(style::line(c)));
        }
        card = card.push(item);
    }
    column![
        text(title).size(11).font(MONO).color(c.muted),
        container(card)
            .width(Length::Fill)
            .padding([0, 16])
            .style(style::boxed(c.panel, c, 10.0)),
    ]
    .spacing(6)
    .into()
}

/// A setting's name and hint on the left, its control on the right.
fn setting<'a>(
    name: Cow<'static, str>,
    hint: Cow<'static, str>,
    control: Element<'a, Message>,
    c: Colors,
) -> Element<'a, Message> {
    row![
        column![
            text(name)
                .font(weight(SANS, font::Weight::Medium))
                .color(c.text),
            text(hint).size(12).color(c.muted),
        ]
        .spacing(1)
        .width(Length::Fill),
        control,
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .padding([12, 0])
    .into()
}

/// The shared mailboxes, each with a remove button, and a field to add one.
fn shared(app: &App, c: Colors) -> Vec<Element<'_, Message>> {
    let mut rows: Vec<Element<'_, Message>> = app
        .prefs
        .shared
        .iter()
        .map(|address| {
            row![
                icon(icons::MAIL, 16.0, c.muted),
                text(address).color(c.text).width(Length::Fill),
                secondary(
                    t!("settings.shared_remove"),
                    Some(icons::TRASH),
                    Message::RemoveShared(address.clone()),
                    c
                ),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .padding([10, 0])
            .into()
        })
        .collect();
    rows.push(
        row![
            container(
                text_input(&t!("settings.shared_placeholder"), &app.shared_typing)
                    .on_input(Message::SharedTyping)
                    .on_submit(Message::AddShared)
                    .style(style::bare_input(c))
            )
            .width(Length::Fill)
            .padding([2, 8])
            .style(style::boxed(c.panel2, c, 6.0)),
            secondary(
                t!("settings.shared_add"),
                Some(icons::PLUS),
                Message::AddShared,
                c
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([12, 0])
        .into(),
    );
    rows.push(
        text(t!("settings.shared_hint"))
            .size(12)
            .color(c.muted)
            .into(),
    );
    rows
}

fn switch<'a>(on: bool, set: fn(bool) -> Message, c: Colors) -> Element<'a, Message> {
    toggler(on)
        .on_toggle(set)
        .size(22)
        .style(style::switch(c))
        .into()
}

fn secondary<'a>(
    label: Cow<'static, str>,
    paths: Option<&'static str>,
    press: Message,
    c: Colors,
) -> Element<'a, Message> {
    let mut content = row![].spacing(6).align_y(Alignment::Center);
    if let Some(paths) = paths {
        content = content.push(icon(paths, 14.0, c.text));
    }
    button(container(content.push(text(label).size(12.5))).center_y(Length::Fill))
        .height(32)
        .padding([0, 12])
        .style(style::outline_button(c))
        .on_press(press)
        .into()
}

fn theme_picker<'a>(chosen: Theme, c: Colors) -> Element<'a, Message> {
    let card = |theme: Theme, label: Cow<'static, str>| {
        let on = theme == chosen;
        button(
            column![
                preview(theme),
                text(label).size(12.5).font(weight(
                    SANS,
                    if on {
                        font::Weight::Semibold
                    } else {
                        font::Weight::Medium
                    }
                )),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(6)
        .style(style::theme_card(c, on))
        .on_press(Message::SetTheme(theme))
    };
    column![
        text(t!("settings.theme"))
            .font(weight(SANS, font::Weight::Medium))
            .color(c.text),
        row![
            card(Theme::Light, t!("settings.theme_light")),
            card(Theme::Dark, t!("settings.theme_dark")),
            card(Theme::System, t!("settings.theme_system")),
        ]
        .spacing(10),
    ]
    .spacing(10)
    .padding([14, 0])
    .into()
}

/// The little window drawn on each theme card, in that theme's own colors.
fn preview<'a>(theme: Theme) -> Element<'a, Message> {
    let window = |p: Colors| -> Element<'a, Message> {
        let bar = |portion: u16, height: f32, color| {
            row![
                container(space())
                    .width(Length::FillPortion(portion))
                    .height(height)
                    .style(style::rounded(color, 3.0)),
                space().width(Length::FillPortion(100 - portion)),
            ]
        };
        row![
            container(space())
                .width(Length::FillPortion(22))
                .height(Length::Fill)
                .style(style::pane(p.panel, p)),
            column![
                bar(60, 6.0, p.accent),
                bar(85, 5.0, p.line),
                bar(70, 5.0, p.line)
            ]
            .spacing(5)
            .padding(8)
            .width(Length::FillPortion(78)),
        ]
        .into()
    };
    let inside: Element<'a, Message> = match theme {
        Theme::Light => window(style::LIGHT),
        Theme::Dark => window(style::DARK),
        Theme::System => row![
            container(space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::rounded(style::LIGHT.bg, 0.0)),
            container(space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::rounded(style::DARK.panel, 0.0)),
        ]
        .into(),
    };
    let background = if theme == Theme::Dark {
        style::DARK.panel
    } else {
        style::LIGHT.bg
    };
    container(inside)
        .width(Length::Fill)
        .height(62)
        .clip(true)
        .style(style::rounded(background, 7.0))
        .into()
}

fn storage(app: &App, c: Colors) -> Vec<Element<'_, Message>> {
    let status = match app.synced {
        Some(at) => {
            let minutes = (chrono::Local::now() - at).num_minutes();
            let ago = match minutes {
                ..1 => t!("settings.just_now"),
                minutes => t!("settings.minutes_ago", count = minutes),
            };
            t!("settings.synced", ago = ago)
        }
        None => t!("settings.not_synced"),
    };
    let dot = container(space())
        .width(7)
        .height(7)
        .style(style::rounded(style::hex(0x3FB97A), 4.0));
    let sync = row![
        column![
            text(t!("settings.sync_status"))
                .font(weight(SANS, font::Weight::Medium))
                .color(c.text),
            row![dot, text(status).size(12).color(c.muted)]
                .spacing(6)
                .align_y(Alignment::Center),
        ]
        .spacing(1)
        .width(Length::Fill),
        secondary(
            t!("settings.sync_now"),
            Some(icons::REFRESH),
            Message::Tick,
            c
        ),
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .padding([12, 0]);

    let size = column![
        row![
            text(human_size(app.cache_bytes))
                .size(22)
                .font(weight(SANS, font::Weight::Bold))
                .color(c.text),
            text(t!("settings.stored")).color(c.muted),
        ]
        .spacing(8)
        .align_y(Alignment::End),
        text(t!("settings.cache_hint")).size(12).color(c.muted),
    ]
    .spacing(6)
    .padding([16, 0]);
    let clear = button(
        container(
            row![
                icon(icons::TRASH, 14.0, style::hex(0xE0605A)),
                text(t!("settings.clear_cache")).size(12.5),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .center_y(Length::Fill),
    )
    .height(32)
    .padding([0, 12])
    .style(style::danger_button(c))
    .on_press(Message::ClearCache);
    vec![
        group(t!("settings.sync"), vec![sync.into()], c),
        group(
            t!("settings.offline_cache"),
            vec![
                size.into(),
                setting(
                    t!("settings.clear_cache"),
                    t!("settings.clear_hint"),
                    clear.into(),
                    c,
                ),
            ],
            c,
        ),
    ]
}

fn about<'a>(c: Colors) -> Element<'a, Message> {
    let logo = iced::widget::svg(iced::widget::svg::Handle::from_memory(
        update::ICON.as_bytes(),
    ))
    .width(40)
    .height(40);
    let name = column![
        text("RustyMail")
            .size(15)
            .font(weight(SANS, font::Weight::Bold))
            .color(c.text),
        text(format!("v{}", update::VERSION))
            .size(11)
            .font(MONO)
            .color(c.muted),
    ]
    .spacing(2)
    .width(Length::Fill);
    group(
        t!("settings.app"),
        vec![
            row![
                logo,
                name,
                secondary(
                    t!("settings.source"),
                    Some(icons::EXTERNAL),
                    Message::OpenProject,
                    c
                ),
            ]
            .spacing(14)
            .align_y(Alignment::Center)
            .padding([14, 0])
            .into(),
        ],
        c,
    )
}

/// 1234567 → "1.2 MB", as the design writes sizes.
fn human_size(bytes: u64) -> String {
    match bytes {
        ..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_design() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(184_557), "185 KB");
        assert_eq!(human_size(3_100_000_000), "3.1 GB");
    }

    #[test]
    fn older_settings_files_keep_working() {
        let old: Settings = serde_json::from_str(r#"{"notifications":false}"#).unwrap();
        assert_eq!(old.theme, Theme::System);
        assert!(!old.notifications);
    }
}
