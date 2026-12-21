//! The contacts view: the user's own contacts, searched together with the organization's
//! directory, and the chosen one's details with a button to mail them.

use iced::widget::{button, column, container, row, rule, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Padding, font};
use rust_i18n::t;

use crate::outlook::Contact;
use crate::style::{self, Colors, MONO, SANS, icon, icons, weight};
use crate::{App, Message, empty_pane};

/// The search field, then the matching contacts and, while searching, the directory's matches.
pub fn list(app: &App, c: Colors) -> Element<'_, Message> {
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

    let mut items: Vec<Element<'_, Message>> = vec![heading(t!("contacts.own"), c)];
    if own.is_empty() {
        items.push(
            container(text(t!("contacts.none")).size(12.5).color(c.muted))
                .padding([6, 12])
                .into(),
        );
    }
    items.extend(own.into_iter().map(|contact| contact_row(app, contact, c)));
    if !directory.is_empty() {
        items.push(heading(t!("contacts.directory"), c));
        items.extend(
            directory
                .into_iter()
                .map(|person| contact_row(app, person, c)),
        );
    }

    let search = container(
        row![
            icon(icons::SEARCH, 14.0, c.muted),
            text_input(&t!("contacts.search"), &app.contact_search)
                .on_input(Message::ContactSearch)
                .style(style::bare_input(c))
                .padding([6, 0]),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([0, 10])
    .style(style::boxed(c.panel2, c, 8.0));

    container(column![
        container(search).center_y(52).padding([0, 12]),
        rule::horizontal(1).style(style::line(c)),
        scrollable(column(items).padding(Padding {
            top: 0.0,
            right: 6.0,
            bottom: 8.0,
            left: 6.0
        }))
        .height(Length::Fill),
    ])
    .width(380)
    .height(Length::Fill)
    .style(style::pane(c.panel, c))
    .into()
}

fn heading<'a>(label: std::borrow::Cow<'static, str>, c: Colors) -> Element<'a, Message> {
    container(text(label).size(11).font(MONO).color(c.muted))
        .padding(Padding {
            top: 14.0,
            right: 12.0,
            bottom: 6.0,
            left: 12.0,
        })
        .into()
}

fn contact_row<'a>(app: &App, contact: &'a Contact, c: Colors) -> Element<'a, Message> {
    let selected = app.contact.as_ref() == Some(contact);
    let email = contact
        .emails
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    button(
        row![
            style::avatar(&contact.name, 32.0),
            column![
                text(&contact.name)
                    .font(weight(SANS, font::Weight::Semibold))
                    .wrapping(text::Wrapping::None),
                text(email)
                    .size(12)
                    .color(c.muted)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(1),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 10])
    .style(style::row_button(c, selected, 8.0))
    .on_press(Message::PickContact(contact.clone()))
    .into()
}

/// The chosen contact: name, role, a mail button per address, and their phone numbers.
pub fn details(app: &App, c: Colors) -> Element<'_, Message> {
    let Some(contact) = &app.contact else {
        return empty_pane(icons::PEOPLE, t!("contacts.pick"), c);
    };
    let role = [contact.job.as_str(), contact.company.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let mut page = column![
        row![
            style::avatar(&contact.name, 64.0),
            column![
                text(&contact.name)
                    .size(22)
                    .font(weight(SANS, font::Weight::Bold)),
                text(role).color(c.muted),
            ]
            .spacing(2),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    ]
    .spacing(10)
    .padding([26, 32])
    .max_width(820);
    for email in &contact.emails {
        page = page.push(
            button(
                row![
                    icon(icons::MAIL, 16.0, c.accent),
                    text(email),
                    space::horizontal(),
                    text(t!("contacts.mail")).size(12).color(c.muted),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([10, 12])
            .style(style::row_button(c, false, 8.0))
            .on_press(Message::MailTo(email.clone())),
        );
    }
    for phone in &contact.phones {
        page = page.push(
            row![icon(icons::PHONE, 16.0, c.muted), text(phone)]
                .spacing(10)
                .align_y(Alignment::Center)
                .padding([10, 12]),
        );
    }
    scrollable(page).height(Length::Fill).into()
}
