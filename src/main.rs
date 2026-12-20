mod browser;
mod outlook;

use std::sync::{Arc, Mutex};

use iced::widget::{button, column, container, row, rule, scrollable, text};
use iced::{Element, Font, Length, Task, font};

use outlook::{Mail, Outlook};

const INBOX_SIZE: usize = 50;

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
            let mut outlook = session.lock().map_err(|_| "the Outlook session crashed".to_owned())?;
            job(&mut outlook).map_err(|error| error.to_string())
        })
    }
}

fn background<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> impl Future<Output = T> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(job());
    });
    async move { receiver.await.expect("worker thread ended without an answer") }
}

#[derive(Default)]
struct App {
    session: Option<Session>,
    status: String,
    mails: Vec<Mail>,
    open: Option<usize>,
    body: String,
}

#[derive(Debug, Clone)]
enum Message {
    Connected(Result<Session, String>),
    Inbox(Result<Vec<Mail>, String>),
    Open(usize),
    Body(usize, Result<String, String>),
}

fn boot() -> (App, Task<Message>) {
    let app = App {
        status: "Browser starten… log in op Outlook als daarom gevraagd wordt.".into(),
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
            app.status = "Inbox laden…".into();
            let inbox = session.run(|outlook| outlook.inbox(INBOX_SIZE));
            app.session = Some(session);
            Task::perform(inbox, Message::Inbox)
        }
        Message::Connected(Err(error)) | Message::Inbox(Err(error)) => {
            app.status = format!("Fout: {error}");
            Task::none()
        }
        Message::Inbox(Ok(mails)) => {
            app.status = format!("{} berichten", mails.len());
            app.mails = mails;
            Task::none()
        }
        Message::Open(index) => {
            let (Some(session), Some(mail)) = (&app.session, app.mails.get(index)) else {
                return Task::none();
            };
            app.open = Some(index);
            app.body = "Laden…".into();
            let id = mail.id.clone();
            Task::perform(session.run(move |outlook| outlook.body(&id)), move |body| {
                Message::Body(index, body)
            })
        }
        Message::Body(index, body) => {
            // A body for a message the user already left is dropped.
            if app.open == Some(index) {
                app.body = body.unwrap_or_else(|error| format!("Fout: {error}"));
            }
            Task::none()
        }
    }
}

fn view(app: &App) -> Element<'_, Message> {
    let bold = Font { weight: font::Weight::Bold, ..Font::DEFAULT };
    let list = column(app.mails.iter().enumerate().map(|(index, mail)| {
        let font = if mail.is_read { Font::DEFAULT } else { bold };
        let style = if app.open == Some(index) { button::primary } else { button::text };
        button(column![
            text(mail.sender()).font(font),
            text(mail.subject()).size(13),
            text(mail.received()).size(11),
        ])
        .width(Length::Fill)
        .style(style)
        .on_press(Message::Open(index))
        .into()
    }))
    .spacing(2);

    let reading: Element<'_, Message> = match app.open.and_then(|index| app.mails.get(index)) {
        Some(mail) => column![
            text(mail.subject()).size(20).font(bold),
            text(format!("{} · {}", mail.sender(), mail.received())).size(12),
            rule::horizontal(1),
            scrollable(text(&app.body)).height(Length::Fill),
        ]
        .spacing(8)
        .into(),
        None => text("Kies een bericht").into(),
    };

    column![
        text(&app.status).size(12),
        row![
            scrollable(list).width(360),
            container(reading).padding(12).width(Length::Fill),
        ]
        .height(Length::Fill),
    ]
    .padding(8)
    .spacing(8)
    .into()
}

fn main() -> iced::Result {
    iced::application(boot, update, view)
        .title("RustyMail")
        .window_size((1100.0, 700.0))
        .run()
}
