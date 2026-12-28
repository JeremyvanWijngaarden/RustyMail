mod browser;
mod cache;
mod calendar;
mod compose;
mod contacts;
mod html;
mod input;
mod mail;
mod notify;
mod outlook;
mod picker;
mod settings;
mod style;
mod task;
mod ui;
mod update;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use std::borrow::Cow;

use rust_i18n::t;

use task::{Effect, Task};

// Every text the user sees lives in locales/<language>.yml; English fills in what a language lacks.
rust_i18n::i18n!("locales", fallback = "en");

use style::{Colors, icons};

use outlook::{Calendar, Event, EventDetail, Folder, Mail, MailBody, Outlook};

const FOLDER_SIZE: usize = 50;
/// Pixels from the list's end at which scrolling fetches the next page.
const LOAD_MORE_WITHIN: f32 = 600.0;
/// shortcut: longer PDFs show only their first pages; render on scroll if that bites.
const PDF_PAGES: usize = 50;
const UPDATE_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);
const SEARCH_FIELD: &str = "search";
/// shortcut: polls; Outlook Web's own push channel would be instant but is undocumented.
const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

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
    let (sender, receiver) = futures::channel::oneshot::channel();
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

/// What the rail shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum View {
    #[default]
    Mail,
    Calendar,
    Contacts,
}

/// Which address line of a compose.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Field {
    To,
    Cc,
    Bcc,
    /// The attendees of a new event.
    Attendees,
}

/// An address line: finished addresses as chips, and what is still being typed.
#[derive(Default)]
struct Recipients {
    chips: Vec<String>,
    typing: String,
    /// People matching `typing`, from the directory and the user's contacts.
    suggestions: Vec<outlook::Contact>,
    /// The suggested address that Up and Down point at and Enter picks.
    highlight: usize,
}

impl Recipients {
    /// Turns what is typed into chips; an invalid address stays typed.
    fn commit(&mut self) -> Result<(), String> {
        if !self.typing.trim().is_empty() {
            self.chips.extend(outlook::parse_recipients(&self.typing)?);
            self.typing.clear();
        }
        self.suggestions.clear();
        Ok(())
    }

    /// The suggested addresses in menu order: per person each of their addresses.
    fn options(&self) -> impl Iterator<Item = (&outlook::Contact, &String)> {
        self.suggestions
            .iter()
            .flat_map(|person| person.emails.iter().map(move |address| (person, address)))
    }

    /// Every address, the typed one too, so nobody has to press Enter before sending.
    fn all(&self) -> Result<Vec<String>, String> {
        let mut all = self.chips.clone();
        if !self.typing.trim().is_empty() {
            all.extend(outlook::parse_recipients(&self.typing)?);
        }
        Ok(all)
    }
}

/// A new mail, or an answer when `answers` holds how and the id of the original.
struct Compose {
    answers: Option<(Respond, String)>,
    /// For a reply: who wrote the original and when, and its text, shown under the editor.
    quote_header: String,
    quote: String,
    /// For a reply: who it goes to, as Outlook picks them.
    to_label: String,
    to: Recipients,
    cc: Recipients,
    bcc: Recipients,
    /// The Cc and Bcc lines are open.
    copies: bool,
    subject: String,
    body: String,
    /// Files to send along.
    files: Vec<outlook::Upload>,
    sending: bool,
}

/// shortcut: files travel inside the JSON request, so one mail takes this much; switch to
/// Outlook's upload sessions when bigger files must go.
const MAX_ATTACHED: u64 = 25_000_000;

impl Compose {
    fn new(answers: Option<(Respond, String)>, to_label: String, subject: String) -> Self {
        Compose {
            answers,
            quote_header: String::new(),
            quote: String::new(),
            to_label,
            to: Recipients::default(),
            cc: Recipients::default(),
            bcc: Recipients::default(),
            copies: false,
            subject,
            body: String::new(),
            files: Vec::new(),
            sending: false,
        }
    }
}

/// The banner under the header about installing or updating RustyMail.
#[derive(Default)]
enum Offer {
    #[default]
    Nothing,
    Install,
    Installing,
    Update(update::Update),
    Downloading(String),
    /// Installed or updated: the new copy runs after a restart.
    Restart(String),
}

#[derive(Default)]
struct App {
    offer: Offer,
    /// Decides whether this copy offers to install itself or checks for updates.
    place: update::Place,
    /// Follows the desktop's light or dark setting.
    dark: bool,
    /// Names on the To line of the open message.
    body_to: Vec<String>,
    /// What is typed in the search field.
    search: String,
    /// The query whose results the list shows; `None` shows the folder.
    searching: Option<String>,
    compose: Option<Compose>,
    /// A background refresh is under way; the next tick skips.
    refreshing: bool,
    session: Option<Session>,
    status: String,
    folders: Vec<Folder>,
    /// Folders whose subfolders are shown; all start collapsed.
    expanded: HashSet<String>,
    folder: Option<String>,
    mails: Vec<Mail>,
    /// The next page of the folder is being fetched.
    loading_more: bool,
    /// The folder has no messages beyond those in `mails`.
    all_loaded: bool,
    open: Option<String>,
    body: Vec<html::Span>,
    /// The original HTML of the open message, for "Openen in browser".
    body_html: Option<String>,
    /// The loaded images of `body`, by span index.
    images: HashMap<usize, Arc<gpui::Image>>,
    /// The user asked to load this mail's external images.
    show_images: bool,
    /// The address being typed under the settings' shared mailboxes.
    shared_typing: String,
    /// The open message's attachments.
    attachments: Vec<outlook::Attachment>,
    /// A PDF attachment shown in place of the message body.
    pdf: Option<Pdf>,
    view: View,
    /// The user's own contacts, once the contacts view was opened.
    contacts: Vec<outlook::Contact>,
    contact_search: String,
    /// Directory matches for `contact_search`.
    directory: Vec<outlook::Contact>,
    /// The contact shown in the details pane.
    contact: Option<outlook::Contact>,
    /// The settings dialog is open over the app.
    settings: bool,
    settings_section: settings::Section,
    /// When the last refresh came back.
    synced: Option<chrono::DateTime<chrono::Local>>,
    /// The cache's size, measured when the settings open and after clearing it.
    cache_bytes: u64,
    prefs: settings::Settings,
    /// Arrival time of the newest inbox message already notified about; None until counted.
    seen: Option<String>,
    /// Notifications on the desktop: the mails each is about, its id there, what a click opens.
    notified: Vec<(Vec<String>, u32, notify::Clicked)>,
    /// The window has the keyboard focus: new mail in the inbox on screen needs no notification.
    focused: bool,
    /// The day the calendar is on; the grid shows it or its week.
    day: chrono::NaiveDate,
    range: calendar::Range,
    /// First day of the month the small calendar shows.
    month: chrono::NaiveDate,
    calendars: Vec<Calendar>,
    /// Indexes into `calendars` the user switched off.
    hidden_calendars: HashSet<usize>,
    /// (first day, days) that `events` holds, once asked for.
    loaded: Option<(chrono::NaiveDate, u64)>,
    events: Vec<Event>,
    event: Option<String>,
    event_detail: Option<(String, EventDetail)>,
    /// The event whose delete button was pressed once; the second press deletes it.
    deleting: Option<String>,
    /// A new event being filled in.
    draft: Option<calendar::Draft>,
    /// A slot being dragged out in the grid.
    drag: Option<calendar::Drag>,
    /// The day and height in the grid under the pointer, where a drag starts.
    hover: Option<(chrono::NaiveDate, f32)>,
    /// The folders to move the open mail to are showing.
    move_menu: bool,
    /// An event being moved or resized.
    moving: Option<calendar::Move>,
    /// The event under the pointer, which shows its resize bars.
    hovered_event: Option<String>,
    /// Alt is down: a dropped event is copied instead of moved.
    alt_held: bool,
}

struct Pdf {
    /// The message it belongs to; the viewer closes when another one opens.
    mail: String,
    attachment: String,
    name: String,
    file: std::path::PathBuf,
    pages: Vec<std::path::PathBuf>,
}

impl App {
    fn colors(&self) -> Colors {
        if self.prefs.theme.dark(self.dark) {
            style::DARK
        } else {
            style::LIGHT
        }
    }

    /// The chips a recipient field edits: the open mail's, or the new event's attendees.
    fn recipients(&mut self, field: Field) -> Option<&mut Recipients> {
        match field {
            Field::Attendees => self.draft.as_mut().map(|draft| &mut draft.attendees),
            Field::To => self.compose.as_mut().map(|compose| &mut compose.to),
            Field::Cc => self.compose.as_mut().map(|compose| &mut compose.cc),
            Field::Bcc => self.compose.as_mut().map(|compose| &mut compose.bcc),
        }
    }

    fn open_event(&self) -> Option<&Event> {
        self.events
            .iter()
            .find(|event| Some(&event.id) == self.event.as_ref())
    }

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
    ThemeMode(bool),
    /// Our own title bar: the window has no decorations of the desktop.
    WindowMinimize,
    WindowToggleMaximize,
    WindowClose,
    Install,
    CheckUpdate,
    UpdateFound(Result<Option<update::Update>, String>),
    StartUpdate,
    /// Installing or updating finished; holds the banner text for the restart.
    Placed(Result<String, String>),
    Restart,
    Restarted(Result<(), String>),
    DismissOffer,
    SearchInput(String),
    Search,
    SearchResults(String, Result<Vec<Mail>, String>),
    ClearSearch,
    FocusSearch,
    Archive,
    Delete,
    /// Shows or hides the folders to move the open mail to.
    MoveMenu(bool),
    /// Moves the open mail to this folder.
    MoveTo(String),
    ToggleFlag,
    /// Marks the open mail unread, or read again.
    ToggleRead,
    /// A message left its folder (archived or deleted); `done` names what happened.
    Moved {
        mail: String,
        folder: Option<String>,
        was_unread: bool,
        done: Result<String, String>,
    },
    Flagged {
        mail: String,
        flagged: bool,
        done: Result<(), String>,
    },
    Folders(Result<Vec<Folder>, String>),
    SelectFolder(String),
    ToggleFolder(String),
    Mails(String, Result<Vec<Mail>, String>),
    /// The list was scrolled; true when its end is close.
    ListScrolled(bool),
    /// A further page of a folder, fetched after skipping the given number of messages.
    MoreMails(String, usize, Result<Vec<Mail>, String>),
    Open(String),
    /// Fetches the open mail's external images.
    LoadImages,
    /// The bytes of the open mail's image at a span index.
    Image(String, usize, Result<Vec<u8>, String>),
    /// Up or Down: open the mail above (-1) or below (1) the open one.
    Step(isize),
    Body(String, Result<MailBody, String>),
    OpenLink(String),
    Tick,
    /// Folders, the open folder's first page, the inbox mail received since `seen`, and which
    /// mails of the notifications on screen are still unread.
    Refreshed(String, Result<Refresh, String>),
    /// A notification is up, with this id when the desktop took it.
    Notified(Vec<String>, notify::Clicked, Option<u32>),
    Notification(notify::Event),
    Focused(bool),
    SetNotifications(bool),
    SetLoadImages(bool),
    SharedTyping(String),
    AddShared,
    RemoveShared(String),
    OpenInBrowser,
    /// Downloads an attachment of the open message, then opens it or saves it in Downloads.
    Attachment {
        id: String,
        save: bool,
    },
    AttachmentDone(Result<String, String>),
    /// Asks which files to send along with the compose.
    Attach,
    /// Files dragged onto the compose.
    Dropped(Vec<std::path::PathBuf>),
    Attached(Result<Vec<outlook::Upload>, String>),
    RemoveFile(usize),
    PdfRendered {
        mail: String,
        attachment: String,
        name: String,
        /// `None`: pdftoppm is missing, so the PDF opened in the default app instead.
        rendered: Result<Option<(std::path::PathBuf, Vec<std::path::PathBuf>)>, String>,
    },
    ClosePdf,
    OpenPdfExternally,
    MarkedRead {
        folder: String,
        mail: String,
        read: bool,
        done: Result<(), String>,
    },
    NewMail,
    Respond(Respond),
    RecipientInput(Field, String),
    CommitRecipient(Field),
    RemoveRecipient(Field, usize),
    ShowCopies,
    EditSubject(String),
    EditBody(String),
    Send,
    Sent(Result<(), String>),
    Discard,
    /// The rail: `true` for the calendar, `false` for mail.
    Show(View),
    Contacts(Result<Vec<outlook::Contact>, String>),
    ContactSearch(String),
    /// Directory matches for a contact search.
    Directory(String, Result<Vec<outlook::Contact>, String>),
    PickContact(outlook::Contact),
    /// A new mail to this address.
    MailTo(String),
    /// People matching what was typed in an address line.
    Suggestions(Field, String, Result<Vec<outlook::Contact>, String>),
    PickSuggestion(Field, String),
    DismissSuggestions(Field),
    ToggleSettings,
    SettingsSection(settings::Section),
    SetTheme(settings::Theme),
    OpenProject,
    /// Swallows a click, such as one on the settings dialog that must not reach its backdrop.
    Noop,
    ClearCache,
    Calendars(Result<Vec<Calendar>, String>),
    /// Puts the calendar on this day, and its week.
    GoTo(chrono::NaiveDate),
    ShowMonth(chrono::NaiveDate),
    ShowRange(calendar::Range),
    ToggleCalendar(usize),
    /// Shows one day in the day view, from the month.
    OpenDay(chrono::NaiveDate),
    Events(chrono::NaiveDate, Result<Vec<Event>, String>),
    /// Opens the form on the open event.
    EditEvent,
    /// Asks to confirm, or deletes the open event once confirmed.
    DeleteEvent,
    CancelDelete,
    EventDeleted {
        event: String,
        done: Result<(), String>,
    },
    /// Opens the new-event form at the next hour.
    NewEvent,
    GridHover(chrono::NaiveDate, f32),
    /// The pointer went down on an event or one of its resize bars.
    MoveStart(String, calendar::Part),
    HoverEvent(Option<String>),
    AltHeld(bool),
    EventMoved(Result<(), String>),
    GridPress,
    GridRelease,
    Draft(calendar::Edit),
    SaveDraft,
    DiscardDraft,
    /// The new event is saved; `true` when invitations went out.
    DraftSaved(Result<bool, String>),
    OpenEvent(String),
    EventDetail(String, Result<EventDetail, String>),
    /// Answers the open invitation: `accept`, `tentativelyaccept` or `decline`.
    Answer(&'static str),
    Answered {
        event: String,
        action: &'static str,
        done: Result<(), String>,
    },
}

type Refresh = (Vec<Folder>, Vec<Mail>, Vec<Mail>, Vec<String>);

fn boot() -> (App, Task<Message>) {
    let place = update::place();
    let folders = cache::folders();
    let folder = folders.first().map(|folder| folder.id.clone());
    let app = App {
        prefs: settings::load(),
        seen: cache::seen(),
        focused: true,
        mails: folder.as_deref().map(cache::mails).unwrap_or_default(),
        folders,
        folder,
        place,
        offer: match place {
            update::Place::Loose => Offer::Install,
            _ => Offer::Nothing,
        },
        status: t!("status.connecting").into(),
        day: chrono::Local::now().date_naive(),
        month: outlook::first_of_month(chrono::Local::now().date_naive()),
        ..App::default()
    };
    let connect = background(|| {
        Outlook::connect()
            .map(|outlook| Session(Arc::new(Mutex::new(outlook))))
            .map_err(|error| error.to_string())
    });
    (
        app,
        Task::batch([
            Task::perform(connect, Message::Connected),
            match place {
                update::Place::Installed => Task::done(Message::CheckUpdate),
                _ => Task::none(),
            },
        ]),
    )
}

fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Connected(Ok(session)) => {
            app.status = t!("status.loading_folders").into();
            app.session = Some(session);
            load_folders(app)
        }
        Message::Install => {
            app.offer = Offer::Installing;
            Task::perform(background(update::install), |done| {
                Message::Placed(done.map(|()| t!("offer.installed").into()))
            })
        }
        Message::CheckUpdate => Task::perform(background(update::check), Message::UpdateFound),
        Message::UpdateFound(found) => {
            // A failed check stays quiet: no network or no release yet; the next check retries.
            if let (Ok(Some(found)), Offer::Nothing) = (found, &app.offer) {
                app.offer = Offer::Update(found);
            }
            Task::none()
        }
        Message::StartUpdate => {
            let Offer::Update(found) = std::mem::take(&mut app.offer) else {
                return Task::none();
            };
            app.offer = Offer::Downloading(found.version.clone());
            Task::perform(
                background(move || {
                    update::download(&found)
                        .map(|()| t!("offer.ready", version = found.version).into())
                }),
                Message::Placed,
            )
        }
        Message::Placed(done) => {
            match done {
                Ok(text) => app.offer = Offer::Restart(text),
                Err(error) => {
                    app.offer = Offer::Nothing;
                    app.status = t!("status.failed", error = error).into();
                }
            }
            Task::none()
        }
        Message::Restart => {
            let session = app.session.take();
            Task::perform(
                background(move || {
                    // The new copy opens the same Chrome profile, so this one's Chrome closes first:
                    // dropping the last handle to the session closes it.
                    if let Some(Session(outlook)) = session {
                        for _ in 0..100 {
                            if Arc::strong_count(&outlook) == 1 {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        drop(outlook);
                    }
                    update::restart()
                }),
                Message::Restarted,
            )
        }
        Message::Restarted(done) => match done {
            Ok(()) => Task::effect(Effect::Quit),
            Err(error) => {
                app.status = t!("status.restart_failed", error = error).into();
                Task::none()
            }
        },
        Message::DismissOffer => {
            app.offer = Offer::Nothing;
            Task::none()
        }
        Message::WindowMinimize => Task::effect(Effect::Minimize),
        Message::WindowToggleMaximize => Task::effect(Effect::ToggleMaximize),
        Message::WindowClose => Task::effect(Effect::Close),
        Message::SearchInput(query) => {
            app.search = query;
            Task::none()
        }
        Message::Search => {
            let query = app.search.trim().to_owned();
            let Some(session) = &app.session else {
                return Task::none();
            };
            if query.is_empty() {
                return update(app, Message::ClearSearch);
            }
            app.view = View::Mail;
            app.status = t!("status.searching").into();
            app.searching = Some(query.clone());
            app.mails.clear();
            app.open = None;
            let term = query.clone();
            Task::perform(
                session.run(move |outlook| outlook.search(&term, FOLDER_SIZE)),
                move |found| Message::SearchResults(query.clone(), found),
            )
        }
        Message::SearchResults(query, found) => {
            if app.searching.as_ref() == Some(&query) {
                match found {
                    Ok(mails) => {
                        app.status = match mails.len() {
                            1 => "1 resultaat".into(),
                            count => format!("{count} resultaten"),
                        };
                        app.mails = mails;
                    }
                    Err(error) => app.status = t!("status.search_failed", error = error).into(),
                }
            }
            Task::none()
        }
        Message::ClearSearch => {
            if app.settings {
                app.settings = false;
                return Task::none();
            }
            // Esc closes open address suggestions first.
            if let Some(field) = suggesting(app) {
                return update(app, Message::DismissSuggestions(field));
            }
            // Esc closes a menu, a new event or a drag before it touches the search.
            if std::mem::take(&mut app.move_menu)
                || app.draft.take().is_some()
                || app.drag.take().is_some()
                || app.moving.take().is_some()
            {
                return Task::none();
            }
            app.search.clear();
            match (app.searching.take(), app.folder.clone()) {
                (Some(_), Some(folder)) => update(app, Message::SelectFolder(folder)),
                _ => Task::none(),
            }
        }
        Message::FocusSearch => Task::effect(Effect::Focus(SEARCH_FIELD)),
        Message::MoveMenu(show) => {
            app.move_menu = show;
            Task::none()
        }
        Message::Archive | Message::Delete | Message::MoveTo(_) => {
            // The Delete key also arrives here, so ignore it while the mail view is hidden.
            if app.view != View::Mail || app.settings {
                return Task::none();
            }
            app.move_menu = false;
            let (Some(session), Some(mail)) = (&app.session, app.open_mail()) else {
                return Task::none();
            };
            let (destination, done) = match message {
                Message::Archive => ("archive".to_owned(), t!("status.archived")),
                Message::MoveTo(folder) => {
                    let name = app.folders.iter().find(|known| known.id == folder);
                    let name = name.map_or("", |known| known.display_name.as_str());
                    let done = t!("status.moved", folder = name).into_owned();
                    (folder, done.into())
                }
                _ => ("deleteditems".to_owned(), t!("status.deleted")),
            };
            let (id, folder, was_unread) = (
                mail.id.clone(),
                mail.parent_folder_id.clone().or_else(|| app.folder.clone()),
                !mail.is_read,
            );
            let mail_id = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.move_to(&mail_id, &destination)),
                move |result| Message::Moved {
                    mail: id.clone(),
                    folder: folder.clone(),
                    was_unread,
                    done: result.map(|()| done.to_string()),
                },
            )
        }
        Message::Moved {
            mail,
            folder,
            was_unread,
            done,
        } => {
            match done {
                Ok(done) => {
                    let index = app.mails.iter().position(|known| known.id == mail);
                    app.mails.retain(|known| known.id != mail);
                    let mut next = Task::none();
                    if app.open.as_ref() == Some(&mail) {
                        app.open = None;
                        // Open the mail that slid into its place, or the new last one.
                        if let Some(below) = index
                            .and_then(|i| app.mails.get(i).or(app.mails.last()))
                            .map(|below| below.id.clone())
                        {
                            next = update(app, Message::Open(below));
                        }
                    }
                    if was_unread
                        && let Some(folder) = app
                            .folders
                            .iter_mut()
                            .find(|known| Some(&known.id) == folder.as_ref())
                    {
                        folder.unread_item_count = folder.unread_item_count.saturating_sub(1);
                    }
                    app.status = done;
                    return next;
                }
                Err(error) => app.status = t!("status.failed", error = error).into(),
            }
            Task::none()
        }
        Message::ToggleRead => {
            let (Some(session), Some(mail)) = (&app.session, app.open_mail()) else {
                return Task::none();
            };
            let (id, read) = (mail.id.clone(), !mail.is_read);
            let folder = mail.parent_folder_id.clone().or_else(|| app.folder.clone());
            let folder = folder.unwrap_or_default();
            let mail_id = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.set_read(&mail_id, read)),
                move |done| Message::MarkedRead {
                    folder: folder.clone(),
                    mail: id.clone(),
                    read,
                    done,
                },
            )
        }
        Message::ToggleFlag => {
            let (Some(session), Some(mail)) = (&app.session, app.open_mail()) else {
                return Task::none();
            };
            let (id, flagged) = (mail.id.clone(), !mail.flagged());
            let mail_id = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.set_flag(&mail_id, flagged)),
                move |done| Message::Flagged {
                    mail: id.clone(),
                    flagged,
                    done,
                },
            )
        }
        Message::Flagged {
            mail,
            flagged,
            done,
        } => {
            match done {
                Ok(()) => {
                    if let Some(mail) = app.mails.iter_mut().find(|known| known.id == mail) {
                        mail.set_flagged(flagged);
                    }
                }
                Err(error) => app.status = t!("status.flag_failed", error = error).into(),
            }
            Task::none()
        }
        Message::ThemeMode(mode) => {
            app.dark = mode;
            Task::none()
        }
        Message::Connected(Err(error)) | Message::Folders(Err(error)) => {
            app.status = t!("status.error", error = error).into();
            Task::none()
        }
        Message::Folders(Ok(folders)) => {
            cache::save_folders(&folders);
            // A folder picked from the cache while connecting stays picked, if it still exists.
            let pick = app
                .folder
                .clone()
                .filter(|id| folders.iter().any(|folder| &folder.id == id))
                .or_else(|| folders.first().map(|folder| folder.id.clone()));
            app.folders = folders;
            pick.map_or_else(Task::none, |id| update(app, Message::SelectFolder(id)))
        }
        Message::ToggleFolder(id) => {
            if !app.expanded.remove(&id) {
                app.expanded.insert(id);
            }
            Task::none()
        }
        Message::SelectFolder(id) => {
            app.folder = Some(id.clone());
            app.searching = None;
            app.search.clear();
            app.mails = cache::mails(&id);
            app.loading_more = false;
            app.all_loaded = false;
            app.open = None;
            // Before the connection only the cache shows; Folders selects it again once connected.
            let Some(session) = &app.session else {
                return Task::none();
            };
            app.status = t!("status.loading_messages").into();
            let folder = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.messages(&folder, 0, FOLDER_SIZE)),
                move |mails| Message::Mails(id.clone(), mails),
            )
        }
        Message::ListScrolled(near_end) => {
            let (true, Some(session), Some(folder), None, false, false) = (
                near_end,
                &app.session,
                &app.folder,
                &app.searching,
                app.loading_more,
                app.all_loaded,
            ) else {
                return Task::none();
            };
            app.loading_more = true;
            app.status = t!("status.loading_more").into();
            let (id, folder, skip) = (folder.clone(), folder.clone(), app.mails.len());
            Task::perform(
                session.run(move |outlook| outlook.messages(&id, skip, FOLDER_SIZE)),
                move |mails| Message::MoreMails(folder.clone(), skip, mails),
            )
        }
        Message::MoreMails(folder, skip, mails) => {
            // A folder switch since the request makes it stale; SelectFolder already reset the flags.
            if app.folder.as_ref() != Some(&folder) || !app.loading_more {
                return Task::none();
            }
            app.loading_more = false;
            match mails {
                Ok(mails) => {
                    app.all_loaded = mails.len() < FOLDER_SIZE;
                    // New mail shifts the offsets, so a page can repeat messages already shown.
                    let fresh: Vec<_> = mails
                        .into_iter()
                        .filter(|mail| !app.mails.iter().any(|known| known.id == mail.id))
                        .collect();
                    if fresh.is_empty() && !app.all_loaded && app.mails.len() == skip {
                        app.all_loaded = true; // nothing new at this offset: stop asking
                    }
                    app.mails.extend(fresh);
                    app.status = format!("{} berichten", app.mails.len());
                    cache::save_mails(&folder, &app.mails);
                }
                Err(error) => app.status = t!("status.error", error = error).into(),
            }
            Task::none()
        }
        Message::Tick => {
            let (Some(session), Some(folder), false) = (&app.session, &app.folder, app.refreshing)
            else {
                return Task::none();
            };
            app.refreshing = true;
            let (id, folder) = (folder.clone(), folder.clone());
            let (inbox, seen) = (
                app.folders.first().map(|inbox| inbox.id.clone()),
                app.seen.clone(),
            );
            let shared = app.prefs.shared.clone();
            let watched: Vec<String> = app
                .notified
                .iter()
                .flat_map(|(mails, ..)| mails.clone())
                .collect();
            Task::perform(
                session.run(move |outlook| {
                    let arrived = match &inbox {
                        Some(inbox) => outlook.received_after(inbox, seen.as_deref())?,
                        None => Vec::new(),
                    };
                    let unread = outlook.unread_among(&watched);
                    Ok((
                        outlook.folders(&shared)?,
                        outlook.messages(&id, 0, FOLDER_SIZE)?,
                        arrived,
                        unread,
                    ))
                }),
                move |result| Message::Refreshed(folder.clone(), result),
            )
        }
        Message::Refreshed(folder, result) => {
            app.refreshing = false;
            let mut notify_task = Task::none();
            match result {
                Ok((folders, mails, arrived, unread)) => {
                    app.synced = Some(chrono::Local::now());
                    cache::save_folders(&folders);
                    app.folders = folders;
                    notify_task = Task::batch([
                        withdraw_read(app, |mail| !unread.iter().any(|id| id == mail)),
                        notify_new_mail(app, arrived),
                    ]);
                    // The user may have switched folders or be searching; then only the counts are new.
                    if app.folder.as_ref() == Some(&folder) && app.searching.is_none() {
                        let new = mails
                            .iter()
                            .filter(|mail| !app.mails.iter().any(|known| known.id == mail.id))
                            .count();
                        app.mails = keep_older_pages(mails, &app.mails);
                        cache::save_mails(&folder, &app.mails);
                        match new {
                            0 => {}
                            1 => app.status = t!("status.new_mail_one").into(),
                            new => app.status = t!("status.new_mail_many", count = new).into(),
                        }
                    }
                }
                Err(error) => app.status = t!("status.refresh_failed", error = error).into(),
            }
            notify_task
        }
        Message::Mails(folder, mails) => {
            if app.folder.as_ref() == Some(&folder) {
                match mails {
                    Ok(mails) => {
                        app.all_loaded = mails.len() < FOLDER_SIZE;
                        // The cached pages below the first stay, so scrolling goes on from them.
                        app.mails = keep_older_pages(mails, &app.mails);
                        app.status = format!("{} berichten", app.mails.len());
                        cache::save_mails(&folder, &app.mails);
                    }
                    Err(error) => app.status = t!("status.error", error = error).into(),
                }
            }
            Task::none()
        }
        Message::Open(id) => {
            let (Some(session), Some(folder)) = (&app.session, &app.folder) else {
                return Task::none();
            };
            app.open = Some(id.clone());
            app.move_menu = false;
            app.body = plain_spans(&t!("status.loading"));
            app.body_html = None;
            app.images.clear();
            app.show_images = false;
            app.body_to.clear();
            app.attachments.clear();
            app.pdf = None;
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
            // A search result may live in another folder than the one selected.
            let folder = mail
                .parent_folder_id
                .clone()
                .unwrap_or_else(|| folder.clone());
            let mail = mail.id.clone();
            let mail_id = mail.clone();
            let mark = Task::perform(
                session.run(move |outlook| outlook.set_read(&mail_id, true)),
                move |done| Message::MarkedRead {
                    folder: folder.clone(),
                    mail: mail.clone(),
                    read: true,
                    done,
                },
            );
            Task::batch([body, mark])
        }
        Message::Step(by) => {
            // With suggestions open, Up and Down walk those instead of the mail list.
            if let Some(field) = suggesting(app)
                && let Some(recipients) = app.recipients(field)
            {
                let last = recipients.options().count().saturating_sub(1);
                recipients.highlight = recipients.highlight.saturating_add_signed(by).min(last);
                return Task::none();
            }
            if app.view != View::Mail || app.settings || app.mails.is_empty() {
                return Task::none();
            }
            let index = match app
                .open
                .as_ref()
                .and_then(|open| app.mails.iter().position(|mail| &mail.id == open))
            {
                Some(i) => i.saturating_add_signed(by).min(app.mails.len() - 1),
                None => 0,
            };
            if app.open.as_ref() == Some(&app.mails[index].id) {
                return Task::none();
            }
            update(app, Message::Open(app.mails[index].id.clone()))
        }
        Message::Body(id, mut body) => {
            let attachments = body
                .as_mut()
                .map(|body| std::mem::take(&mut body.attachments))
                .unwrap_or_default();
            let (spans, original, to) = match body {
                Ok(MailBody {
                    html: true,
                    content,
                    to,
                    ..
                }) => (html::render(&content), Some(content), to),
                Ok(MailBody { content, to, .. }) => (plain_spans(&content), None, to),
                Err(error) => (
                    plain_spans(&t!("status.error", error = error)),
                    None,
                    Vec::new(),
                ),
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
                app.body_to = to;
                app.attachments = attachments;
                for (at, span) in app.body.iter().enumerate() {
                    if let Some(bytes) = span.image.as_deref().and_then(data_uri) {
                        app.images.insert(at, picture(bytes));
                    }
                }
                if app.prefs.load_images {
                    return fetch_images(app);
                }
            }
            Task::none()
        }
        Message::LoadImages => {
            app.show_images = true;
            fetch_images(app)
        }
        Message::Image(mail, at, bytes) => {
            if app.open.as_ref() == Some(&mail)
                && let Ok(bytes) = bytes
            {
                app.images.insert(at, picture(bytes));
            }
            Task::none()
        }
        Message::OpenLink(url) => {
            if let Err(error) = open_link(&url) {
                app.status = t!("status.link_failed", error = error).into();
            }
            Task::none()
        }
        Message::OpenInBrowser => {
            if let Some(html) = &app.body_html
                && let Err(error) = open_html(html)
            {
                app.status = t!("status.browser_failed", error = error).into();
            }
            Task::none()
        }
        Message::Attachment { id, save } => {
            let (Some(session), Some(mail), Some(attachment)) = (
                &app.session,
                app.open.clone(),
                app.attachments
                    .iter()
                    .find(|attachment| attachment.id == id),
            ) else {
                return Task::none();
            };
            let name = attachment.name.clone();
            app.status = format!("{name} downloaden…");
            if !save && name.to_lowercase().ends_with(".pdf") {
                let (attachment, download) = (id.clone(), mail.clone());
                let bytes = session.run(move |outlook| outlook.attachment_bytes(&download, &id));
                let file_name = name.clone();
                return Task::perform(
                    async move {
                        let bytes = bytes.await?;
                        background(move || {
                            render_pdf(&file_name, &bytes).map_err(|e| e.to_string())
                        })
                        .await
                    },
                    move |rendered| Message::PdfRendered {
                        mail: mail.clone(),
                        attachment: attachment.clone(),
                        name: name.clone(),
                        rendered,
                    },
                );
            }
            Task::perform(
                session.run(move |outlook| {
                    let bytes = outlook.attachment_bytes(&mail, &id)?;
                    Ok(if save {
                        let path = save_download(&name, &bytes)?;
                        t!("attachment.saved", path = path.display()).into()
                    } else {
                        open_file(&name, &bytes)?;
                        t!("attachment.opened", name = name).into()
                    })
                }),
                Message::AttachmentDone,
            )
        }
        Message::PdfRendered {
            mail,
            attachment,
            name,
            rendered,
        } => {
            match rendered {
                Ok(Some((file, pages))) if app.open.as_ref() == Some(&mail) => {
                    app.status = format!("{name}: {} pagina's", pages.len());
                    app.pdf = Some(Pdf {
                        mail,
                        attachment,
                        name,
                        file,
                        pages,
                    });
                }
                Ok(Some(_)) => {} // the user moved on to another message
                Ok(None) => app.status = t!("attachment.opened_no_pdf", name = name).into(),
                Err(error) => app.status = t!("attachment.failed", error = error).into(),
            }
            Task::none()
        }
        Message::ClosePdf => {
            app.pdf = None;
            Task::none()
        }
        Message::OpenPdfExternally => {
            if let Some(pdf) = &app.pdf
                && let Err(error) = open_externally(pdf.file.as_os_str())
            {
                app.status = t!("status.pdf_failed", error = error).into();
            }
            Task::none()
        }
        Message::AttachmentDone(result) => {
            app.status =
                result.unwrap_or_else(|error| t!("attachment.failed", error = error).into());
            Task::none()
        }
        Message::MarkedRead {
            folder,
            mail,
            read,
            done: Ok(()),
        } => {
            if let Some(mail) = app.mails.iter_mut().find(|known| known.id == mail) {
                mail.is_read = read;
            }
            if let Some(folder) = app.folders.iter_mut().find(|known| known.id == folder) {
                folder.unread_item_count = match read {
                    true => folder.unread_item_count.saturating_sub(1),
                    false => folder.unread_item_count + 1,
                };
            }
            if !read {
                return Task::none();
            }
            withdraw_read(app, |notified| notified == mail)
        }
        Message::NewMail => {
            app.compose
                .get_or_insert_with(|| Compose::new(None, String::new(), String::new()));
            Task::none()
        }
        Message::Respond(how) => {
            if let Some(mail) = app.open_mail() {
                let (to, prefix) = match how {
                    Respond::Reply => (mail.sender().into_owned(), "RE"),
                    Respond::ReplyAll => (
                        t!("compose.reply_all_to", sender = mail.sender()).into(),
                        "RE",
                    ),
                    Respond::Forward => (String::new(), "FW"),
                };
                app.compose = Some(Compose {
                    quote_header: match mail.received_at() {
                        Some(at) => t!(
                            "compose.quote_header",
                            date = outlook::long_time(&at, &t!("compose.at")),
                            sender = mail.sender()
                        )
                        .into(),
                        None => t!("compose.quote_header_undated", sender = mail.sender()).into(),
                    },
                    quote: html::plain(&app.body),
                    ..Compose::new(
                        Some((how, mail.id.clone())),
                        to,
                        format!("{prefix}: {}", mail.subject()),
                    )
                });
            }
            Task::none()
        }
        Message::RecipientInput(field, typed) => {
            let Some(recipients) = app.recipients(field) else {
                return Task::none();
            };
            // A comma or semicolon finishes an address, as Enter does.
            match typed.strip_suffix([',', ';']) {
                // Taken as typed: unlike Enter, it never picks a suggestion.
                Some(done) => {
                    recipients.typing = done.to_owned();
                    if let Err(error) = recipients.commit() {
                        app.status = error;
                    }
                    Task::none()
                }
                None => {
                    recipients.typing = typed.clone();
                    recipients.suggestions.clear();
                    let query = typed.trim().to_owned();
                    people_search(app, query, move |query, found| {
                        Message::Suggestions(field, query, found)
                    })
                }
            }
        }
        Message::CommitRecipient(field) => {
            let picked = app.recipients(field).and_then(|recipients| {
                let highlight = recipients.highlight;
                recipients
                    .options()
                    .nth(highlight)
                    .filter(|_| !recipients.typing.trim().is_empty())
                    .map(|(_, address)| address.clone())
            });
            if let Some(address) = picked {
                return update(app, Message::PickSuggestion(field, address));
            }
            if let Some(recipients) = app.recipients(field)
                && let Err(error) = recipients.commit()
            {
                app.status = error;
            }
            Task::none()
        }
        Message::RemoveRecipient(field, index) => {
            if let Some(recipients) = app.recipients(field)
                && index < recipients.chips.len()
            {
                recipients.chips.remove(index);
            }
            Task::none()
        }
        Message::ShowCopies => {
            if let Some(compose) = &mut app.compose {
                compose.copies = true;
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
                compose.body = action;
            }
            Task::none()
        }
        message @ (Message::Attach | Message::Dropped(_)) => {
            let Some(compose) = &app.compose else {
                return Task::none();
            };
            let mut room = MAX_ATTACHED.saturating_sub(
                compose
                    .files
                    .iter()
                    .map(|file| file.bytes.len() as u64)
                    .sum(),
            );
            Task::perform(
                async move {
                    let paths = match message {
                        Message::Dropped(paths) => paths,
                        _ => picker::files(t!("compose.attach").into()).await?,
                    };
                    background(move || {
                        let mut files = Vec::new();
                        for path in paths {
                            let failed = |error| format!("{}: {error}", path.display());
                            // Check the size before reading: a huge file must not fill memory.
                            let size = std::fs::metadata(&path).map_err(failed)?.len();
                            if size > room {
                                return Err(t!("error.attachments_too_big").into());
                            }
                            room -= size;
                            files.push(outlook::Upload {
                                name: path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                                bytes: std::fs::read(&path).map_err(failed)?,
                            });
                        }
                        Ok(files)
                    })
                    .await
                },
                Message::Attached,
            )
        }
        Message::Attached(Ok(files)) => {
            if let Some(compose) = &mut app.compose {
                compose.files.extend(files);
            }
            Task::none()
        }
        Message::Attached(Err(error)) => {
            app.status = t!("attachment.failed", error = error).into();
            Task::none()
        }
        Message::RemoveFile(index) => {
            if let Some(compose) = &mut app.compose
                && index < compose.files.len()
            {
                compose.files.remove(index);
            }
            Task::none()
        }
        Message::Send => {
            let (Some(session), Some(compose)) = (&app.session, &mut app.compose) else {
                return Task::none();
            };
            let text = compose.body.clone();
            let files = compose.files.clone();
            type Job = Box<dyn FnOnce(&mut Outlook) -> browser::Result<()> + Send>;
            let answers = compose.answers.clone();
            // Reply and reply-all go to the original's people; the rest needs typed recipients.
            let replying = matches!(answers, Some((Respond::Reply | Respond::ReplyAll, _)));
            let addresses = || -> Result<_, String> {
                let to = compose.to.all()?;
                if to.is_empty() {
                    return Err(t!("error.no_recipient").into());
                }
                Ok((to, compose.cc.all()?, compose.bcc.all()?))
            };
            let (to, cc, bcc) = match replying {
                true => Default::default(),
                false => match addresses() {
                    Ok(addresses) => addresses,
                    Err(error) => {
                        app.status = t!("status.not_sent", error = error).into();
                        return Task::none();
                    }
                },
            };
            let subject = compose.subject.clone();
            let job: Job = Box::new(move |outlook| match answers {
                Some((Respond::Reply, id)) => outlook.reply(&id, &text, false, &files),
                Some((Respond::ReplyAll, id)) => outlook.reply(&id, &text, true, &files),
                Some((Respond::Forward, id)) => outlook.forward(&id, &to, &text, &files),
                None => outlook.send(&to, &cc, &bcc, &subject, &text, &files),
            });
            let job = session.run(job);
            compose.sending = true;
            app.status = t!("status.sending").into();
            Task::perform(job, Message::Sent)
        }
        Message::Sent(Ok(())) => {
            app.compose = None;
            app.status = t!("status.sent").into();
            Task::none()
        }
        Message::Sent(Err(error)) => {
            // Keep the draft so nothing typed is lost.
            if let Some(compose) = &mut app.compose {
                compose.sending = false;
            }
            app.status = t!("status.not_sent", error = error).into();
            Task::none()
        }
        Message::Discard => {
            app.compose = None;
            Task::none()
        }
        Message::MarkedRead {
            read,
            done: Err(error),
            ..
        } => {
            app.status = match read {
                true => t!("status.mark_read_failed", error = error),
                false => t!("status.mark_unread_failed", error = error),
            }
            .into();
            Task::none()
        }
        Message::Notified(_, _, None) => Task::none(),
        Message::Notified(mails, clicked, Some(id)) => {
            app.notified.push((mails, id, clicked));
            // As Rusty Teams: at most this many remembered; older ones stay in the history.
            if app.notified.len() > 200 {
                app.notified.remove(0);
            }
            Task::none()
        }
        Message::Notification(notify::Event::Closed(id)) => {
            app.notified.retain(|(_, known, _)| *known != id);
            Task::none()
        }
        Message::Notification(notify::Event::Clicked(id)) => {
            let Some(clicked) = app
                .notified
                .iter()
                .find(|(_, known, _)| *known == id)
                .map(|(.., clicked)| clicked.clone())
            else {
                return Task::none(); // another app's notification
            };
            let mut tasks = vec![Task::effect(Effect::Raise)];
            app.view = View::Mail;
            if let Some(inbox) = app.folders.first().map(|inbox| inbox.id.clone())
                && (app.folder.as_ref() != Some(&inbox) || app.searching.is_some())
            {
                tasks.push(update(app, Message::SelectFolder(inbox)));
            }
            if let notify::Clicked::Mail(id) = clicked {
                tasks.push(update(app, Message::Open(id)));
            }
            Task::batch(tasks)
        }
        Message::Focused(focused) => {
            app.focused = focused;
            Task::none()
        }
        Message::SetLoadImages(on) => {
            app.prefs.load_images = on;
            settings::save(&app.prefs);
            // The notice disappears, so the open mail gets its images now.
            if on && !app.show_images {
                return fetch_images(app);
            }
            Task::none()
        }
        Message::SharedTyping(typed) => {
            app.shared_typing = typed;
            Task::none()
        }
        Message::AddShared => {
            let address = app.shared_typing.trim().to_lowercase();
            // The separator of shared ids (see outlook::SHARED) can never be part of an address.
            if !address.contains('@')
                || address.contains('|')
                || address.contains(char::is_whitespace)
            {
                app.status = t!("settings.shared_invalid").into();
                return Task::none();
            }
            app.shared_typing.clear();
            if app.prefs.shared.contains(&address) {
                return Task::none();
            }
            app.prefs.shared.push(address);
            settings::save(&app.prefs);
            load_folders(app)
        }
        Message::RemoveShared(address) => {
            app.prefs.shared.retain(|known| *known != address);
            settings::save(&app.prefs);
            load_folders(app)
        }
        Message::SetNotifications(on) => {
            app.prefs.notifications = on;
            settings::save(&app.prefs);
            Task::none()
        }
        Message::ToggleSettings => {
            app.settings = !app.settings;
            if app.settings {
                app.cache_bytes = cache::size();
            }
            Task::none()
        }
        Message::SettingsSection(section) => {
            app.settings_section = section;
            Task::none()
        }
        Message::SetTheme(theme) => {
            app.prefs.theme = theme;
            settings::save(&app.prefs);
            Task::none()
        }
        Message::OpenProject => {
            if let Err(error) =
                open_externally("https://github.com/JeremyvanWijngaarden/RustyMail".as_ref())
            {
                app.status = t!("status.error", error = error).into();
            }
            Task::none()
        }
        Message::Noop => Task::none(),
        Message::ClearCache => {
            app.status = match cache::clear() {
                Ok(()) => t!("settings.cache_cleared").into(),
                Err(error) => t!("settings.cache_clear_failed", error = error).into(),
            };
            app.cache_bytes = cache::size();
            Task::none()
        }
        Message::Show(view) => {
            app.view = view;
            if view == View::Contacts && app.contacts.is_empty() {
                return app.session.as_ref().map_or_else(Task::none, |session| {
                    Task::perform(session.run(|outlook| outlook.contacts()), Message::Contacts)
                });
            }
            if view != View::Calendar {
                return Task::none();
            }
            let scroll = || Task::effect(Effect::ScrollTo(calendar::GRID, calendar::OPENS_AT));
            let Some(session) = &app.session else {
                return scroll();
            };
            if app.calendars.is_empty() {
                app.status = t!("status.loading_calendar").into();
                let calendars = session.run(|outlook| outlook.calendars());
                return Task::batch([scroll(), Task::perform(calendars, Message::Calendars)]);
            }
            match app.loaded {
                None => Task::batch([scroll(), load_events(app)]),
                Some(_) => scroll(),
            }
        }
        Message::Contacts(found) => {
            match found {
                Ok(contacts) => app.contacts = contacts,
                Err(error) => app.status = t!("status.error", error = error).into(),
            }
            Task::none()
        }
        Message::ContactSearch(query) => {
            app.contact_search = query.clone();
            app.directory.clear();
            people_search(app, query, |query, found| Message::Directory(query, found))
        }
        Message::Directory(query, found) => {
            if query == app.contact_search {
                match found {
                    Ok(found) => app.directory = found,
                    Err(error) => app.status = t!("status.error", error = error).into(),
                }
            }
            Task::none()
        }
        Message::PickContact(contact) => {
            app.contact = Some(contact);
            Task::none()
        }
        Message::MailTo(address) => {
            app.view = View::Mail;
            let compose = app
                .compose
                .get_or_insert_with(|| Compose::new(None, String::new(), String::new()));
            if compose.answers.is_none() && !compose.to.chips.contains(&address) {
                compose.to.chips.push(address);
            }
            Task::none()
        }
        Message::Suggestions(field, query, found) => {
            if let Some(recipients) = app.recipients(field)
                && recipients.typing.trim() == query
            {
                // A failed search just shows nothing: typing the address still works.
                recipients.suggestions = found.unwrap_or_default();
                recipients.highlight = 0;
            }
            Task::none()
        }
        Message::DismissSuggestions(field) => {
            if let Some(recipients) = app.recipients(field) {
                recipients.suggestions.clear();
            }
            Task::none()
        }
        Message::PickSuggestion(field, address) => {
            if let Some(recipients) = app.recipients(field) {
                if !recipients.chips.contains(&address) {
                    recipients.chips.push(address);
                }
                recipients.typing.clear();
                recipients.suggestions.clear();
            }
            Task::none()
        }
        Message::Calendars(found) => match found {
            Ok(calendars) => {
                app.calendars = calendars;
                load_events(app)
            }
            Err(error) => {
                app.status = t!("status.error", error = error).into();
                Task::none()
            }
        },
        Message::GoTo(day) => {
            app.day = day;
            app.month = outlook::first_of_month(day);
            reload_if_needed(app)
        }
        Message::ShowMonth(month) => {
            app.month = month;
            Task::none()
        }
        Message::ShowRange(range) => {
            app.range = range;
            reload_if_needed(app)
        }
        Message::OpenDay(day) => {
            app.range = calendar::Range::Day;
            update(app, Message::GoTo(day))
        }
        Message::ToggleCalendar(index) => {
            if !app.hidden_calendars.remove(&index) {
                app.hidden_calendars.insert(index);
            }
            Task::none()
        }
        Message::Events(first, events) => {
            if app.loaded.map(|(loaded, _)| loaded) == Some(first) {
                match events {
                    Ok(events) => {
                        app.status = t!("status.events", count = events.len()).into();
                        app.events = events;
                    }
                    Err(error) => app.status = t!("status.error", error = error).into(),
                }
            }
            Task::none()
        }
        Message::OpenEvent(id) => {
            app.deleting = None;
            app.event = Some(id.clone());
            let Some(session) = &app.session else {
                return Task::none();
            };
            let event = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.event_detail(&event)),
                move |detail| Message::EventDetail(id.clone(), detail),
            )
        }
        Message::EventDetail(id, detail) => {
            match detail {
                Ok(detail) => app.event_detail = Some((id, detail)),
                Err(error) => app.status = t!("status.error", error = error).into(),
            }
            Task::none()
        }
        Message::EditEvent => {
            let (Some(event), Some((id, detail))) = (app.open_event(), &app.event_detail) else {
                return Task::none();
            };
            if *id != event.id {
                return Task::none();
            }
            match calendar::Draft::from_event(event, detail, &app.calendars) {
                Some(draft) => {
                    app.draft = Some(draft);
                    Task::effect(Effect::Focus(calendar::DRAFT_TITLE))
                }
                None => {
                    app.status = t!("status.cannot_edit").into();
                    Task::none()
                }
            }
        }
        Message::DeleteEvent => {
            let (Some(session), Some(event)) = (&app.session, app.event.clone()) else {
                return Task::none();
            };
            if app.deleting.as_ref() != Some(&event) {
                app.deleting = Some(event);
                return Task::none();
            }
            app.deleting = None;
            let id = event.clone();
            Task::perform(
                session.run(move |outlook| outlook.delete_event(&id)),
                move |done| Message::EventDeleted {
                    event: event.clone(),
                    done,
                },
            )
        }
        Message::CancelDelete => {
            app.deleting = None;
            Task::none()
        }
        Message::EventDeleted { event, done } => {
            match done {
                Ok(()) => {
                    app.events.retain(|found| found.id != event);
                    if app.event.as_ref() == Some(&event) {
                        app.event = None;
                    }
                    app.status = t!("status.event_deleted").into();
                }
                Err(error) => app.status = t!("status.delete_failed", error = error).into(),
            }
            Task::none()
        }
        Message::NewEvent => {
            let now = chrono::Local::now();
            let start = if app.day == now.date_naive() {
                (chrono::Timelike::hour(&now) + 1).min(23) * 60
            } else {
                9 * 60
            };
            app.draft = Some(calendar::Draft::new(app.day, start, start + 60, false));
            Task::effect(Effect::Focus(calendar::DRAFT_TITLE))
        }
        Message::GridHover(date, y) => {
            app.hover = Some((date, y));
            if let Some(drag) = &mut app.drag {
                drag.to = y;
            }
            if let Some(moving) = &mut app.moving {
                // The first position seen after the press is where the drag counts from.
                moving.anchor.get_or_insert((date, y));
                moving.at = Some((date, y));
            }
            Task::none()
        }
        Message::MoveStart(event, part) => {
            app.draft = None;
            app.moving = Some(calendar::Move {
                event,
                part,
                anchor: None,
                at: None,
            });
            Task::none()
        }
        Message::HoverEvent(event) => {
            app.hovered_event = event;
            Task::none()
        }
        Message::AltHeld(held) => {
            app.alt_held = held;
            Task::none()
        }
        Message::EventMoved(done) => match done {
            Ok(()) => {
                app.status = t!("status.event_moved").into();
                Task::none()
            }
            Err(error) => {
                app.status = t!("status.move_failed", error = error).into();
                // Put it back where Outlook still has it.
                load_events(app)
            }
        },
        Message::GridPress => {
            if let Some((date, y)) = app.hover {
                app.draft = None;
                app.drag = Some(calendar::Drag {
                    date,
                    from: y,
                    to: y,
                });
            }
            Task::none()
        }
        Message::GridRelease => {
            if app.moving.is_some() {
                return drop_event(app);
            }
            let Some(drag) = app.drag.take() else {
                return Task::none();
            };
            let (start, end) = drag.minutes();
            app.draft = Some(calendar::Draft::new(drag.date, start, end, true));
            Task::effect(Effect::Focus(calendar::DRAFT_TITLE))
        }
        Message::Draft(edit) => {
            if let Some(draft) = &mut app.draft {
                draft.edit(edit);
            }
            Task::none()
        }
        Message::DiscardDraft => {
            app.draft = None;
            Task::none()
        }
        Message::SaveDraft => {
            let (Some(session), Some(draft)) = (&app.session, &mut app.draft) else {
                return Task::none();
            };
            if draft.saving {
                return Task::none();
            }
            let event = match draft.to_event(&app.calendars) {
                Ok(event) => event,
                Err(error) => {
                    app.status = error;
                    return Task::none();
                }
            };
            let Some((id, before)) = &draft.editing else {
                draft.saving = true;
                let invites = !event.attendees.is_empty();
                return Task::perform(
                    session.run(move |outlook| outlook.create_event(&event)),
                    move |done| Message::DraftSaved(done.map(|()| invites)),
                );
            };
            let changes = match outlook::changes(before, &event) {
                Ok(changes)
                    if changes
                        .as_object()
                        .is_some_and(|changes| changes.is_empty()) =>
                {
                    app.draft = None;
                    return Task::none();
                }
                Ok(changes) => changes,
                Err(error) => {
                    app.status = t!("status.event_failed", error = error).into();
                    return Task::none();
                }
            };
            draft.saving = true;
            let id = id.clone();
            Task::perform(
                session.run(move |outlook| outlook.update_event(&id, changes)),
                |done| Message::DraftSaved(done.map(|()| false)),
            )
        }
        Message::DraftSaved(done) => match done {
            Ok(invites) => {
                app.draft = None;
                let mut task = load_events(app);
                if let Some(id) = app.event.clone() {
                    task = Task::batch([task, update(app, Message::OpenEvent(id))]);
                }
                app.status = if invites {
                    t!("status.invite_sent")
                } else {
                    t!("status.event_saved")
                }
                .into();
                task
            }
            Err(error) => {
                if let Some(draft) = &mut app.draft {
                    draft.saving = false;
                }
                app.status = t!("status.event_failed", error = error).into();
                Task::none()
            }
        },
        Message::Answer(action) => {
            let (Some(session), Some(event)) = (&app.session, app.event.clone()) else {
                return Task::none();
            };
            let id = event.clone();
            Task::perform(
                session.run(move |outlook| outlook.respond(&id, action)),
                move |done| Message::Answered {
                    event: event.clone(),
                    action,
                    done,
                },
            )
        }
        Message::Answered {
            event,
            action,
            done,
        } => {
            match done {
                Ok(()) => {
                    let response = match action {
                        "accept" => "Accepted",
                        "decline" => "Declined",
                        _ => "TentativelyAccepted",
                    };
                    if let Some(found) = app.events.iter_mut().find(|found| found.id == event) {
                        found.set_response(response);
                    }
                }
                Err(error) => app.status = t!("status.respond_failed", error = error).into(),
            }
            Task::none()
        }
    }
}

fn has_children(folders: &[Folder], index: usize) -> bool {
    folders
        .get(index + 1)
        .is_some_and(|next| next.depth > folders[index].depth)
}

/// Folders come parent first (see `Outlook::folders`): skip everything deeper than a collapsed one.
fn visible_folders<'a>(
    folders: &'a [Folder],
    expanded: &'a HashSet<String>,
) -> impl Iterator<Item = (usize, &'a Folder)> {
    let mut hidden_below: Option<usize> = None;
    folders.iter().enumerate().filter(move |(index, folder)| {
        if hidden_below.is_some_and(|depth| folder.depth > depth) {
            return false;
        }
        hidden_below = (has_children(folders, *index) && !expanded.contains(&folder.id))
            .then_some(folder.depth);
        true
    })
}

/// The inbox comes first (see `Outlook::folders`); the others go by their usual names.
/// Subfolders are the user's own, so a name like "Archief 2024" keeps the plain icon.
fn folder_icon(index: usize, folder: &Folder) -> &'static str {
    let name = folder.display_name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if index == 0 {
        icons::INBOX
    } else if folder.is_shared_root() {
        icons::MAIL
    } else if folder.depth > folder.top_depth() {
        icons::FOLDER
    } else if has(&["postvak in", "inbox"]) {
        icons::INBOX
    } else if has(&["verzonden", "sent"]) {
        icons::SENT
    } else if has(&["concept", "draft"]) {
        icons::DRAFT
    } else if has(&["archie", "archive"]) {
        icons::ARCHIVE
    } else if has(&["verwijderd", "deleted"]) {
        icons::TRASH
    } else if has(&["ongewenst", "junk"]) {
        icons::JUNK
    } else {
        icons::FOLDER
    }
}

/// A refresh fetches only the first page; the pages scrolled in below it stay, from the
/// fresh page's oldest message on. Without that message among them the list is just the page.
/// shortcut: mail deleted elsewhere below the first page stays listed until the folder is reopened.
/// Counts inbox mail that `Tick` found arrived since `seen`, and notifies about the unread ones,
/// unless the inbox is on screen in the focused window. The first count only sets the mark.
fn notify_new_mail(app: &mut App, arrived: Vec<Mail>) -> Task<Message> {
    let Some(newest) = arrived.first() else {
        return Task::none();
    };
    let first_count = app.seen.is_none();
    app.seen = Some(newest.received().to_owned());
    cache::save_seen(newest.received());
    let inbox = app.folders.first().map(|inbox| &inbox.id);
    let watching = app.focused
        && app.view == View::Mail
        && app.searching.is_none()
        && app.folder.as_ref() == inbox;
    let unread: Vec<Mail> = arrived.into_iter().filter(|mail| !mail.is_read).collect();
    if first_count || watching || !app.prefs.notifications || unread.is_empty() {
        return Task::none();
    }
    Task::batch(
        notify::for_new_mail(&unread)
            .into_iter()
            .map(|(note, mails, clicked)| {
                Task::perform(background(move || notify::show(&note)), move |id| {
                    Message::Notified(mails.clone(), clicked.clone(), id)
                })
            }),
    )
}

/// Withdraws the notifications whose mails all count as `read` now.
fn withdraw_read(app: &mut App, read: impl Fn(&str) -> bool) -> Task<Message> {
    let (done, kept) = std::mem::take(&mut app.notified)
        .into_iter()
        .partition::<Vec<_>, _>(|(mails, ..)| mails.iter().all(|mail| read(mail)));
    app.notified = kept;
    Task::batch(done.into_iter().map(|(_, id, _)| {
        Task::perform(background(move || notify::withdraw(id)), |()| Message::Noop)
    }))
}

fn keep_older_pages(fresh: Vec<Mail>, known: &[Mail]) -> Vec<Mail> {
    let Some(last) = fresh.last().filter(|_| fresh.len() == FOLDER_SIZE) else {
        return fresh; // a short page is the whole folder
    };
    let Some(at) = known.iter().position(|mail| mail.id == last.id) else {
        return fresh;
    };
    let older: Vec<Mail> = known[at + 1..]
        .iter()
        .filter(|mail| !fresh.iter().any(|new| new.id == mail.id))
        .cloned()
        .collect();
    let mut mails = fresh;
    mails.extend(older);
    mails
}

fn plain_spans(text: &str) -> Vec<html::Span> {
    vec![html::Span {
        text: text.to_owned(),
        ..html::Span::default()
    }]
}

/// The address line whose suggestions are open, if any.
fn suggesting(app: &mut App) -> Option<Field> {
    [Field::To, Field::Cc, Field::Bcc, Field::Attendees]
        .into_iter()
        .find(|&field| {
            app.recipients(field)
                .is_some_and(|recipients| !recipients.suggestions.is_empty())
        })
}

/// Asks the directory for people matching `query`, from two letters on.
/// shortcut: one request per keystroke, stale answers dropped by the receiver; debounce if it lags.
fn people_search(
    app: &App,
    query: String,
    done: impl Fn(String, Result<Vec<outlook::Contact>, String>) -> Message + Send + 'static,
) -> Task<Message> {
    let Some(session) = &app.session else {
        return Task::none();
    };
    if query.chars().count() < 2 {
        return Task::none();
    }
    let asked = query.clone();
    Task::perform(
        session.run(move |outlook| outlook.people(&asked)),
        move |found| done(query.clone(), found),
    )
}

/// Fetches the folder list, shared mailboxes included; `Folders` shows it.
fn load_folders(app: &mut App) -> Task<Message> {
    let Some(session) = &app.session else {
        return Task::none();
    };
    app.status = t!("status.loading_folders").into();
    let shared = app.prefs.shared.clone();
    Task::perform(
        session.run(move |outlook| outlook.folders(&shared)),
        Message::Folders,
    )
}

/// Fetches the open mail's external images, each in its own worker.
fn fetch_images(app: &App) -> Task<Message> {
    let Some(mail) = &app.open else {
        return Task::none();
    };
    Task::batch(app.body.iter().enumerate().filter_map(|(at, span)| {
        let (url, mail) = (span.remote_image()?.to_owned(), mail.clone());
        Some(Task::perform(
            background(move || {
                ureq::get(&url)
                    .call()
                    .and_then(|mut answer| {
                        answer
                            .body_mut()
                            .with_config()
                            .limit(20 << 20)
                            .read_to_vec()
                    })
                    .map_err(|error| error.to_string())
            }),
            move |bytes| Message::Image(mail.clone(), at, bytes),
        ))
    }))
}

/// The bytes of a base64 `data:` URI.
fn data_uri(src: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let (head, data) = src.split_once(',')?;
    head.ends_with(";base64").then(|| {
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .ok()
    })?
}

fn luminance([r, g, b]: [u8; 3]) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// A block's background; in dark mode, like Outlook, a light one turns dark in the same hue,
/// and a light gray or white one goes, leaving the pane's own background.
fn shown_background(frame: &html::Frame, dark: bool) -> Option<[u8; 3]> {
    let back = frame.background?;
    let (high, low) = (*back.iter().max()?, *back.iter().min()?);
    if !dark || u16::from(high) + u16::from(low) <= 255 {
        return Some(back);
    }
    if high - low < 24 {
        return None;
    }
    // Inverting flips the lightness and the hue; (max + min) - c turns the hue back.
    let inverted = back.map(|c| 255 - c);
    Some(inverted.map(|c| (255 - low) + (255 - high) - c))
}

/// A mail's text color, unless it would vanish against what is behind it (`back`, or the theme).
/// On a colored block an unreadable color turns white or black, whichever stands out.
fn readable(color: Option<[u8; 3]>, back: Option<[u8; 3]>, dark: bool) -> Option<style::Color> {
    let behind = back.map_or(if dark { 0.1 } else { 1.0 }, luminance);
    if let Some(color) = color.filter(|&color| (luminance(color) - behind).abs() >= 0.4) {
        return Some(style::hex(u32::from_be_bytes([
            0, color[0], color[1], color[2],
        ])));
    }
    back.map(|_| {
        if behind < 0.5 {
            style::hex(0xFFFFFF)
        } else {
            style::hex(0x000000)
        }
    })
}

/// Opens an http(s) or mailto link in the user's own browser or mail handler.
fn open_link(url: &str) -> std::io::Result<()> {
    if !html::is_safe_link(url) {
        return Err(std::io::Error::other(t!("error.link_scheme")));
    }
    open_externally(std::ffi::OsStr::new(url))
}

/// A fresh directory only this user can read, for files handed to other apps.
fn private_dir() -> std::io::Result<std::path::PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("rustymail")
        .join(stamp.to_string());
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    Ok(dir)
}

fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Writes an attachment to a private file under its own name and opens it in the default app.
fn open_file(name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let path = private_dir()?.join(safe_file_name(name));
    create_private(&path)?.write_all(bytes)?;
    open_externally(path.as_os_str())
}

/// Renders a PDF to page images with poppler's pdftoppm; the PDF itself stays next to them
/// for "Openen in app". `None`: pdftoppm is missing, so it opened in the default app instead.
type Rendered = (std::path::PathBuf, Vec<std::path::PathBuf>);
fn render_pdf(name: &str, bytes: &[u8]) -> std::io::Result<Option<Rendered>> {
    use std::io::Write;
    let dir = private_dir()?;
    let pdf = dir.join(safe_file_name(name));
    create_private(&pdf)?.write_all(bytes)?;
    let output = match std::process::Command::new("pdftoppm")
        .args(["-png", "-r", "110", "-l", &PDF_PAGES.to_string()])
        .arg(&pdf)
        .arg(dir.join("page"))
        .output()
    {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            open_externally(pdf.as_os_str())?;
            return Ok(None);
        }
        output => output?,
    };
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(std::io::Error::other(format!("pdftoppm: {error}")));
    }
    let mut pages: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path != &pdf && path.extension().is_some_and(|ext| ext == "png"))
        .collect();
    pages.sort(); // pdftoppm pads page numbers to one width, so names sort in page order
    Ok(Some((pdf, pages)))
}

/// Saves into the user's Downloads folder, numbering the name as browsers do when it is taken.
fn save_download(name: &str, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write;
    let dir = std::process::Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join("Downloads"))
        })
        .ok_or_else(|| std::io::Error::other(t!("error.no_downloads")))?;
    std::fs::create_dir_all(&dir)?;
    let name = safe_file_name(name);
    for copy in 0..1000 {
        let path = dir.join(numbered(&name, copy));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::other(t!("error.too_many_files")))
}

/// The sender picks the name: keep it to one plain file name inside the target folder.
fn safe_file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    // No hidden files, and no "." or "..".
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() {
        t!("attachment.default_name").into()
    } else {
        name.to_owned()
    }
}

/// "rapport.pdf" → "rapport (2).pdf" for copy 2; copy 0 keeps the name.
fn numbered(name: &str, copy: usize) -> String {
    if copy == 0 {
        return name.to_owned();
    }
    match name.rfind('.').filter(|&dot| dot > 0) {
        Some(dot) => format!("{} ({copy}){}", &name[..dot], &name[dot..]),
        None => format!("{name} ({copy})"),
    }
}

/// Writes the mail's HTML to a private file and opens it in the default browser.
/// Scripts stay off; remote images do load there, as in Outlook Web.
fn open_html(html: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = private_dir()?.join("mail.html");
    let mut file = create_private(&path)?;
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

/// Loads what the calendar shows, from every calendar.
fn load_events(app: &mut App) -> Task<Message> {
    let Some(session) = app.session.clone() else {
        return Task::none();
    };
    let (first, days) = app.range.loads(app.day);
    app.loaded = Some((first, days));
    app.events.clear();
    app.event = None;
    app.status = t!("status.loading_calendar").into();
    let calendars = app.calendars.clone();
    Task::perform(
        session.run(move |outlook| outlook.events(&calendars, first, days)),
        move |events| Message::Events(first, events),
    )
}

/// Ends a drag of an event: a click opens it, a drop moves it, or copies it with Alt.
fn drop_event(app: &mut App) -> Task<Message> {
    let target = calendar::moved(app).map(|(event, start, end)| {
        let unmoved = event.starts_at().map(|at| at.naive_local()) == Some(start)
            && event.ends_at().map(|at| at.naive_local()) == Some(end);
        let draggable = event.is_organizer && !event.is_cancelled;
        (event.clone(), start, end, unmoved || !draggable)
    });
    let Some(moving) = app.moving.take() else {
        return Task::none();
    };
    let Some((event, start, end, click)) = target else {
        return Task::none();
    };
    if click {
        return update(app, Message::OpenEvent(moving.event));
    }
    let Some(session) = &app.session else {
        return Task::none();
    };
    if app.alt_held {
        let Some(calendar) = app.calendars.get(event.calendar) else {
            return Task::none();
        };
        let copy = outlook::NewEvent {
            calendar: calendar.id.clone(),
            subject: event.title().to_owned(),
            start,
            end,
            all_day: false,
            teams: false,
            location: event.location().to_owned(),
            attendees: Vec::new(),
            description: String::new(),
            repeat: None,
            reminder: event
                .is_reminder_on
                .then_some(event.reminder_minutes_before_start),
            show_as: "Busy",
        };
        return Task::perform(
            session.run(move |outlook| outlook.create_event(&copy)),
            |done| Message::DraftSaved(done.map(|()| false)),
        );
    }
    let id = moving.event;
    if let Some(found) = app.events.iter_mut().find(|found| found.id == id) {
        found.set_times(start, end);
    }
    Task::perform(
        session.run(move |outlook| outlook.move_event(&id, start, end)),
        Message::EventMoved,
    )
}

/// After moving or changing the view: loads again only when other days are on screen.
fn reload_if_needed(app: &mut App) -> Task<Message> {
    match app.loaded {
        Some(loaded) if loaded != app.range.loads(app.day) => load_events(app),
        _ => Task::none(),
    }
}

/// Ctrl+K jumps to search; Esc leaves the search results; Delete trashes the open mail; Up/Down walk the list.
fn shortcut(key: &gpui::Keystroke) -> Option<Message> {
    let command = key.modifiers.control || key.modifiers.platform;
    match key.key.as_str() {
        "k" if command => Some(Message::FocusSearch),
        "," if command => Some(Message::ToggleSettings),
        "enter" if command => Some(Message::SaveDraft),
        "escape" => Some(Message::ClearSearch),
        "delete" => Some(Message::Delete),
        "up" => Some(Message::Step(-1)),
        "down" => Some(Message::Step(1)),
        _ => None,
    }
}

/// The language from the usual locale variables ("nl_NL.UTF-8" gives "nl"), when RustyMail has it.
fn system_language(vars: &[Option<String>]) -> Option<String> {
    let value = vars.iter().flatten().find(|value| !value.is_empty())?;
    let language = value.split(['_', '.', '@', '-']).next()?.to_lowercase();
    rust_i18n::available_locales!()
        .iter()
        .any(|known| *known == language)
        .then_some(language)
}

/// The pictures a mail carries or links to, ready to draw.
fn picture(bytes: Vec<u8>) -> Arc<gpui::Image> {
    use gpui::ImageFormat::*;
    let format = match bytes.as_slice() {
        [0x89, b'P', ..] => Png,
        [0xFF, 0xD8, ..] => Jpeg,
        [b'G', b'I', b'F', ..] => Gif,
        [b'R', b'I', b'F', b'F', ..] => Webp,
        [b'B', b'M', ..] => Bmp,
        _ => Svg,
    };
    Arc::new(gpui::Image::from_bytes(format, bytes))
}

/// The icons are path data in `style::icons`: an icon's "file name" is its paths.
struct Icons;

impl gpui::AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "app-icon" {
            return Ok(Some(update::ICON.as_bytes().into()));
        }
        Ok(Some(format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">{path}</svg>"#
        ).into_bytes().into()))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(Vec::new())
    }
}

fn main() {
    use gpui::{AppContext, TaskExt, px, size};
    let vars = ["LC_ALL", "LC_MESSAGES", "LANG"].map(|name| std::env::var(name).ok());
    rust_i18n::set_locale(system_language(&vars).as_deref().unwrap_or("en"));
    gpui_platform::application()
        .with_assets(Icons)
        .run(|cx: &mut gpui::App| {
            input::bind_keys(cx);
            let bounds = gpui::Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let options = gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_decorations: Some(gpui::WindowDecorations::Client),
                // Rail, calendar sidebar, the grid's toolbar and the event panel all fit from
                // here; narrower, the toolbar would have to cut the date or the tabs.
                window_min_size: Some(size(px(1440.), px(760.))),
                app_id: Some(update::APP_ID.into()),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| cx.new(|cx| ui::Root::new(window, cx)))
                .detach_and_log_err(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod recipient_tests {
    use super::Recipients;

    #[test]
    fn typed_addresses_become_chips() {
        let mut to = Recipients {
            typing: "a@x.nl; b@x.nl".into(),
            ..Recipients::default()
        };
        to.commit().unwrap();
        assert_eq!(to.chips, ["a@x.nl", "b@x.nl"]);
        assert!(to.typing.is_empty());

        to.typing = "geen adres".into();
        assert!(to.commit().is_err());
        assert_eq!(
            to.typing, "geen adres",
            "an invalid address stays to be fixed"
        );

        to.typing = "c@x.nl".into();
        assert_eq!(to.all().unwrap(), ["a@x.nl", "b@x.nl", "c@x.nl"]);
    }
}

#[cfg(test)]
mod folder_tests {
    use super::{Folder, visible_folders};

    #[test]
    fn collapsed_folders_hide_their_subfolders() {
        // inbox > [project > [2024], klant], archief
        let folders: Vec<Folder> = [
            ("inbox", 0),
            ("project", 1),
            ("2024", 2),
            ("klant", 1),
            ("archief", 0),
        ]
        .into_iter()
        .map(|(id, depth)| {
            let mut folder: Folder =
                serde_json::from_value(serde_json::json!({"Id": id, "DisplayName": id})).unwrap();
            folder.depth = depth;
            folder
        })
        .collect();
        let shown = |open: &[&str]| -> Vec<String> {
            let expanded = open.iter().map(|id| id.to_string()).collect();
            visible_folders(&folders, &expanded)
                .map(|(_, folder)| folder.id.clone())
                .collect()
        };
        assert_eq!(shown(&[]), ["inbox", "archief"]);
        assert_eq!(shown(&["inbox"]), ["inbox", "project", "klant", "archief"]);
        assert_eq!(
            shown(&["inbox", "project"]),
            ["inbox", "project", "2024", "klant", "archief"]
        );
        // An open folder inside a collapsed one stays hidden.
        assert_eq!(shown(&["project"]), ["inbox", "archief"]);
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::{numbered, safe_file_name};

    #[test]
    fn sender_chosen_names_stay_inside_the_folder() {
        rust_i18n::set_locale("nl");
        assert_eq!(safe_file_name("rapport.pdf"), "rapport.pdf");
        assert_eq!(safe_file_name("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_file_name(".bashrc"), "bashrc");
        assert_eq!(safe_file_name(".."), "bijlage");
        assert_eq!(safe_file_name("  "), "bijlage");
        assert_eq!(safe_file_name("a\\b\nc"), "a_b_c");
    }

    #[test]
    fn taken_names_get_a_number_before_the_extension() {
        assert_eq!(numbered("rapport.pdf", 0), "rapport.pdf");
        assert_eq!(numbered("rapport.pdf", 2), "rapport (2).pdf");
        assert_eq!(numbered("archief.tar.gz", 1), "archief.tar (1).gz");
        assert_eq!(numbered("LEESMIJ", 1), "LEESMIJ (1)");
    }
}

#[cfg(test)]
mod i18n_tests {
    use super::system_language;

    #[test]
    fn picks_the_first_set_locale_variable() {
        let some = |value: &str| Some(value.to_owned());
        assert_eq!(system_language(&[None, some("nl_NL.UTF-8")]), some("nl"));
        assert_eq!(
            system_language(&[some(""), some("en_GB.UTF-8")]),
            some("en")
        );
        assert_eq!(system_language(&[some("de_DE.UTF-8"), some("nl_NL")]), None);
        assert_eq!(system_language(&[some("C")]), None);
    }

    /// A key one language lacks shows in English, so a missing translation is easy to miss.
    #[test]
    fn every_language_has_every_key() {
        let keys = |file: &str| -> Vec<String> {
            let path = format!("{}/locales/{file}", env!("CARGO_MANIFEST_DIR"));
            let mut keys: Vec<String> = std::fs::read_to_string(path)
                .unwrap()
                .lines()
                .filter_map(|line| line.split_once(':').map(|(key, _)| key.to_owned()))
                .collect();
            keys.sort();
            keys
        };
        let english = keys("en.yml");
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/locales")).unwrap() {
            let file = entry.unwrap().file_name().into_string().unwrap();
            assert_eq!(keys(&file), english, "{file} differs from en.yml");
        }
    }
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    fn mails(ids: impl IntoIterator<Item = usize>) -> Vec<Mail> {
        ids.into_iter()
            .map(|id| serde_json::from_value(serde_json::json!({"Id": id.to_string()})).unwrap())
            .collect()
    }

    fn ids(mails: &[Mail]) -> Vec<String> {
        mails.iter().map(|mail| mail.id.clone()).collect()
    }

    #[test]
    fn a_refresh_keeps_the_pages_scrolled_in() {
        // Mail 1000 arrives: the fresh page is 1000, 0..49; the list had 0..120.
        let fresh = mails(std::iter::once(1000).chain(0..FOLDER_SIZE - 1));
        let merged = keep_older_pages(fresh, &mails(0..120));
        assert_eq!(
            ids(&merged),
            ids(&mails(std::iter::once(1000).chain(0..120)))
        );
    }

    #[test]
    fn a_short_page_is_the_whole_folder() {
        assert_eq!(
            ids(&keep_older_pages(mails(0..10), &mails(0..120))),
            ids(&mails(0..10))
        );
    }

    #[test]
    fn an_unknown_page_end_replaces_the_list() {
        let fresh = mails(500..500 + FOLDER_SIZE);
        assert_eq!(
            ids(&keep_older_pages(fresh, &mails(0..120))),
            ids(&mails(500..500 + FOLDER_SIZE))
        );
    }
}

#[cfg(test)]
mod background_tests {
    use super::{html, shown_background};

    #[test]
    fn dark_mode_darkens_light_backgrounds_in_their_hue() {
        let frame = |rgb| html::Frame {
            id: 1,
            background: Some(rgb),
            border: None,
        };
        assert_eq!(
            shown_background(&frame([0x8a, 0xbf, 0xc7]), true),
            Some([0x38, 0x6d, 0x75])
        );
        assert_eq!(
            shown_background(&frame([0xff, 0xeb, 0xb3]), true),
            Some([0x4c, 0x38, 0x00])
        );
        assert_eq!(shown_background(&frame([0xf7, 0xf7, 0xf7]), true), None);
        assert_eq!(
            shown_background(&frame([0x8a, 0xbf, 0xc7]), false),
            Some([0x8a, 0xbf, 0xc7])
        );
    }
}

#[cfg(test)]
mod suggestion_tests {
    use super::*;

    fn person(name: &str, emails: &[&str]) -> outlook::Contact {
        outlook::Contact {
            name: name.into(),
            emails: emails.iter().map(|email| email.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn arrows_walk_the_suggestions_and_enter_picks_one() {
        let mut app = App {
            compose: Some(Compose::new(None, String::new(), String::new())),
            ..App::default()
        };
        let to = &mut app.compose.as_mut().unwrap().to;
        to.typing = "sa".into();
        to.suggestions = vec![
            person("Sam", &["sam@a.nl", "sam@b.nl"]),
            person("Sanne", &["sanne@a.nl"]),
        ];
        for by in [1, 1, 1, -1] {
            let _ = update(&mut app, Message::Step(by));
        }
        assert_eq!(app.compose.as_ref().unwrap().to.highlight, 1);
        let _ = update(&mut app, Message::CommitRecipient(Field::To));
        let to = &app.compose.as_ref().unwrap().to;
        assert_eq!(to.chips, ["sam@b.nl"]);
        assert!(to.typing.is_empty() && to.suggestions.is_empty());
    }

    #[test]
    fn a_comma_keeps_what_was_typed() {
        let mut app = App {
            compose: Some(Compose::new(None, String::new(), String::new())),
            ..App::default()
        };
        app.compose.as_mut().unwrap().to.suggestions = vec![person("Sam", &["sam@a.nl"])];
        let _ = update(
            &mut app,
            Message::RecipientInput(Field::To, "x@y.nl,".into()),
        );
        assert_eq!(app.compose.as_ref().unwrap().to.chips, ["x@y.nl"]);
    }
}
