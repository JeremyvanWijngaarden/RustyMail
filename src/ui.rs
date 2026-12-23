//! The window: it owns the app's state, hands every message to `update`, runs what that asks
//! for, and draws the frame around the views. Also the small widgets the views share.

use std::time::Duration;

use futures::StreamExt;
use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent, ModifiersChangedEvent,
    MouseButton, ResizeEdge, ScrollHandle, SharedString, Stateful, Window, WindowAppearance, div,
    prelude::*, px,
};
use rust_i18n::t;

use crate::input::{Input, InputEvent};
use crate::style::{self, Colors, MONO, icon, icons};
use crate::task::Effect;
use crate::{App, Field, Message, Offer, View, boot, mail, shortcut, update};

pub struct Root {
    pub app: App,
    focus: FocusHandle,
    /// What `update` asked of the window; the next frame carries it out.
    effects: Vec<Effect>,
    pub list_scroll: ScrollHandle,
    /// The calendar's day grid.
    pub grid_scroll: ScrollHandle,
    fields: Vec<Bound>,
}

/// A text field and the piece of the app's state it edits.
struct Bound {
    name: &'static str,
    input: Entity<Input>,
    /// What the state holds; `None` while that part is not on screen.
    value: fn(&App) -> Option<&String>,
}

fn dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// A click handler that sends `message`.
pub fn on(
    cx: &mut Context<Root>,
    message: Message,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |root, _, _, cx| root.send(message.clone(), cx))
}

impl Root {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (mut app, task) = boot();
        app.dark = dark(window.appearance());
        let mut root = Root {
            app,
            focus: cx.focus_handle(),
            effects: Vec::new(),
            list_scroll: ScrollHandle::new(),
            grid_scroll: ScrollHandle::new(),
            fields: Vec::new(),
        };
        root.bind(
            cx,
            (crate::SEARCH_FIELD, t!("search.placeholder").into(), false),
            |app| Some(&app.search),
            Message::SearchInput,
            Some(Message::Search),
        );
        root.bind(
            cx,
            ("to", t!("compose.address_hint").into(), false),
            |app| app.compose.as_ref().map(|compose| &compose.to.typing),
            |typed| Message::RecipientInput(Field::To, typed),
            Some(Message::CommitRecipient(Field::To)),
        );
        root.bind(
            cx,
            ("cc", String::new(), false),
            |app| app.compose.as_ref().map(|compose| &compose.cc.typing),
            |typed| Message::RecipientInput(Field::Cc, typed),
            Some(Message::CommitRecipient(Field::Cc)),
        );
        root.bind(
            cx,
            ("bcc", String::new(), false),
            |app| app.compose.as_ref().map(|compose| &compose.bcc.typing),
            |typed| Message::RecipientInput(Field::Bcc, typed),
            Some(Message::CommitRecipient(Field::Bcc)),
        );
        root.bind(
            cx,
            ("subject", t!("compose.subject").into(), false),
            |app| app.compose.as_ref().map(|compose| &compose.subject),
            Message::EditSubject,
            None,
        );
        root.bind(
            cx,
            ("body", t!("compose.body").into(), true),
            |app| app.compose.as_ref().map(|compose| &compose.body),
            Message::EditBody,
            None,
        );
        crate::calendar::bind(&mut root, cx);
        crate::contacts::bind(&mut root, cx);
        crate::settings::bind(&mut root, cx);
        root.run(task, cx);
        root.focus.focus(window, cx);
        cx.observe_window_appearance(window, |root, window, cx| {
            root.send(Message::ThemeMode(dark(window.appearance())), cx)
        })
        .detach();
        cx.observe_window_activation(window, |root, window, cx| {
            root.send(Message::Focused(window.is_window_active()), cx)
        })
        .detach();
        root.every(crate::REFRESH_EVERY, cx, |app| {
            app.session.is_some().then_some(Message::Tick)
        });
        root.every(crate::UPDATE_EVERY, cx, |app| {
            (app.place == crate::update::Place::Installed).then_some(Message::CheckUpdate)
        });
        let (sender, mut clicks) = futures::channel::mpsc::channel(8);
        cx.background_spawn(crate::notify::events(sender)).detach();
        cx.spawn(async move |root, cx| {
            while let Some(event) = clicks.next().await {
                let sent = root.update(cx, |root, cx| root.send(Message::Notification(event), cx));
                if sent.is_err() {
                    return;
                }
            }
        })
        .detach();
        root
    }

    /// Sends what `message` makes of the state, now and after every `pause`.
    fn every(&self, pause: Duration, cx: &mut Context<Self>, message: fn(&App) -> Option<Message>) {
        cx.spawn(async move |root, cx| {
            loop {
                cx.background_executor().timer(pause).await;
                let sent = root.update(cx, |root, cx| {
                    if let Some(message) = message(&root.app) {
                        root.send(message, cx);
                    }
                });
                if sent.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Makes a text field named `name` that edits one string of the state: typing sends
    /// `changed`, Enter sends `submit`.
    pub fn bind(
        &mut self,
        cx: &mut Context<Self>,
        (name, placeholder, multiline): (&'static str, String, bool),
        value: fn(&App) -> Option<&String>,
        changed: fn(String) -> Message,
        submit: Option<Message>,
    ) {
        let input = cx.new(|cx| Input::new(cx, placeholder, multiline));
        cx.subscribe(&input, move |root, input, event, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).text().to_owned();
                root.send(changed(text), cx)
            }
            InputEvent::Submit => {
                if let Some(message) = submit.clone() {
                    root.send(message, cx)
                }
            }
        })
        .detach();
        self.fields.push(Bound { name, input, value });
    }

    /// The text field made by `bind` under this name.
    pub fn field(&self, name: &str) -> Entity<Input> {
        let bound = self.fields.iter().find(|bound| bound.name == name);
        bound.expect("no such text field").input.clone()
    }

    pub fn send(&mut self, message: Message, cx: &mut Context<Self>) {
        let task = update(&mut self.app, message);
        self.run(task, cx);
        // `update` may have changed what a field edits: a sent mail empties them, an address
        // that became a chip leaves its field.
        for bound in &self.fields {
            if let Some(value) = (bound.value)(&self.app)
                && bound.input.read(cx).text() != value
            {
                bound
                    .input
                    .update(cx, |input, cx| input.set_text(value, cx));
            }
        }
        cx.notify();
    }

    fn run(&mut self, task: crate::Task<Message>, cx: &mut Context<Self>) {
        self.effects.extend(task.effects);
        for job in task.jobs {
            cx.spawn(async move |root, cx| {
                let message = job.await;
                let _ = root.update(cx, |root, cx| root.send(message, cx));
            })
            .detach();
        }
    }

    fn apply(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        match effect {
            Effect::Focus(name) => {
                if let Some(bound) = self.fields.iter().find(|bound| bound.name == name) {
                    let focus = bound.input.read(cx).focus.clone();
                    focus.focus(window, cx);
                }
            }
            Effect::ScrollTo(name, top) => {
                if name == crate::calendar::GRID {
                    self.grid_scroll.set_offset(gpui::point(px(0.), px(-top)));
                }
            }
            Effect::Minimize => window.minimize_window(),
            Effect::ToggleMaximize => window.zoom_window(),
            Effect::Raise => window.activate_window(),
            Effect::Close => window.remove_window(),
            Effect::Quit => cx.quit(),
        }
    }

    fn header(&self, c: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("header")
            .h(px(44.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.))
            .pl(px(14.))
            .pr(px(8.))
            .bg(c.panel2)
            // The window has no title bar of its own: this one moves it.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .on_click(cx.listener(|root, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    root.send(Message::WindowToggleMaximize, cx);
                }
            }))
            .child(
                gpui::svg()
                    .path("app-icon")
                    .size(px(22.))
                    .flex_none()
                    .text_color(c.accent),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("RustyMail"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .font_family(MONO)
                    .text_color(c.muted)
                    .child(concat!("v", env!("CARGO_PKG_VERSION"))),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(self.search_box(c, cx)),
            )
            .child(icon(icons::REFRESH, 14.0, c.muted))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .whitespace_nowrap()
                    .child(self.app.status.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .child(icon_button(
                        "minimize",
                        icons::MINIMIZE,
                        t!("window.minimize"),
                        Some(Message::WindowMinimize),
                        c,
                        cx,
                    ))
                    .child(icon_button(
                        "maximize",
                        icons::MAXIMIZE,
                        t!("window.maximize"),
                        Some(Message::WindowToggleMaximize),
                        c,
                        cx,
                    ))
                    .child(icon_button(
                        "close",
                        icons::CLOSE,
                        t!("window.close"),
                        Some(Message::WindowClose),
                        c,
                        cx,
                    )),
            )
    }

    /// The banner under the header about installing or updating RustyMail.
    fn offer(&self, c: Colors, cx: &mut Context<Self>) -> Option<Div> {
        let (message, action) = match &self.app.offer {
            Offer::Nothing => return None,
            Offer::Install => (
                t!("offer.install_prompt").to_string(),
                Some((t!("offer.install"), Message::Install)),
            ),
            Offer::Installing => (t!("offer.installing").to_string(), None),
            Offer::Update(found) => (
                t!(
                    "offer.available",
                    new = found.version,
                    current = crate::update::VERSION
                )
                .to_string(),
                Some((t!("offer.update"), Message::StartUpdate)),
            ),
            Offer::Downloading(version) => {
                (t!("offer.downloading", version = version).to_string(), None)
            }
            Offer::Restart(text) => (text.clone(), Some((t!("offer.restart"), Message::Restart))),
        };
        let buttons = action.map(|(label, press)| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .id("offer-action")
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .rounded(px(7.))
                        .bg(c.accent)
                        .text_color(c.on_accent)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|button| button.opacity(0.9))
                        .on_click(on(cx, press))
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .id("offer-dismiss")
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .px(px(10.))
                        .rounded(px(7.))
                        .text_color(c.muted)
                        .cursor_pointer()
                        .hover(|button| button.bg(c.sel))
                        .on_click(on(cx, Message::DismissOffer))
                        .child(t!("offer.not_now").to_string()),
                )
        });
        Some(
            div()
                .flex_none()
                .child(
                    div()
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .bg(c.accent_soft)
                        .child(icon(icons::REFRESH, 15.0, c.accent))
                        .child(div().flex_1().child(message))
                        .children(buttons),
                )
                .child(hline(c)),
        )
    }

    fn search_box(&self, c: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let idle = self.app.search.is_empty() && self.app.searching.is_none();
        div()
            .h(px(30.))
            .w_full()
            .max_w(px(560.))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(10.))
            .pr(px(6.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            // A press here goes to the field, not to dragging the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(icons::SEARCH, 15.0, c.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.field(crate::SEARCH_FIELD)),
            )
            .child(match idle {
                true => div()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(c.line)
                    .bg(c.panel2)
                    .text_size(px(11.))
                    .font_family(MONO)
                    .child("Ctrl K")
                    .into_any_element(),
                false => div()
                    .id("clear-search")
                    .p(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|button| button.bg(c.sel))
                    .on_click(on(cx, Message::ClearSearch))
                    .child(icon(icons::CLOSE, 14.0, c.muted))
                    .into_any_element(),
            })
    }

    /// The rail from the design: 48×52 tiles, the icon over its name, the unread count top right.
    fn rail(&self, c: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let app = &self.app;
        let unread = app
            .folders
            .first()
            .map_or(0, |inbox| inbox.unread_item_count);
        let mut item = |paths, label: std::borrow::Cow<'static, str>, view: View, badge: u32| {
            let chosen = app.view == view;
            let tint = if chosen { c.accent } else { c.muted };
            let tile = div()
                .id(label.to_string())
                .relative()
                .w(px(48.))
                .h(px(52.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(chosen, |tile| tile.bg(c.sel))
                .hover(|tile| tile.bg(c.sel))
                .on_click(on(cx, Message::Show(view)))
                .child(icon(paths, 20.0, tint))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(tint)
                        .child(label.to_string()),
                );
            tile.when(badge > 0, |tile| {
                tile.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right_0()
                        .h(px(16.))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .bg(c.accent)
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(c.on_accent)
                        .child(badge.min(99).to_string()),
                )
            })
        };
        let mail = item(icons::MAIL, t!("rail.mail"), View::Mail, unread);
        let calendar = item(icons::CALENDAR, t!("rail.calendar"), View::Calendar, 0);
        let contacts = item(icons::PEOPLE, t!("rail.contacts"), View::Contacts, 0);
        div()
            .w(px(56.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .py(px(10.))
            .bg(c.panel2)
            .child(mail)
            .child(calendar)
            .child(contacts)
            .child(div().flex_1())
            .child(
                div()
                    .id("settings")
                    .w(px(48.))
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(app.settings, |tile| tile.bg(c.sel))
                    .hover(|tile| tile.bg(c.sel))
                    .tooltip(tip(t!("settings.title"), c))
                    .on_click(on(cx, Message::ToggleSettings))
                    .child(icon(
                        icons::SETTINGS,
                        20.0,
                        if app.settings { c.accent } else { c.muted },
                    )),
            )
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for effect in std::mem::take(&mut self.effects) {
            self.apply(effect, window, cx);
        }
        // Keys reach the shortcuts through whatever has the focus: never leave it with nothing.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        let c = self.app.colors();
        let panes: AnyElement = match self.app.view {
            View::Mail => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(mail::sidebar(&self.app, c, cx))
                .child(vline(c))
                .child(mail::list(self, c, cx))
                .child(vline(c))
                .child(mail::reading(self, c, cx))
                .into_any_element(),
            View::Calendar => crate::calendar::view(self, c, cx),
            View::Contacts => crate::contacts::view(self, c, cx),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(c.panel)
            .text_color(c.text)
            .font_family(style::SANS)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|root, event: &KeyDownEvent, _, cx| {
                if let Some(message) = shortcut(&event.keystroke) {
                    root.send(message, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|root, event: &ModifiersChangedEvent, _, cx| {
                root.send(Message::AltHeld(event.modifiers.alt), cx)
            }))
            .child(self.header(c, cx))
            .child(hline(c))
            .children(self.offer(c, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.rail(c, cx))
                    .child(vline(c))
                    .child(panes),
            )
            .children(crate::calendar::overlay(self, c, cx))
            .children(crate::settings::overlay(self, c, cx))
            .children(resize_edges())
    }
}

/// The window draws its own frame, so its edges and corners have to resize it.
fn resize_edges() -> Vec<Div> {
    use ResizeEdge::*;
    const GRIP: f32 = 5.0;
    [
        Top,
        Bottom,
        Left,
        Right,
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    ]
    .into_iter()
    .map(|edge| {
        let grip = div()
            .absolute()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                window.start_window_resize(edge)
            });
        let across = matches!(edge, Top | Bottom);
        let along = matches!(edge, Left | Right);
        let grip = match edge {
            Top | TopLeft | TopRight => grip.top_0(),
            Bottom | BottomLeft | BottomRight => grip.bottom_0(),
            Left | Right => grip.top(px(GRIP * 2.)).bottom(px(GRIP * 2.)),
        };
        let grip = match edge {
            Left | TopLeft | BottomLeft => grip.left_0(),
            Right | TopRight | BottomRight => grip.right_0(),
            Top | Bottom => grip.left(px(GRIP * 2.)).right(px(GRIP * 2.)),
        };
        let grip = match (across, along) {
            (true, _) => grip.h(px(GRIP)).cursor_ns_resize(),
            (_, true) => grip.w(px(GRIP)).cursor_ew_resize(),
            _ => grip.size(px(GRIP * 2.)),
        };
        match edge {
            TopLeft | BottomRight => grip.cursor_nwse_resize(),
            TopRight | BottomLeft => grip.cursor_nesw_resize(),
            _ => grip,
        }
    })
    .collect()
}

pub fn hline(c: Colors) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(c.line)
}

pub fn vline(c: Colors) -> Div {
    div().w(px(1.)).h_full().flex_none().bg(c.line)
}

pub fn empty_pane(paths: &'static str, hint: SharedString, c: Colors) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .text_color(c.muted)
        .child(icon(paths, 32.0, c.muted))
        .child(hint)
}

struct Tip(SharedString, Colors);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = self.1;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel)
            .text_color(c.text)
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

/// A tooltip with `label`, for `.tooltip(…)`.
pub fn tip(
    label: impl Into<String>,
    c: Colors,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let label = SharedString::from(label.into());
    move |_, cx| cx.new(|_| Tip(label.clone(), c)).into()
}

/// A 30×30 icon that shows its name on hover; without a message it does nothing.
pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    paths: &'static str,
    label: impl Into<String>,
    on_press: Option<Message>,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    tinted_icon_button(id, paths, label, on_press, c, c.muted, cx)
}

pub fn tinted_icon_button(
    id: impl Into<gpui::ElementId>,
    paths: &'static str,
    label: impl Into<String>,
    on_press: Option<Message>,
    c: Colors,
    tint: style::Color,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .size(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .tooltip(tip(label, c))
        .child(icon(paths, 18.0, tint));
    match on_press {
        Some(message) => button
            .cursor_pointer()
            .hover(|button| button.bg(c.sel))
            // The header drags the window on a press: a button in it must keep the press.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(on(cx, message)),
        None => button.opacity(0.4),
    }
}

/// An outlined button with an icon and a label.
pub fn outline_button(
    id: impl Into<gpui::ElementId>,
    paths: &'static str,
    label: impl Into<String>,
    on_press: Option<Message>,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(c.line)
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(icon(paths, 15.0, c.text))
        .child(label.into());
    match on_press {
        Some(message) => button
            .cursor_pointer()
            .hover(|button| button.bg(c.sel))
            .on_click(on(cx, message)),
        None => button.opacity(0.4),
    }
}
