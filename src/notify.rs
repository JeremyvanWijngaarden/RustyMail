//! Desktop notifications for new inbox mail through `org.freedesktop.Notifications`, as Rusty
//! Teams does on Linux (its ADR 0015): the desktop shows them and applies its Do not disturb.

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

/// The notifications for `mails` (newest first), each with what its click opens.
pub fn for_new_mail(mails: &[Mail]) -> Vec<(Notification, Clicked)> {
    if mails.len() > ONE_EACH_UP_TO {
        let senders: Vec<_> = mails
            .iter()
            .take(ONE_EACH_UP_TO)
            .map(|mail| mail.sender())
            .collect();
        let body = format!("{}…", senders.join(", "));
        let summary = t!("notify.many", count = mails.len());
        return vec![(base(&summary, &body), Clicked::Inbox)];
    }
    mails
        .iter()
        .map(|mail| {
            let preview = crate::style::clip(mail.preview(), PREVIEW_CHARS);
            let body = format!("{}\n{preview}", mail.subject());
            (base(&mail.sender(), &body), Clicked::Mail(mail.id.clone()))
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

/// Shows it, then waits until it is clicked or closed: run it on a worker thread.
/// `None` without a notification service or when it was closed unclicked.
pub fn show(notification: Notification, clicked: Clicked) -> Option<Clicked> {
    let handle = notification.show().ok()?;
    let mut opened = false;
    handle.wait_for_action(|action| opened = action == "default");
    opened.then_some(clicked)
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
