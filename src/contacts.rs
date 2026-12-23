//! The contacts view: the user's own contacts and, while searching, the directory.

use gpui::{AnyElement, Context, Div, FontWeight, div, prelude::*, px};
use rust_i18n::t;

use crate::outlook::Contact;
use crate::style::{self, Colors, MONO, icon, icons};
use crate::ui::{Root, empty_pane, hline, on, vline};
use crate::{App, Message};

const SEARCH: &str = "contact-search";

pub fn bind(root: &mut Root, cx: &mut Context<Root>) {
    root.bind(
        cx,
        (SEARCH, t!("contacts.search").into(), false),
        |app| Some(&app.contact_search),
        Message::ContactSearch,
        None,
    );
}

pub fn view(root: &Root, c: Colors, cx: &mut Context<Root>) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .child(list(root, c, cx))
        .child(vline(c))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(details(&root.app, c, cx)),
        )
        .into_any_element()
}

/// The search field, then the matching contacts and, while searching, the directory's matches.
fn list(root: &Root, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let query = app.contact_search.trim().to_lowercase();
    let matches = |contact: &&Contact| {
        query.is_empty()
            || contact.name.to_lowercase().contains(&query)
            || contact
                .emails
                .iter()
                .any(|email| email.to_lowercase().contains(&query))
    };
    let own: Vec<&Contact> = app.contacts.iter().filter(matches).collect();
    // A directory match that is also a contact shows once, as the contact.
    let directory: Vec<&Contact> = app
        .directory
        .iter()
        .filter(|person| {
            !own.iter().any(|contact| {
                contact.emails.iter().any(|email| {
                    person
                        .emails
                        .iter()
                        .any(|other| other.eq_ignore_ascii_case(email))
                })
            })
        })
        .collect();
    let mut items: Vec<AnyElement> = vec![heading(t!("contacts.own"), c).into_any_element()];
    if own.is_empty() {
        items.push(
            div()
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.5))
                .text_color(c.muted)
                .child(t!("contacts.none").to_string())
                .into_any_element(),
        );
    }
    let mut index = 0;
    let mut row = |contact: &Contact| {
        index += 1;
        contact_row(app, index, contact, c, cx).into_any_element()
    };
    items.extend(own.into_iter().map(&mut row));
    if !directory.is_empty() {
        items.push(heading(t!("contacts.directory"), c).into_any_element());
        items.extend(directory.into_iter().map(&mut row));
    }
    let search = div()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel2)
        .child(icon(icons::SEARCH, 14.0, c.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .py(px(6.))
                .child(root.field(SEARCH)),
        );
    div()
        .w(px(380.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(52.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(12.))
                .child(search),
        )
        .child(hline(c))
        .child(
            div()
                .id("contacts")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(6.))
                .pb(px(8.))
                .children(items),
        )
}

fn heading(label: impl Into<String>, c: Colors) -> Div {
    div()
        .pt(px(14.))
        .pb(px(6.))
        .px(px(12.))
        .text_size(px(11.))
        .font_family(MONO)
        .text_color(c.muted)
        .child(label.into())
}

fn contact_row(
    app: &App,
    index: usize,
    contact: &Contact,
    c: Colors,
    cx: &mut Context<Root>,
) -> impl IntoElement + use<> {
    let selected = app.contact.as_ref() == Some(contact);
    let email = contact.emails.first().cloned().unwrap_or_default();
    div()
        .id(("contact", index))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .when(selected, |row| row.bg(c.sel))
        .hover(|row| row.bg(c.sel))
        .on_click(on(cx, Message::PickContact(contact.clone())))
        .child(style::avatar(&contact.name, 32.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(contact.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(c.muted)
                        .child(email),
                ),
        )
}

/// The chosen contact: name, role, a mail button per address, and their phone numbers.
fn details(app: &App, c: Colors, cx: &mut Context<Root>) -> AnyElement {
    let Some(contact) = &app.contact else {
        return empty_pane(icons::PEOPLE, t!("contacts.pick").into(), c).into_any_element();
    };
    let role = [contact.job.as_str(), contact.company.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let emails = contact.emails.iter().enumerate().map(|(index, email)| {
        div()
            .id(("mail-to", index))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|row| row.bg(c.sel))
            .on_click(on(cx, Message::MailTo(email.clone())))
            .child(icon(icons::MAIL, 16.0, c.accent))
            .child(div().flex_1().child(email.clone()))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .child(t!("contacts.mail").to_string()),
            )
    });
    let emails: Vec<_> = emails.collect();
    let phones = contact.phones.iter().map(|phone| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .child(icon(icons::PHONE, 16.0, c.muted))
            .child(phone.clone())
    });
    div()
        .id("contact-details")
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .max_w(px(820.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .px(px(32.))
                .py(px(26.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(style::avatar(&contact.name, 64.0))
                        .child(
                            div()
                                .child(
                                    div()
                                        .text_size(px(22.))
                                        .font_weight(FontWeight::BOLD)
                                        .child(contact.name.clone()),
                                )
                                .child(div().text_color(c.muted).child(role)),
                        ),
                )
                .children(emails)
                .children(phones),
        )
        .into_any_element()
}
