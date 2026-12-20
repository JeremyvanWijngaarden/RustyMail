//! Desktop notifications for new inbox mail through `org.freedesktop.Notifications`, as Rusty
//! Teams does on Linux (its ADR 0015): the desktop shows them and applies its Do not disturb.
//! Once their mail reads as read they are withdrawn from the desktop's history (its ADR 0026).

use iced::futures::{SinkExt, Stream};
use notify_rust::{Hint, Notification};
use rust_i18n::t;

use crate::outlook::Mail;

/// More new messages at once than this become one summary.
const ONE_EACH_UP_TO: usize = 3;
const PREVIEW_CHARS: usize = 140;

/// What a click on a notification opens.
#[derive(Debug, Clone)]
pub enum Clicked {
    Inbox,
    Mail(String),
}

/// What became of a shown notification.
#[derive(Debug, Clone)]
pub enum Event {
    /// On screen with this id, about these mails.
    Shown(Vec<String>, u32),
    /// Clicked or closed: gone from the desktop.
    Ended(u32, Option<Clicked>),
}

/// The notifications for `mails` (newest first): each with the mails it is about and what its
/// click opens.
pub fn for_new_mail(mails: &[Mail]) -> Vec<(Notification, Vec<String>, Clicked)> {
    if mails.len() > ONE_EACH_UP_TO {
        let senders: Vec<_> = mails
            .iter()
            .take(ONE_EACH_UP_TO)
            .map(|mail| mail.sender())
            .collect();
        let body = format!("{}…", senders.join(", "));
        let summary = t!("notify.many", count = mails.len());
        let ids = mails.iter().map(|mail| mail.id.clone()).collect();
        return vec![(base(&summary, &body), ids, Clicked::Inbox)];
    }
    mails
        .iter()
        .map(|mail| {
            let preview = crate::style::clip(mail.preview(), PREVIEW_CHARS);
            let body = format!("{}\n{preview}", mail.subject());
            let ids = vec![mail.id.clone()];
            (
                base(&mail.sender(), &body),
                ids,
                Clicked::Mail(mail.id.clone()),
            )
        })
        .collect()
}

fn base(summary: &str, body: &str) -> Notification {
    // The desktop file is the Flatpak's id inside a Flatpak, else the one `update::install` writes.
    let entry = std::env::var("FLATPAK_ID").unwrap_or_else(|_| crate::update::APP_ID.to_owned());
    let mut notification = Notification::new();
    notification
        .appname("RustyMail")
        .summary(summary)
        .body(&escape(body))
        .icon(&entry)
        .hint(Hint::DesktopEntry(entry.clone()))
        .hint(Hint::Category("email.arrived".into()))
        .action("default", &t!("notify.open"));
    notification
}

/// The sender writes subject and preview, and many desktops read the body as markup.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Shows it and tells its id, then tells when it is clicked or closed. Nothing without a
/// notification service.
pub fn run(
    notification: Notification,
    mails: Vec<String>,
    clicked: Clicked,
) -> impl Stream<Item = Event> {
    iced::stream::channel(2, async move |mut events| {
        let Some(handle) = crate::background(move || notification.show().ok()).await else {
            return;
        };
        let id = handle.id();
        let _ = events.send(Event::Shown(mails, id)).await;
        let opened = crate::background(move || {
            let mut opened = false;
            handle.wait_for_action(|action| opened = action == "default");
            opened
        })
        .await;
        let _ = events
            .send(Event::Ended(id, opened.then_some(clicked)))
            .await;
    })
}

/// Takes the notification off the screen and out of the desktop's history. Blocks briefly.
pub fn withdraw(id: u32) {
    let _ = zbus::block_on(async {
        zbus::Connection::session()
            .await?
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "CloseNotification",
                &(id,),
            )
            .await
    });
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
