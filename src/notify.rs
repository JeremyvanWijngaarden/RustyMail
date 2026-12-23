//! Desktop notifications for new inbox mail through `org.freedesktop.Notifications`, as Rusty
//! Teams does on Linux (its ADR 0015): the desktop shows them and applies its Do not disturb.
//! Once their mail reads as read they are withdrawn from the desktop's history (its ADR 0026).

use std::collections::HashMap;
use std::sync::OnceLock;

use iced::futures::{SinkExt, Stream, StreamExt};
use rust_i18n::t;
use zbus::Variant;

use crate::outlook::Mail;

const BUS: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// More new messages at once than this become one summary.
const ONE_EACH_UP_TO: usize = 3;
const PREVIEW_CHARS: usize = 140;

/// What a click on a notification opens.
#[derive(Debug, Clone)]
pub enum Clicked {
    Inbox,
    Mail(String),
}

/// One notification's text, ready for `show`.
#[derive(Debug, Clone)]
pub struct Note {
    summary: String,
    body: String,
}

/// What the desktop reports about a notification shown by `show`.
#[derive(Debug, Clone)]
pub enum Event {
    Clicked(u32),
    /// Gone: clicked away, dismissed or withdrawn.
    Closed(u32),
}

/// The notifications for `mails` (newest first): each with the mails it is about and what its
/// click opens.
pub fn for_new_mail(mails: &[Mail]) -> Vec<(Note, Vec<String>, Clicked)> {
    if mails.len() > ONE_EACH_UP_TO {
        let senders: Vec<_> = mails
            .iter()
            .take(ONE_EACH_UP_TO)
            .map(|mail| mail.sender())
            .collect();
        let note = Note {
            summary: t!("notify.many", count = mails.len()).into(),
            body: format!("{}…", senders.join(", ")),
        };
        let ids = mails.iter().map(|mail| mail.id.clone()).collect();
        return vec![(note, ids, Clicked::Inbox)];
    }
    mails
        .iter()
        .map(|mail| {
            let preview = crate::style::clip(mail.preview(), PREVIEW_CHARS);
            let note = Note {
                summary: mail.sender().into(),
                body: format!("{}\n{preview}", mail.subject()),
            };
            (note, vec![mail.id.clone()], Clicked::Mail(mail.id.clone()))
        })
        .collect()
}

/// One connection for every notification: GNOME lets only the connection that showed a
/// notification close it, and tells that connection alone about clicks. Blocks the first time.
pub(crate) fn connection() -> Option<&'static zbus::Connection> {
    static CONNECTION: OnceLock<Option<zbus::Connection>> = OnceLock::new();
    CONNECTION
        .get_or_init(|| zbus::block_on(zbus::Connection::session()).ok())
        .as_ref()
}

/// Shows it and answers its id; `None` without a notification service. Blocks briefly.
pub fn show(note: &Note) -> Option<u32> {
    // The desktop file is the Flatpak's id inside a Flatpak, else the one `update::install` writes.
    let entry = std::env::var("FLATPAK_ID").unwrap_or_else(|_| crate::update::APP_ID.to_owned());
    let open = t!("notify.open");
    let hints = HashMap::from([
        ("desktop-entry", Variant::from(entry.as_str())),
        ("category", Variant::from("email.arrived")),
    ]);
    let body = escape(&note.body);
    let reply = zbus::block_on(connection()?.call_method(
        Some(BUS),
        PATH,
        Some(BUS),
        "Notify",
        &(
            "RustyMail",
            0u32,
            entry.as_str(),
            note.summary.as_str(),
            body.as_str(),
            vec!["default", open.as_ref()],
            hints,
            -1i32,
        ),
    ))
    .ok()?;
    reply.body().deserialize::<u32>().ok()
}

/// Takes the notification off the screen and out of the desktop's history. Blocks briefly.
pub fn withdraw(id: u32) {
    if let Some(connection) = connection() {
        let _ = zbus::block_on(connection.call_method(
            Some(BUS),
            PATH,
            Some(BUS),
            "CloseNotification",
            &(id,),
        ));
    }
}

/// Clicks on and closings of notifications, for a subscription.
pub fn events() -> impl Stream<Item = Event> {
    iced::stream::channel(8, async |mut events| {
        let Some(connection) = crate::background(connection).await else {
            return;
        };
        let rule = "type='signal',interface='org.freedesktop.Notifications'";
        let Ok(mut signals) = zbus::MessageStream::for_match_rule(rule, connection, None).await
        else {
            return;
        };
        while let Some(Ok(signal)) = signals.next().await {
            let event = match signal.header().member().map(|member| member.as_str()) {
                Some("ActionInvoked") => signal
                    .body()
                    .deserialize::<(u32, String)>()
                    .ok()
                    .filter(|(_, action)| action == "default")
                    .map(|(id, _)| Event::Clicked(id)),
                Some("NotificationClosed") => signal
                    .body()
                    .deserialize::<(u32, u32)>()
                    .ok()
                    .map(|(id, _)| Event::Closed(id)),
                _ => None,
            };
            if let Some(event) = event
                && events.send(event).await.is_err()
            {
                return;
            }
        }
    })
}

/// The sender writes subject and preview, and many desktops read the body as markup.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_from_the_sender_is_shown_as_text() {
        assert_eq!(
            escape("<b>Tom & Jerry</b>"),
            "&lt;b&gt;Tom &amp; Jerry&lt;/b&gt;"
        );
    }
}
