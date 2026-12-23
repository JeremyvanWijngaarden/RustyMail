//! The user's choices, and the settings dialog from the design (SettingsGeneral, SettingsStorage).
//! The choices are kept outside the cache, so clearing it leaves them alone. The dialog shows only
//! sections whose settings exist; the design's others (accounts, density, tray…) come with them.

use std::borrow::Cow;

use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::style::{self, Colors, MONO, icon, icons};
use crate::ui::{Root, hline, icon_button, on, vline};
use crate::{App, Message};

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
    Some(
        crate::update::data_dir()
            .ok()?
            .join("rustymail/settings.json"),
    )
}

pub fn load() -> Settings {
    crate::cache::load(file()).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    crate::cache::save(file(), settings);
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

const SHARED: &str = "shared-mailbox";

pub fn bind(root: &mut Root, cx: &mut Context<Root>) {
    root.bind(
        cx,
        (SHARED, t!("settings.shared_placeholder").into(), false),
        |app| app.settings.then_some(&app.shared_typing),
        Message::SharedTyping,
        Some(Message::AddShared),
    );
}

/// The dialog over the dimmed app; a click beside it closes it.
pub fn overlay(root: &Root, c: Colors, cx: &mut Context<Root>) -> Option<AnyElement> {
    let app = &root.app;
    if !app.settings {
        return None;
    }
    let header = div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(20.))
        .pr(px(12.))
        .child(icon(icons::SETTINGS, 17.0, c.accent))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::BOLD)
                .child(t!("settings.title").to_string()),
        )
        .child(div().flex_1())
        .child(
            div()
                .px(px(6.))
                .py(px(3.))
                .rounded(px(5.))
                .border_1()
                .border_color(c.line)
                .bg(c.panel2)
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child("Ctrl ,"),
        )
        .child(icon_button(
            "close-settings",
            icons::CLOSE,
            t!("settings.close"),
            Some(Message::ToggleSettings),
            c,
            cx,
        ));
    let body = div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(nav(app.settings_section, c, cx))
        .child(vline(c))
        .child(
            div()
                .id("settings-page")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .bg(c.bg)
                .child(section(root, c, cx)),
        );
    let panel = div()
        .id("settings-panel")
        .w_full()
        .max_w(px(920.))
        .h_full()
        .max_h(px(800.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(14.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel)
        .shadow_lg()
        // The panel keeps its own clicks, so only one beside it reaches the backdrop.
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(header)
        .child(hline(c))
        .child(body);
    Some(
        div()
            .id("settings-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .px(px(24.))
            .pt(px(40.))
            .pb(px(24.))
            .bg(gpui::black().opacity(0.45))
            .on_click(on(cx, Message::ToggleSettings))
            .child(panel)
            .into_any_element(),
    )
}

fn nav(chosen: Section, c: Colors, cx: &mut Context<Root>) -> Div {
    let mut item = |section: Section, paths, label: Cow<'static, str>| {
        let on_it = section == chosen;
        div()
            .id(label.to_string())
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .rounded(px(7.))
            .cursor_pointer()
            .font_weight(if on_it {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .when(on_it, |item| item.bg(c.sel))
            .hover(|item| item.bg(c.sel))
            .on_click(on(cx, Message::SettingsSection(section)))
            .child(icon(paths, 16.0, if on_it { c.accent } else { c.muted }))
            .child(label.to_string())
    };
    let general = item(Section::General, icons::SETTINGS, t!("settings.general"));
    let notifications = item(
        Section::Notifications,
        icons::BELL,
        t!("settings.notifications_section"),
    );
    let storage = item(Section::Storage, icons::ARCHIVE, t!("settings.storage"));
    let about = item(Section::About, icons::DRAFT, t!("settings.about"));
    div()
        .w(px(220.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(10.))
        .py(px(14.))
        .bg(c.panel2)
        .child(general)
        .child(notifications)
        .child(storage)
        .child(about)
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(8.))
                .text_size(px(11.5))
                .text_color(c.muted)
                .child(icon(icons::CHECK, 13.0, c.muted))
                .child(t!("settings.autosave").to_string()),
        )
}

fn section(root: &Root, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let (title, groups) = match app.settings_section {
        Section::General => (
            t!("settings.general"),
            vec![
                group(
                    t!("settings.appearance"),
                    vec![theme_picker(app.prefs.theme, c, cx)],
                    c,
                ),
                group(t!("settings.shared"), shared(root, c, cx), c),
                group(
                    t!("settings.reading"),
                    vec![setting(
                        t!("settings.load_images"),
                        t!("settings.load_images_hint"),
                        switch(
                            "load-images",
                            app.prefs.load_images,
                            Message::SetLoadImages,
                            c,
                            cx,
                        ),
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
                    switch(
                        "notifications",
                        app.prefs.notifications,
                        Message::SetNotifications,
                        c,
                        cx,
                    ),
                    c,
                )],
                c,
            )],
        ),
        Section::Storage => (t!("settings.storage"), storage(app, c, cx)),
        Section::About => (t!("settings.about"), vec![about(c, cx)]),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(18.))
        .px(px(28.))
        .py(px(22.))
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::BOLD)
                .child(title.to_string()),
        )
        .children(groups)
}

/// A titled card of rows, ruled between them, as in the design.
fn group(title: Cow<'static, str>, rows: Vec<AnyElement>, c: Colors) -> Div {
    let mut card = div()
        .px(px(16.))
        .rounded(px(10.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel);
    for (at, item) in rows.into_iter().enumerate() {
        if at > 0 {
            card = card.child(hline(c));
        }
        card = card.child(item);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(title.to_string()),
        )
        .child(card)
}

/// A setting's name and hint on the left, its control on the right.
fn setting(
    name: Cow<'static, str>,
    hint: Cow<'static, str>,
    control: impl IntoElement,
    c: Colors,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .py(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(name.to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c.muted)
                        .child(hint.to_string()),
                ),
        )
        .child(control)
        .into_any_element()
}

/// The shared mailboxes, each with a remove button, and a field to add one.
fn shared(root: &Root, c: Colors, cx: &mut Context<Root>) -> Vec<AnyElement> {
    let mut rows: Vec<AnyElement> = root
        .app
        .prefs
        .shared
        .iter()
        .enumerate()
        .map(|(index, address)| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(10.))
                .child(icon(icons::MAIL, 16.0, c.muted))
                .child(div().flex_1().min_w_0().truncate().child(address.clone()))
                .child(secondary(
                    ("remove-shared", index),
                    t!("settings.shared_remove"),
                    Some(icons::TRASH),
                    Message::RemoveShared(address.clone()),
                    c,
                    cx,
                ))
                .into_any_element()
        })
        .collect();
    rows.push(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.line)
                    .bg(c.panel2)
                    .child(root.field(SHARED)),
            )
            .child(secondary(
                "add-shared",
                t!("settings.shared_add"),
                Some(icons::PLUS),
                Message::AddShared,
                c,
                cx,
            ))
            .into_any_element(),
    );
    rows.push(
        div()
            .py(px(10.))
            .text_size(px(12.))
            .text_color(c.muted)
            .child(t!("settings.shared_hint").to_string())
            .into_any_element(),
    );
    rows
}

/// An on/off switch.
fn switch(
    id: &'static str,
    on_now: bool,
    set: fn(bool) -> Message,
    c: Colors,
    cx: &mut Context<Root>,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on_now { c.accent } else { c.line })
        .when(on_now, |switch| switch.justify_end())
        .on_click(on(cx, set(!on_now)))
        .child(div().size(px(18.)).rounded_full().bg(c.panel))
}

fn secondary(
    id: impl Into<gpui::ElementId>,
    label: Cow<'static, str>,
    paths: Option<&'static str>,
    press: Message,
    c: Colors,
    cx: &mut Context<Root>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .rounded(px(7.))
        .border_1()
        .border_color(c.line)
        .text_size(px(12.5))
        .cursor_pointer()
        .hover(|button| button.bg(c.sel))
        .on_click(on(cx, press))
        .children(paths.map(|paths| icon(paths, 14.0, c.text)))
        .child(label.to_string())
}

fn theme_picker(chosen: Theme, c: Colors, cx: &mut Context<Root>) -> AnyElement {
    let mut card = |theme: Theme, label: Cow<'static, str>| {
        let on_it = theme == chosen;
        div()
            .id(label.to_string())
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(6.))
            .rounded(px(10.))
            .border_1()
            .border_color(if on_it { c.accent } else { c.line })
            .cursor_pointer()
            .text_size(px(12.5))
            .font_weight(if on_it {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .on_click(on(cx, Message::SetTheme(theme)))
            .child(preview(theme))
            .child(label.to_string())
    };
    let light = card(Theme::Light, t!("settings.theme_light"));
    let dark = card(Theme::Dark, t!("settings.theme_dark"));
    let system = card(Theme::System, t!("settings.theme_system"));
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .py(px(14.))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(t!("settings.theme").to_string()),
        )
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(light)
                .child(dark)
                .child(system),
        )
        .into_any_element()
}

/// The little window drawn on each theme card, in that theme's own colors.
fn preview(theme: Theme) -> Div {
    let window = |p: Colors| {
        let bar = |width: f32, height: f32, color| {
            div()
                .w(gpui::relative(width))
                .h(px(height))
                .rounded(px(3.))
                .bg(color)
        };
        div()
            .size_full()
            .flex()
            .child(div().w(gpui::relative(0.22)).h_full().bg(p.panel))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .p(px(8.))
                    .child(bar(0.6, 6.0, p.accent))
                    .child(bar(0.85, 5.0, p.line))
                    .child(bar(0.7, 5.0, p.line)),
            )
    };
    let inside = match theme {
        Theme::Light => window(style::LIGHT),
        Theme::Dark => window(style::DARK),
        Theme::System => div()
            .size_full()
            .flex()
            .child(div().flex_1().h_full().bg(style::LIGHT.bg))
            .child(div().flex_1().h_full().bg(style::DARK.panel)),
    };
    div()
        .h(px(62.))
        .overflow_hidden()
        .rounded(px(7.))
        .bg(if theme == Theme::Dark {
            style::DARK.panel
        } else {
            style::LIGHT.bg
        })
        .child(inside)
}

fn storage(app: &App, c: Colors, cx: &mut Context<Root>) -> Vec<Div> {
    let status = match app.synced {
        Some(at) => {
            let ago = match (chrono::Local::now() - at).num_minutes() {
                ..1 => t!("settings.just_now"),
                minutes => t!("settings.minutes_ago", count = minutes),
            };
            t!("settings.synced", ago = ago)
        }
        None => t!("settings.not_synced"),
    };
    let sync = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .py(px(12.))
        .child(
            div()
                .flex_1()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(t!("settings.sync_status").to_string()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(c.muted)
                        .child(div().size(px(7.)).rounded_full().bg(style::hex(0x3FB97A)))
                        .child(status.to_string()),
                ),
        )
        .child(secondary(
            "sync-now",
            t!("settings.sync_now"),
            Some(icons::REFRESH),
            Message::Tick,
            c,
            cx,
        ));
    let size = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .py(px(16.))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(22.))
                        .font_weight(FontWeight::BOLD)
                        .child(human_size(app.cache_bytes)),
                )
                .child(
                    div()
                        .text_color(c.muted)
                        .child(t!("settings.stored").to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(c.muted)
                .child(t!("settings.cache_hint").to_string()),
        );
    let danger = style::hex(0xE0605A);
    let clear = div()
        .id("clear-cache")
        .h(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .rounded(px(7.))
        .border_1()
        .border_color(danger)
        .text_size(px(12.5))
        .cursor_pointer()
        .hover(|button| button.bg(c.sel))
        .on_click(on(cx, Message::ClearCache))
        .child(icon(icons::TRASH, 14.0, danger))
        .child(t!("settings.clear_cache").to_string());
    vec![
        group(t!("settings.sync"), vec![sync.into_any_element()], c),
        group(
            t!("settings.offline_cache"),
            vec![
                size.into_any_element(),
                setting(
                    t!("settings.clear_cache"),
                    t!("settings.clear_hint"),
                    clear,
                    c,
                ),
            ],
            c,
        ),
    ]
}

fn about(c: Colors, cx: &mut Context<Root>) -> Div {
    let row = div()
        .flex()
        .items_center()
        .gap(px(14.))
        .py(px(14.))
        .child(
            gpui::svg()
                .path("app-icon")
                .size(px(40.))
                .flex_none()
                .text_color(c.accent),
        )
        .child(
            div()
                .flex_1()
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .child("RustyMail"),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .font_family(MONO)
                        .text_color(c.muted)
                        .child(format!("v{}", crate::update::VERSION)),
                ),
        )
        .child(secondary(
            "source",
            t!("settings.source"),
            Some(icons::EXTERNAL),
            Message::OpenProject,
            c,
            cx,
        ));
    group(t!("settings.app"), vec![row.into_any_element()], c)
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
