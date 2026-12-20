mod browser;
mod html;
mod outlook;

use std::sync::{Arc, Mutex};

use iced::widget::{
    button, column, container, rich_text, row, rule, scrollable, span, text, text_editor,
    text_input,
};
use iced::{Element, Font, Length, Subscription, Task, font};

use outlook::{Folder, Mail, MailBody, Outlook};

const FOLDER_SIZE: usize = 50;
/// shortcut: polls; Outlook Web's own push channel would be instant but is undocumented.
const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// The Outlook session, shared with the worker threads that call it.
#[derive(Debug, Clone)]
struct Session(Arc<Mutex<Outlook>>);

impl Session {
    /// Runs `job` on its own thread: the session blocks while it waits for the browser.
    fn run<T, F>(&self, job: F) -> impl Future<Output = Result<T, String>> + use<T, F>
    where
        T: Send + 'static,
        F: FnOnce(&mut Outlook) -> browser::Result<T> + Send + 'static,
    {
        let session = self.0.clone();
        background(move || {
            let mut outlook = session
                .lock()
                .map_err(|_| "the Outlook session crashed".to_owned())?;
            job(&mut outlook).map_err(|error| error.to_string())
        })
    }
}

fn background<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = T> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(job());
    });
    async move {
        receiver
            .await
            .expect("worker thread ended without an answer")
    }
}

/// How a compose answers an existing message.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Respond {
    Reply,
    ReplyAll,
    Forward,
}

/// A new mail, or an answer when `answers` holds how and the id of the original.
struct Compose {
    answers: Option<(Respond, String)>,
    /// For a reply: who wrote the original and when, and its text, shown under the editor.
    quote_header: String,
    quote: String,
    to: String,
    subject: String,
    body: text_editor::Content,
    sending: bool,
}

#[derive(Default)]
struct App {
    compose: Option<Compose>,
    /// A background refresh is under way; the next tick skips.
    refreshing: bool,
    session: Option<Session>,
    status: String,
    folders: Vec<Folder>,
    folder: Option<String>,
    mails: Vec<Mail>,
    open: Option<String>,
    body: Vec<html::Span>,
    /// The original HTML of the open message, for "Openen in browser".
    body_html: Option<String>,
}

impl App {
    fn open_mail(&self) -> Option<&Mail> {
        self.mails
            .iter()
            .find(|mail| Some(&mail.id) == self.open.as_ref())
    }
}

/// Answers carry the folder or message id they belong to: one the user already left is dropped.
#[derive(Debug, Clone)]
enum Message {
    Connected(Result<Session, String>),
    Folders(Result<Vec<Folder>, String>),
    SelectFolder(String),
    Mails(String, Result<Vec<Mail>, String>),
    Open(String),
    Body(String, Result<MailBody, String>),
    OpenLink(String),
    Tick,
    Refreshed(String, Result<(Vec<Folder>, Vec<Mail>), String>),
    OpenInBrowser,
    MarkedRead {
        folder: String,
        mail: String,
        done: Result<(), String>,
    },
    NewMail,
    Respond(Respond),
    EditTo(String),
    EditSubject(String),
    EditBody(text_editor::Action),
    Send,
    Sent(Result<(), String>),
    Discard,
}

fn boot() -> (App, Task<Message>) {
    let app = App {
        status:
            "Verbinden met Outlook… (een browservenster verschijnt alleen als je moet inloggen)"
                .into(),
        ..App::default()
    };
    let connect = background(|| {
        Outlook::connect()
            .map(|outlook| Session(Arc::new(Mutex::new(outlook))))
            .map_err(|error| error.to_string())
    });
    (app, Task::perform(connect, Message::Connected))
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Connected(Ok(session)) => {
            app.status = "Mappen laden…".into();
            let folders = session.run(|outlook| outlook.folders());
            app.session = Some(session);
            Task::perform(folders, Message::Folders)
        }
        Message::Connected(Err(error)) | Message::Folders(Err(error)) => {
            app.status = format!("Fout: {error}");
            Task::none()
        }
        Message::Folders(Ok(folders)) => {
            let first = folders.first().map(|folder| folder.id.clone());
            app.folders = folders;
            first.map_or_else(Task::none, |id| update(app, Message::SelectFolder(id)))
        }
        Message::SelectFolder(id) => {
            let Some(session) = &app.session else {
                return Task::none();
            };
            app.status = "Berichten laden…".into();
            app.folder = Some(id.clone());
            app.mails.clear();
            app.open = None;
            let folder = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.messages(&folder, FOLDER_SIZE)),
                move |mails| Message::Mails(id.clone(), mails),
            )
        }
        Message::Tick => {
            let (Some(session), Some(folder), false) = (&app.session, &app.folder, app.refreshing)
            else {
                return Task::none();
            };
            app.refreshing = true;
            let (id, folder) = (folder.clone(), folder.clone());
            Task::perform(
                session.run(move |outlook| {
                    Ok((outlook.folders()?, outlook.messages(&id, FOLDER_SIZE)?))
                }),
                move |result| Message::Refreshed(folder.clone(), result),
            )
        }
        Message::Refreshed(folder, result) => {
            app.refreshing = false;
            match result {
                Ok((folders, mails)) => {
                    app.folders = folders;
                    // The user may have switched folders meanwhile; then only the counts are new.
                    if app.folder.as_ref() == Some(&folder) {
                        let new = mails
                            .iter()
                            .filter(|mail| !app.mails.iter().any(|known| known.id == mail.id))
                            .count();
                        app.mails = mails;
                        match new {
                            0 => {}
                            1 => app.status = "1 nieuw bericht".into(),
                            new => app.status = format!("{new} nieuwe berichten"),
                        }
                    }
                }
                Err(error) => app.status = format!("Vernieuwen mislukt: {error}"),
            }
            Task::none()
        }
        Message::Mails(folder, mails) => {
            if app.folder.as_ref() == Some(&folder) {
                match mails {
                    Ok(mails) => {
                        app.status = format!("{} berichten", mails.len());
                        app.mails = mails;
                    }
                    Err(error) => app.status = format!("Fout: {error}"),
                }
            }
            Task::none()
        }
        Message::Open(id) => {
            let (Some(session), Some(folder)) = (&app.session, &app.folder) else {
                return Task::none();
            };
            app.open = Some(id.clone());
            app.body = plain_spans("Laden…");
            app.body_html = None;
            let Some(mail) = app.open_mail() else {
                return Task::none();
            };
            let mail_id = id.clone();
            let body = Task::perform(
                session.run(move |outlook| outlook.body(&mail_id)),
                move |body| Message::Body(id.clone(), body),
            );
            if mail.is_read {
                return body;
            }
            let (folder, mail) = (folder.clone(), mail.id.clone());
            let mail_id = mail.clone();
            let mark = Task::perform(
                session.run(move |outlook| outlook.mark_read(&mail_id)),
                move |done| Message::MarkedRead {
                    folder: folder.clone(),
                    mail: mail.clone(),
                    done,
                },
            );
            Task::batch([body, mark])
        }
        Message::Body(id, body) => {
            let (spans, original) = match body {
                Ok(MailBody {
                    html: true,
                    content,
                }) => (html::render(&content), Some(content)),
                Ok(MailBody { content, .. }) => (plain_spans(&content), None),
                Err(error) => (plain_spans(&format!("Fout: {error}")), None),
            };
            // A reply opened while the original was still loading gets its quote now.
            if let Some(compose) = &mut app.compose
                && compose
                    .answers
                    .as_ref()
                    .is_some_and(|(_, original)| *original == id)
            {
                compose.quote = html::plain(&spans);
            }
            if app.open.as_ref() == Some(&id) {
                app.body = spans;
                app.body_html = original;
            }
            Task::none()
        }
        Message::OpenLink(url) => {
            if let Err(error) = open_link(&url) {
                app.status = format!("Kon link niet openen: {error}");
            }
            Task::none()
        }
        Message::OpenInBrowser => {
            if let Some(html) = &app.body_html
                && let Err(error) = open_html(html)
            {
                app.status = format!("Kon niet openen in browser: {error}");
            }
            Task::none()
        }
        Message::MarkedRead {
            folder,
            mail,
            done: Ok(()),
        } => {
            if let Some(mail) = app.mails.iter_mut().find(|known| known.id == mail) {
                mail.is_read = true;
            }
            if let Some(folder) = app.folders.iter_mut().find(|known| known.id == folder) {
                folder.unread_item_count = folder.unread_item_count.saturating_sub(1);
            }
            Task::none()
        }
        Message::NewMail => {
            app.compose.get_or_insert_with(|| Compose {
                answers: None,
                quote_header: String::new(),
                quote: String::new(),
                to: String::new(),
                subject: String::new(),
                body: text_editor::Content::new(),
                sending: false,
            });
            Task::none()
        }
        Message::Respond(how) => {
            if let Some(mail) = app.open_mail() {
                let (to, prefix) = match how {
                    Respond::Reply => (mail.sender().to_owned(), "RE"),
                    Respond::ReplyAll => {
                        (format!("{} en alle andere ontvangers", mail.sender()), "RE")
                    }
                    Respond::Forward => (String::new(), "FW"),
                };
                app.compose = Some(Compose {
                    answers: Some((how, mail.id.clone())),
                    quote_header: format!("Van: {} · {}", mail.sender(), mail.received()),
                    quote: html::plain(&app.body),
                    to,
                    subject: format!("{prefix}: {}", mail.subject()),
                    body: text_editor::Content::new(),
                    sending: false,
                });
            }
            Task::none()
        }
        Message::EditTo(to) => {
            if let Some(compose) = &mut app.compose {
                compose.to = to;
            }
            Task::none()
        }
        Message::EditSubject(subject) => {
            if let Some(compose) = &mut app.compose {
                compose.subject = subject;
            }
            Task::none()
        }
        Message::EditBody(action) => {
            if let Some(compose) = &mut app.compose {
                compose.body.perform(action);
            }
            Task::none()
        }
        Message::Send => {
            let (Some(session), Some(compose)) = (&app.session, &mut app.compose) else {
                return Task::none();
            };
            let text = compose.body.text();
            type Job = Box<dyn FnOnce(&mut Outlook) -> browser::Result<()> + Send>;
            let answers = compose.answers.clone();
            // Reply and reply-all go to the original's people; the rest needs typed recipients.
            let to = match answers {
                Some((Respond::Reply | Respond::ReplyAll, _)) => Vec::new(),
                _ => match outlook::parse_recipients(&compose.to) {
                    Ok(to) => to,
                    Err(error) => {
                        app.status = format!("Niet verzonden: {error}");
                        return Task::none();
                    }
                },
            };
            let subject = compose.subject.clone();
            let job: Job = Box::new(move |outlook| match answers {
                Some((Respond::Reply, id)) => outlook.reply(&id, &text, false),
                Some((Respond::ReplyAll, id)) => outlook.reply(&id, &text, true),
                Some((Respond::Forward, id)) => outlook.forward(&id, &to, &text),
                None => outlook.send(&to, &subject, &text),
            });
            let job = session.run(job);
            compose.sending = true;
            app.status = "Versturen…".into();
            Task::perform(job, Message::Sent)
        }
        Message::Sent(Ok(())) => {
            app.compose = None;
            app.status = "Verzonden".into();
            Task::none()
        }
        Message::Sent(Err(error)) => {
            // Keep the draft so nothing typed is lost.
            if let Some(compose) = &mut app.compose {
                compose.sending = false;
            }
            app.status = format!("Niet verzonden: {error}");
            Task::none()
        }
        Message::Discard => {
            app.compose = None;
            Task::none()
        }
        Message::MarkedRead {
            done: Err(error), ..
        } => {
            app.status = format!("Kon niet als gelezen markeren: {error}");
            Task::none()
        }
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let bold = Font {
        weight: font::Weight::Bold,
        ..Font::DEFAULT
    };
    let selected = |yes: bool| if yes { button::primary } else { button::text };

    let folders = column(app.folders.iter().map(|folder| {
        let label = match folder.unread_item_count {
            0 => text(&folder.display_name),
            unread => text(format!("{} ({unread})", folder.display_name)).font(bold),
        };
        button(label)
            .width(Length::Fill)
            .style(selected(app.folder.as_ref() == Some(&folder.id)))
            .on_press(Message::SelectFolder(folder.id.clone()))
            .into()
    }))
    .spacing(2);

    let mails = column(app.mails.iter().map(|mail| {
        let font = if mail.is_read { Font::DEFAULT } else { bold };
        button(column![
            text(mail.sender()).font(font),
            text(mail.subject()).size(13),
            text(mail.received()).size(11),
        ])
        .width(Length::Fill)
        .style(selected(app.open.as_ref() == Some(&mail.id)))
        .on_press(Message::Open(mail.id.clone()))
        .into()
    }))
    .spacing(2);

    let reading: Element<'_, Message> = match (&app.compose, app.open_mail()) {
        (Some(compose), _) => compose_view(compose),
        (None, Some(mail)) => column![
            row![
                text(mail.subject()).size(20).font(bold).width(Length::Fill),
                button("Openen in browser")
                    .style(button::secondary)
                    .on_press_maybe(app.body_html.as_ref().map(|_| Message::OpenInBrowser)),
                button("Beantwoorden").on_press(Message::Respond(Respond::Reply)),
                button("Allen beantwoorden").on_press(Message::Respond(Respond::ReplyAll)),
                button("Doorsturen").on_press(Message::Respond(Respond::Forward)),
            ]
            .spacing(8),
            text(format!("{} · {}", mail.sender(), mail.received())).size(12),
            rule::horizontal(1),
            scrollable(body_view(&app.body)).height(Length::Fill),
        ]
        .spacing(8)
        .into(),
        (None, None) => text("Kies een bericht").into(),
    };

    column![
        row![
            button("Nieuw bericht").on_press(Message::NewMail),
            text(&app.status).size(12),
        ]
        .spacing(12)
        .align_y(iced::Alignment::Center),
        row![
            scrollable(folders).width(200),
            scrollable(mails).width(340),
            container(reading).padding(12).width(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill),
    ]
    .padding(8)
    .spacing(8)
    .into()
}

fn plain_spans(text: &str) -> Vec<html::Span> {
    vec![html::Span {
        text: text.to_owned(),
        ..html::Span::default()
    }]
}

fn body_view(spans: &[html::Span]) -> Element<'_, Message> {
    let spans: Vec<_> = spans
        .iter()
        .map(|part| {
            let font = Font {
                weight: if part.bold {
                    font::Weight::Bold
                } else {
                    font::Weight::Normal
                },
                style: if part.italic {
                    font::Style::Italic
                } else {
                    font::Style::Normal
                },
                ..Font::DEFAULT
            };
            span(part.text.as_str())
                .font(font)
                .size(if part.heading { 20 } else { 15 })
                .underline(part.link.is_some())
                .link_maybe(part.link.clone())
        })
        .collect();
    rich_text(spans).on_link_click(Message::OpenLink).into()
}

/// Opens an http(s) or mailto link in the user's own browser or mail handler.
fn open_link(url: &str) -> std::io::Result<()> {
    if !html::is_safe_link(url) {
        return Err(std::io::Error::other(
            "alleen http-, https- en mailto-links",
        ));
    }
    open_externally(std::ffi::OsStr::new(url))
}

/// Writes the mail's HTML to a private file and opens it in the default browser.
/// Scripts stay off; remote images do load there, as in Outlook Web.
fn open_html(html: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("rustymail");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("mail-{stamp}.html"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(
        b"<!DOCTYPE html><meta charset=\"utf-8\">\
          <meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'\">",
    )?;
    file.write_all(html.as_bytes())?;
    open_externally(path.as_os_str())
}

fn open_externally(target: &std::ffi::OsStr) -> std::io::Result<()> {
    let mut child = std::process::Command::new("xdg-open")
        .arg(target)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait()); // reap it so no zombie stays behind
    Ok(())
}

fn compose_view(compose: &Compose) -> Element<'_, Message> {
    let editable = !compose.sending;
    let how = compose.answers.as_ref().map(|(how, _)| *how);
    let to_input = text_input("Aan (meerdere met ; of ,)", &compose.to)
        .on_input_maybe(editable.then_some(Message::EditTo));
    let header: Element<'_, Message> = if how == Some(Respond::Forward) {
        column![text(&compose.subject).size(20), to_input]
            .spacing(6)
            .into()
    } else if how.is_some() {
        column![
            text(&compose.subject).size(20),
            text(format!("Aan: {}", compose.to)).size(12),
        ]
        .spacing(4)
        .into()
    } else {
        column![
            to_input,
            text_input("Onderwerp", &compose.subject)
                .on_input_maybe(editable.then_some(Message::EditSubject)),
        ]
        .spacing(6)
        .into()
    };
    let quote: Element<'_, Message> = if how.is_some() {
        column![
            rule::horizontal(1),
            text(&compose.quote_header).size(12),
            scrollable(text(&compose.quote).size(13)).height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::FillPortion(1))
        .into()
    } else {
        column![].into()
    };
    column![
        header,
        text_editor(&compose.body)
            .placeholder("Typ je bericht…")
            .on_action(Message::EditBody)
            .height(Length::FillPortion(2)),
        row![
            button(if compose.sending {
                "Versturen…"
            } else {
                "Versturen"
            })
            .on_press_maybe(editable.then_some(Message::Send)),
            button("Weggooien")
                .style(button::secondary)
                .on_press_maybe(editable.then_some(Message::Discard)),
        ]
        .spacing(8),
        quote,
    ]
    .spacing(8)
    .into()
}

fn subscription(app: &App) -> Subscription<Message> {
    match app.session {
        Some(_) => iced::time::every(REFRESH_EVERY).map(|_| Message::Tick),
        None => Subscription::none(),
    }
}

fn main() -> iced::Result {
    iced::application(boot, update, view)
        .subscription(subscription)
        .title("RustyMail")
        .window_size((1100.0, 700.0))
        .run()
}
