//! Outlook mail through the signed-in Outlook Web tab: its token reads the Outlook REST API (v2.0).
//! Graph is not granted to the Outlook Web client, so the REST API is the way in.
//! shortcut: REST v2.0 is deprecated by Microsoft; if it stops answering, move these calls to OWA's own service.svc.

use std::thread;
use std::time::{Duration, Instant};

use std::borrow::Cow;

use base64::Engine;
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveDateTime};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::browser::{self, Cdp, Result};

const START_URL: &str = "https://outlook.cloud.microsoft/mail/";
const OUTLOOK_HOSTS: [&str; 3] = [
    "outlook.cloud.microsoft",
    "outlook.office.com",
    "outlook.office365.com",
];
const API: &str = "https://outlook.office.com/api/v2.0/me";
const FOLDER_SELECT: &str = "$select=DisplayName,UnreadItemCount,ChildFolderCount";
const SIGN_IN_WAIT: Duration = Duration::from_secs(600);
/// How long a hidden browser may take to show the mailbox with the saved session.
const HIDDEN_WAIT: Duration = Duration::from_secs(45);
/// A silent sign-in passes the Microsoft login page briefly; staying there this long means the user must sign in.
const LOGIN_PAGE_WAIT: Duration = Duration::from_secs(8);
const LOGIN_HOSTS: [&str; 2] = ["login.microsoftonline.com", "login.live.com"];
const READY_WAIT: Duration = Duration::from_secs(120);
/// The tab still loads its document; Rusty Teams sees the same and retries.
const LOADING_DOCUMENT_DENIAL: &str = "Access is denied for this document";

const UNSEAL: &str = include_str!("../assets/rusty-teams/unseal.js");
const FETCH: &str = include_str!("../assets/rusty-teams/fetch.js");
const PAGE_FETCH: &str = include_str!("../assets/page_fetch.js");
/// True once the page's MSAL cache holds a token (plain or sealed).
const HAS_TOKEN: &str = "(() => { for (let i = 0; i < localStorage.length; i++) { try { \
    const e = JSON.parse(localStorage.getItem(localStorage.key(i))); \
    if (e && (e.credentialType === 'AccessToken' || e.credentialType === 'RefreshToken' || (e.id && e.nonce && e.data))) return true; \
    } catch (error) {} } return false; })()";

#[derive(Deserialize)]
struct Page<T> {
    value: Vec<T>,
}

#[derive(Debug, Clone)]
pub struct MailBody {
    /// Names (or addresses) on the To line.
    pub to: Vec<String>,
    pub html: bool,
    pub content: String,
    /// Files to open or save; inline images are left out, the body shows those.
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Attachment {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    is_inline: bool,
}

impl Attachment {
    /// Like Outlook shows it: "12 kB", "3,4 MB".
    pub fn size_label(&self) -> String {
        match self.size {
            0..1_000 => format!("{} B", self.size),
            1_000..1_000_000 => format!("{} kB", self.size / 1_000),
            size => format!("{:.1} MB", size as f64 / 1e6).replace('.', ","),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Folder {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub unread_item_count: u32,
    #[serde(default)]
    child_folder_count: u32,
    /// How deep it is nested; top-level folders are 0. Outlook never sends it; the cache keeps it.
    #[serde(default)]
    pub depth: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Mail {
    pub id: String,
    subject: Option<String>,
    from: Option<Sender>,
    #[serde(default)]
    received_date_time: String,
    #[serde(default)]
    pub is_read: bool,
    #[serde(default)]
    body_preview: Option<String>,
    #[serde(default)]
    pub has_attachments: bool,
    /// The folder it is in; search results come from all folders.
    #[serde(default)]
    pub parent_folder_id: Option<String>,
    #[serde(default)]
    flag: Option<Flag>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Flag {
    flag_status: String,
}

/// The fields the message list shows.
const LIST_FIELDS: &str =
    "Subject,From,ReceivedDateTime,IsRead,BodyPreview,HasAttachments,ParentFolderId,Flag";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Sender {
    email_address: Address,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Address {
    name: Option<String>,
    address: Option<String>,
}

impl Mail {
    pub fn subject(&self) -> Cow<'_, str> {
        match self.subject.as_deref().filter(|s| !s.is_empty()) {
            Some(subject) => subject.into(),
            None => t!("mail.no_subject"),
        }
    }

    pub fn sender(&self) -> Cow<'_, str> {
        let known = self.from.as_ref().and_then(|from| {
            from.email_address
                .name
                .as_deref()
                .or(from.email_address.address.as_deref())
        });
        match known {
            Some(sender) => sender.into(),
            None => t!("mail.unknown_sender"),
        }
    }

    /// The first words of the body, as Outlook gives them for the message list.
    /// When it arrived, as Outlook writes it (UTC, ISO 8601).
    pub fn received(&self) -> &str {
        &self.received_date_time
    }

    pub fn preview(&self) -> &str {
        self.body_preview.as_deref().unwrap_or_default()
    }

    pub fn flagged(&self) -> bool {
        self.flag
            .as_ref()
            .is_some_and(|flag| flag.flag_status == "Flagged")
    }

    pub fn set_flagged(&mut self, flagged: bool) {
        let status = if flagged { "Flagged" } else { "NotFlagged" };
        self.flag = Some(Flag {
            flag_status: status.into(),
        });
    }

    pub fn received_at(&self) -> Option<DateTime<Local>> {
        DateTime::parse_from_rfc3339(&self.received_date_time)
            .ok()
            .map(|time| time.with_timezone(&Local))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Event {
    pub id: String,
    subject: Option<String>,
    start: When,
    end: When,
    #[serde(default)]
    pub is_all_day: bool,
    #[serde(default)]
    pub is_cancelled: bool,
    location: Option<Location>,
    #[serde(default)]
    pub is_organizer: bool,
    #[serde(default)]
    pub response_requested: bool,
    response_status: Option<Response>,
    #[serde(default)]
    pub is_reminder_on: bool,
    #[serde(default)]
    pub reminder_minutes_before_start: u32,
    /// "SingleInstance", or "Occurrence" and "Exception" for one of a series.
    #[serde(default, rename = "Type")]
    kind: String,
    /// "Busy", "Tentative", "Free", "Oof" or "WorkingElsewhere".
    #[serde(default)]
    pub show_as: String,
    /// Index into the calendars `week` was given; picks the colour.
    #[serde(skip)]
    pub calendar: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Response {
    response: String,
}

/// One of the user's calendars, as the sidebar lists them.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Calendar {
    pub id: String,
    pub name: String,
}

/// What only the open event needs: who comes and how to join.
#[derive(Debug, Clone, Default)]
pub struct EventDetail {
    /// (name, response): "Organizer", "Accepted", "TentativelyAccepted", "Declined" or "None".
    pub attendees: Vec<(String, String)>,
    pub join_url: Option<String>,
    /// The attendees' addresses, the organizer left out, for editing.
    pub addresses: Vec<String>,
    /// The description, without Teams' join block; empty when nothing else is written.
    pub note: Vec<crate::html::Span>,
}

/// An event to create, in local time, as the new-event form fills it in.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEvent {
    /// Id of the calendar it goes in.
    pub calendar: String,
    pub subject: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub teams: bool,
    pub location: String,
    pub attendees: Vec<String>,
    pub description: String,
    /// Outlook's pattern type: "Daily", "Weekly" or "AbsoluteMonthly".
    pub repeat: Option<&'static str>,
    pub reminder: Option<u32>,
    /// "Busy", "Tentative" or "Free".
    pub show_as: &'static str,
}

/// A local time as Outlook takes it: in UTC, except an all-day date, which stays as it is.
fn utc_time(time: NaiveDateTime, all_day: bool) -> Result<Value> {
    let utc = if all_day {
        time
    } else {
        to_utc(time).ok_or("that time does not exist here")?
    };
    Ok(json!({"DateTime": utc.format("%Y-%m-%dT%H:%M:%S").to_string(), "TimeZone": "UTC"}))
}

fn to_utc(time: NaiveDateTime) -> Option<NaiveDateTime> {
    Some(time.and_local_timezone(Local).earliest()?.naive_utc())
}

/// Only what changed between two versions of an event, for a PATCH. Something switched off
/// that Outlook can't take back (a Teams meeting, a series) is left alone.
pub fn changes(before: &NewEvent, after: &NewEvent) -> Result<Value> {
    let (before, after) = (event_body(before)?, event_body(after)?);
    let mut changed = serde_json::Map::new();
    for (key, value) in after.as_object().into_iter().flatten() {
        if before.get(key) != Some(value) {
            changed.insert(key.clone(), value.clone());
        }
    }
    Ok(Value::Object(changed))
}

/// The REST body for a new event: times in UTC, an all-day event from midnight to midnight.
fn event_body(event: &NewEvent) -> Result<Value> {
    let when = |time| utc_time(time, event.all_day);
    let attendees: Vec<Value> = event
        .attendees
        .iter()
        .map(|address| json!({"EmailAddress": {"Address": address}, "Type": "Required"}))
        .collect();
    let mut body = json!({
        "Subject": event.subject,
        "Body": {"ContentType": "Text", "Content": event.description},
        "Start": when(event.start)?,
        "End": when(event.end)?,
        "IsAllDay": event.all_day,
        "Location": {"DisplayName": event.location},
        "Attendees": attendees,
        "IsReminderOn": event.reminder.is_some(),
        "ReminderMinutesBeforeStart": event.reminder.unwrap_or(0),
        "ShowAs": event.show_as,
    });
    if event.teams {
        body["IsOnlineMeeting"] = json!(true);
        body["OnlineMeetingProvider"] = json!("TeamsForBusiness");
    }
    if let Some(kind) = event.repeat {
        let day = event.start.date();
        let mut pattern = json!({"Type": kind, "Interval": 1});
        match kind {
            "Weekly" => pattern["DaysOfWeek"] = json!([day.format("%A").to_string()]),
            "AbsoluteMonthly" => pattern["DayOfMonth"] = json!(day.day()),
            _ => {}
        }
        body["Recurrence"] = json!({
            "Pattern": pattern,
            "Range": {"Type": "NoEnd", "StartDate": day.format("%Y-%m-%d").to_string()},
        });
    }
    Ok(body)
}

/// A start or end; `week` asks Outlook for these in UTC.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct When {
    date_time: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Location {
    display_name: Option<String>,
}

const EVENT_FIELDS: &str = "Subject,Start,End,IsAllDay,IsCancelled,Location,\
IsOrganizer,ResponseRequested,ResponseStatus,IsReminderOn,ReminderMinutesBeforeStart,Type,ShowAs";

impl Event {
    pub fn subject(&self) -> Cow<'_, str> {
        match self.subject.as_deref().filter(|s| !s.is_empty()) {
            Some(subject) => subject.into(),
            None => t!("mail.no_subject"),
        }
    }

    pub fn location(&self) -> &str {
        self.location
            .as_ref()
            .and_then(|location| location.display_name.as_deref())
            .unwrap_or_default()
    }

    pub fn starts_at(&self) -> Option<DateTime<Local>> {
        self.local(&self.start)
    }

    pub fn ends_at(&self) -> Option<DateTime<Local>> {
        self.local(&self.end)
    }

    /// The day it shows under in the agenda.
    pub fn day(&self) -> Option<NaiveDate> {
        self.starts_at().map(|at| at.date_naive())
    }

    /// An all-day event spans whole dates wherever you are, so its midnight is not converted.
    fn local(&self, when: &When) -> Option<DateTime<Local>> {
        let naive = NaiveDateTime::parse_from_str(&when.date_time, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
        if self.is_all_day {
            naive.and_local_timezone(Local).earliest()
        } else {
            Some(naive.and_utc().with_timezone(&Local))
        }
    }

    /// The subject as stored, empty when there is none.
    pub fn title(&self) -> &str {
        self.subject.as_deref().unwrap_or_default()
    }

    /// Puts a timed event at new local times, as `move_event` did in Outlook.
    pub fn set_times(&mut self, start: NaiveDateTime, end: NaiveDateTime) {
        let utc = |time| to_utc(time).map(|utc| utc.format("%Y-%m-%dT%H:%M:%S%.f").to_string());
        if let (Some(start), Some(end)) = (utc(start), utc(end)) {
            self.start.date_time = start;
            self.end.date_time = end;
        }
    }

    /// The last day it covers; an all-day event ends at midnight after it.
    pub fn last_day(&self) -> Option<NaiveDate> {
        let end = self.ends_at()?;
        let last = if self.is_all_day {
            end.date_naive().pred_opt()?
        } else {
            end.date_naive()
        };
        Some(last.max(self.day()?))
    }

    pub fn recurring(&self) -> bool {
        matches!(self.kind.as_str(), "Occurrence" | "Exception")
    }

    /// The user's answer: "Accepted", "TentativelyAccepted", "Declined" or "None".
    pub fn response(&self) -> &str {
        self.response_status
            .as_ref()
            .map_or("None", |status| status.response.as_str())
    }

    pub fn set_response(&mut self, response: &str) {
        self.response_status = Some(Response {
            response: response.into(),
        });
    }

    /// "09:00 – 10:30", or "Hele dag".
    pub fn time_range(&self) -> String {
        match (self.is_all_day, self.starts_at(), self.ends_at()) {
            (true, _, _) => t!("calendar.all_day").into(),
            (false, Some(start), Some(end)) => {
                format!("{} – {}", start.format("%H:%M"), end.format("%H:%M"))
            }
            _ => String::new(),
        }
    }
}

/// The Monday of the week `day` is in.
pub fn monday_of(day: NaiveDate) -> NaiveDate {
    day - Days::new(day.weekday().num_days_from_monday().into())
}

pub fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// Full month name, in the current language.
pub fn long_month(day: NaiveDate) -> String {
    let months = t!("date.months_long");
    months
        .split(',')
        .nth(day.month0() as usize)
        .unwrap_or_default()
        .to_owned()
}

/// Short weekday name of a date: "ma".
pub fn weekday(day: NaiveDate) -> String {
    let days = t!("date.days");
    let index = day.weekday().num_days_from_monday() as usize;
    days.split(',').nth(index).unwrap_or_default().to_owned()
}

/// The calendar's heading: "21 – 25 december 2026", "28 december – 1 januari 2027" or one day.
pub fn range_title(first: NaiveDate, last: NaiveDate) -> String {
    let year = last.year();
    if first == last {
        t!(
            "calendar.title_day",
            day = first.day(),
            month = long_month(first),
            year = year
        )
        .into()
    } else if first.month() == last.month() {
        t!(
            "calendar.title_range",
            from = first.day(),
            to = last.day(),
            month = long_month(last),
            year = year
        )
        .into()
    } else {
        t!(
            "calendar.title_months",
            from = first.day(),
            from_month = long_month(first),
            to = last.day(),
            to_month = long_month(last),
            year = year
        )
        .into()
    }
}

/// The heading above a day in the agenda: "Vandaag · ma 21 dec".
pub fn agenda_day(day: NaiveDate, today: NaiveDate) -> String {
    let Some(at) = day
        .and_hms_opt(12, 0, 0)
        .and_then(|noon| noon.and_local_timezone(Local).earliest())
    else {
        return day.to_string();
    };
    match (day - today).num_days() {
        0 => format!("{} · {}", t!("date.today"), day_and_month(&at)),
        1 => format!("{} · {}", t!("date.tomorrow"), day_and_month(&at)),
        _ => day_and_month(&at),
    }
}

/// Short weekday name, Monday first, in the current language.
fn day_name(at: &DateTime<Local>) -> String {
    let days = t!("date.days");
    let index = at.weekday().num_days_from_monday() as usize;
    days.split(',').nth(index).unwrap_or_default().to_owned()
}

fn month_name(at: &DateTime<Local>) -> String {
    let months = t!("date.months");
    months
        .split(',')
        .nth(at.month0() as usize)
        .unwrap_or_default()
        .to_owned()
}

fn day_and_month(at: &DateTime<Local>) -> String {
    format!("{} {} {}", day_name(at), at.day(), month_name(at))
}

/// Time in the message list: the hour today, the weekday this week, else the date.
pub fn list_time(at: &DateTime<Local>, today: NaiveDate) -> String {
    match (today - at.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1..=6 => day_name(at),
        _ => format!("{} {}", at.day(), month_name(at)),
    }
}

/// The heading above a day's messages in the list.
pub fn day_group(at: &DateTime<Local>, today: NaiveDate) -> String {
    match (today - at.date_naive()).num_days() {
        0 => t!("date.today").into(),
        1 => t!("date.yesterday").into(),
        _ if at.year() == today.year() => day_and_month(at),
        _ => format!("{} {}", day_and_month(at), at.year()),
    }
}

/// "zo 20 dec · 09:41", with `joiner` between date and time.
pub fn long_time(at: &DateTime<Local>, joiner: &str) -> String {
    format!("{}{joiner}{}", day_and_month(at), at.format("%H:%M"))
}

#[derive(Debug)]
pub struct Outlook {
    cdp: Cdp,
    session: String,
    fetch_script: String,
}

impl Outlook {
    /// Opens Outlook Web in a hidden browser. Only when the saved session is not enough does a
    /// window appear for sign-in; after it the browser goes hidden again.
    pub fn connect() -> Result<Self> {
        let outlook = Self::open(true, HIDDEN_WAIT).or_else(|_| {
            drop(Self::open(false, SIGN_IN_WAIT)?); // closes the window once the session is saved
            Self::open(true, HIDDEN_WAIT)
        })?;
        Ok(outlook)
    }

    fn open(headless: bool, wait: Duration) -> Result<Self> {
        let mut cdp = browser::launch(START_URL, headless)?;
        let target = wait_for_mail_tab(&mut cdp, wait, headless)?;
        let attached = cdp.call(
            None,
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
        )?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("no DevTools session id")?
            .to_owned();
        let fetch_script = PAGE_FETCH.replace("__ACQUIRER__", &acquirer_script());
        let mut outlook = Outlook {
            cdp,
            session,
            fetch_script,
        };
        outlook.wait_until_ready()?;
        Ok(outlook)
    }

    fn wait_until_ready(&mut self) -> Result<()> {
        let deadline = Instant::now() + READY_WAIT;
        loop {
            match self.cdp.evaluate(&self.session, HAS_TOKEN) {
                Ok(Value::Bool(true)) => return Ok(()),
                Ok(_) => {}
                Err(error) if error.to_string().contains(LOADING_DOCUMENT_DENIAL) => {}
                Err(error) => return Err(error),
            }
            if Instant::now() > deadline {
                return Err("Outlook Web gave no token within 2 minutes".into());
            }
            thread::sleep(Duration::from_secs(1));
        }
    }

    fn request(
        &mut self,
        method: &str,
        url: &str,
        headers: Value,
        body: Option<Value>,
    ) -> Result<Value> {
        // The token may only go to the Outlook API.
        assert!(url.starts_with(API), "not an Outlook API URL: {url}");
        let request =
            json!({"method": method, "url": url, "headers": headers, "body": body}).to_string();
        let mut answer = self.cdp.evaluate(
            &self.session,
            &self.fetch_script.replace("__REQUEST__", &request),
        )?;
        if let Some(error) = answer["error"].as_str() {
            return Err(error.into());
        }
        match answer["status"].as_u64() {
            // sendmail and reply answer 202 without a body
            Some(200..=299) => Ok(answer["body"].take()),
            status => {
                let message = answer["body"]["error"]["message"]
                    .as_str()
                    .unwrap_or("request failed");
                Err(format!("HTTP {}: {message}", status.unwrap_or(0)).into())
            }
        }
    }

    /// All mail folders, the inbox first, each followed by its subfolders.
    pub fn folders(&mut self) -> Result<Vec<Folder>> {
        let inbox: Folder = serde_json::from_value(self.request(
            "GET",
            &format!("{API}/mailfolders/inbox?{FOLDER_SELECT}"),
            json!({}),
            None,
        )?)?;
        let url = format!("{API}/mailfolders?$top=100&{FOLDER_SELECT}");
        let mut top =
            serde_json::from_value::<Page<Folder>>(self.request("GET", &url, json!({}), None)?)?
                .value;
        top.retain(|folder| folder.id != inbox.id);
        top.insert(0, inbox);
        let mut folders = Vec::new();
        for folder in top {
            self.push_with_children(folder, 0, &mut folders)?;
        }
        Ok(folders)
    }

    /// One request per folder that has subfolders; folders without any cost nothing.
    fn push_with_children(
        &mut self,
        mut folder: Folder,
        depth: usize,
        folders: &mut Vec<Folder>,
    ) -> Result<()> {
        folder.depth = depth;
        let children = (folder.child_folder_count > 0).then(|| {
            format!(
                "{API}/mailfolders/{}/childfolders?$top=100&{FOLDER_SELECT}",
                encode(&folder.id)
            )
        });
        folders.push(folder);
        if let Some(url) = children {
            let page: Page<Folder> =
                serde_json::from_value(self.request("GET", &url, json!({}), None)?)?;
            for child in page.value {
                self.push_with_children(child, depth + 1, folders)?;
            }
        }
        Ok(())
    }

    /// The folder's messages newest first, `skip` of them left out: page by page while scrolling.
    pub fn messages(&mut self, folder_id: &str, skip: usize, count: usize) -> Result<Vec<Mail>> {
        let url = format!(
            "{API}/mailfolders/{}/messages?$top={count}&$skip={skip}&$select={LIST_FIELDS}&$orderby=ReceivedDateTime%20desc",
            encode(folder_id)
        );
        Ok(
            serde_json::from_value::<Page<Mail>>(self.request("GET", &url, json!({}), None)?)?
                .value,
        )
    }

    /// The folder's messages received after `since`, newest first, at most 10; without `since`
    /// only the newest one, to count from.
    pub fn received_after(&mut self, folder_id: &str, since: Option<&str>) -> Result<Vec<Mail>> {
        let (top, filter) = match since {
            Some(since) => (
                10,
                format!("&$filter=ReceivedDateTime%20gt%20{}", encode(since)),
            ),
            None => (1, String::new()),
        };
        let url = format!(
            "{API}/mailfolders/{}/messages?$top={top}{filter}&$select={LIST_FIELDS}&$orderby=ReceivedDateTime%20desc",
            encode(folder_id)
        );
        Ok(
            serde_json::from_value::<Page<Mail>>(self.request("GET", &url, json!({}), None)?)?
                .value,
        )
    }

    /// Which of these messages are still unread. One gone from the mailbox counts as read; any
    /// other failure keeps it unread, so a network hiccup withdraws no notification.
    pub fn unread_among(&mut self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .filter(|id| {
                let url = format!("{API}/messages/{}?$select=IsRead", encode(id));
                match self.request("GET", &url, json!({}), None) {
                    Ok(answer) => answer["IsRead"].as_bool() == Some(false),
                    Err(error) => !error.to_string().starts_with("HTTP 404"),
                }
            })
            .cloned()
            .collect()
    }

    /// Searches all folders, the way Outlook's search box does; best matches first.
    pub fn search(&mut self, query: &str, count: usize) -> Result<Vec<Mail>> {
        let url = format!(
            "{API}/messages?$search={}&$top={count}&$select={LIST_FIELDS}",
            encode(&search_term(query))
        );
        Ok(
            serde_json::from_value::<Page<Mail>>(self.request("GET", &url, json!({}), None)?)?
                .value,
        )
    }

    /// The message body as Outlook stores it: HTML or plain text.
    pub fn body(&mut self, id: &str) -> Result<MailBody> {
        let url = format!(
            "{API}/messages/{}?$select=Body,ToRecipients,HasAttachments",
            encode(id)
        );
        let message = self.request("GET", &url, json!({}), None)?;
        let body = &message["Body"];
        let to = message["ToRecipients"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|recipient| {
                let address = &recipient["EmailAddress"];
                address["Name"].as_str().or(address["Address"].as_str())
            })
            .map(str::to_owned)
            .collect();
        let attachments = if message["HasAttachments"].as_bool() == Some(true) {
            self.attachments(id)?
        } else {
            Vec::new()
        };
        Ok(MailBody {
            attachments,
            to,
            html: body["ContentType"]
                .as_str()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("html")),
            content: body["Content"].as_str().unwrap_or_default().to_owned(),
        })
    }

    fn attachments(&mut self, id: &str) -> Result<Vec<Attachment>> {
        let url = format!(
            "{API}/messages/{}/attachments?$select=Name,Size,IsInline",
            encode(id)
        );
        let mut attachments = serde_json::from_value::<Page<Attachment>>(self.request(
            "GET",
            &url,
            json!({}),
            None,
        )?)?
        .value;
        attachments.retain(|attachment| !attachment.is_inline);
        Ok(attachments)
    }

    /// The file's bytes; an attached mail or a link to OneDrive has none.
    pub fn attachment_bytes(&mut self, mail: &str, attachment: &str) -> Result<Vec<u8>> {
        let url = format!(
            "{API}/messages/{}/attachments/{}",
            encode(mail),
            encode(attachment)
        );
        let answer = self.request("GET", &url, json!({}), None)?;
        let content = answer["ContentBytes"]
            .as_str()
            .ok_or(t!("attachment.unsupported"))?;
        Ok(base64::engine::general_purpose::STANDARD.decode(content)?)
    }

    /// Sends a new plain-text mail; Outlook keeps a copy in Sent Items.
    pub fn send(
        &mut self,
        to: &[String],
        cc: &[String],
        bcc: &[String],
        subject: &str,
        text: &str,
    ) -> Result<()> {
        let message = json!({
            "Subject": subject,
            "Body": {"ContentType": "Text", "Content": text},
            "ToRecipients": recipients(to),
            "CcRecipients": recipients(cc),
            "BccRecipients": recipients(bcc),
        });
        let body = json!({"Message": message, "SaveToSentItems": true});
        self.request("POST", &format!("{API}/sendmail"), json!({}), Some(body))?;
        Ok(())
    }

    /// Replies to the sender, or with `all` to everyone; Outlook adds the quoted original and keeps the thread.
    pub fn reply(&mut self, id: &str, text: &str, all: bool) -> Result<()> {
        let action = if all { "replyall" } else { "reply" };
        let url = format!("{API}/messages/{}/{action}", encode(id));
        let body = json!({"Comment": text_to_html(text)});
        self.request("POST", &url, json!({}), Some(body))?;
        Ok(())
    }

    /// Forwards a message with its attachments; `text` goes above the original.
    pub fn forward(&mut self, id: &str, to: &[String], text: &str) -> Result<()> {
        let url = format!("{API}/messages/{}/forward", encode(id));
        let body = json!({"Comment": text_to_html(text), "ToRecipients": recipients(to)});
        self.request("POST", &url, json!({}), Some(body))?;
        Ok(())
    }

    /// Moves a message to another folder: an id, or a well-known name like `archive` or `deleteditems`.
    pub fn move_to(&mut self, id: &str, destination: &str) -> Result<()> {
        let url = format!("{API}/messages/{}/move", encode(id));
        let body = json!({"DestinationId": destination});
        self.request("POST", &url, json!({}), Some(body))?;
        Ok(())
    }

    pub fn set_flag(&mut self, id: &str, flagged: bool) -> Result<()> {
        let url = format!("{API}/messages/{}", encode(id));
        let status = if flagged { "Flagged" } else { "NotFlagged" };
        let body = json!({"Flag": {"FlagStatus": status}});
        self.request("PATCH", &url, json!({}), Some(body))?;
        Ok(())
    }

    pub fn calendars(&mut self) -> Result<Vec<Calendar>> {
        let url = format!("{API}/calendars?$top=50&$select=Name");
        Ok(
            serde_json::from_value::<Page<Calendar>>(self.request(
                "GET",
                &url,
                json!({}),
                None,
            )?)?
            .value,
        )
    }

    /// `days` days from `first` on in every calendar, repeating events expanded, earliest first.
    pub fn events(
        &mut self,
        calendars: &[Calendar],
        first: NaiveDate,
        days: u64,
    ) -> Result<Vec<Event>> {
        let utc = |day: NaiveDate| -> Result<String> {
            let midnight = day
                .and_hms_opt(0, 0, 0)
                .and_then(|time| time.and_local_timezone(Local).earliest())
                .ok_or("no local midnight")?;
            Ok(midnight.to_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string())
        };
        let (from, to) = (encode(&utc(first)?), encode(&utc(first + Days::new(days))?));
        let mut events = Vec::new();
        for (index, calendar) in calendars.iter().enumerate() {
            // shortcut: one page of 200 events per calendar; page with @odata.nextLink if a week ever holds more.
            let url = format!(
                "{API}/calendars/{}/calendarview?startDateTime={from}&endDateTime={to}&$top=200&$select={EVENT_FIELDS}",
                encode(&calendar.id)
            );
            let headers = json!({"Prefer": "outlook.timezone=\"UTC\""});
            let page: Page<Event> =
                serde_json::from_value(self.request("GET", &url, headers, None)?)?;
            events.extend(page.value.into_iter().map(|event| Event {
                calendar: index,
                ..event
            }));
        }
        events.sort_by_key(|event| event.starts_at());
        Ok(events)
    }

    pub fn event_detail(&mut self, id: &str) -> Result<EventDetail> {
        let url = format!(
            "{API}/events/{}?$select=Body,Attendees,Organizer,OnlineMeetingUrl",
            encode(id)
        );
        let event = self.request("GET", &url, json!({}), None)?;
        let name = |address: &Value| {
            address["Name"]
                .as_str()
                .or(address["Address"].as_str())
                .map(str::to_owned)
        };
        let organizer = name(&event["Organizer"]["EmailAddress"]);
        let mut attendees: Vec<(String, String)> = organizer
            .iter()
            .map(|name| (name.clone(), "Organizer".to_owned()))
            .collect();
        let mut addresses = Vec::new();
        for attendee in event["Attendees"].as_array().into_iter().flatten() {
            let Some(who) = name(&attendee["EmailAddress"]) else {
                continue;
            };
            if Some(&who) != organizer.as_ref() {
                if let Some(address) = attendee["EmailAddress"]["Address"].as_str() {
                    addresses.push(address.to_owned());
                }
                let response = attendee["Status"]["Response"].as_str().unwrap_or("None");
                attendees.push((who, response.to_owned()));
            }
        }
        let join_url = event["OnlineMeetingUrl"]
            .as_str()
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
            .or_else(|| teams_link(event["Body"]["Content"].as_str().unwrap_or_default()));
        let body = &event["Body"];
        let content = body["Content"].as_str().unwrap_or_default();
        let html = body["ContentType"]
            .as_str()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("html"));
        let mut note = if html {
            crate::html::render(&without_teams_block(content))
        } else {
            vec![crate::html::Span {
                text: without_teams_block(content),
                ..Default::default()
            }]
        };
        if crate::html::plain(&note).trim().is_empty() {
            note.clear();
        }
        Ok(EventDetail {
            attendees,
            join_url,
            addresses,
            note,
        })
    }

    /// Saves a new event; Outlook sends the invitation when it has attendees.
    pub fn create_event(&mut self, event: &NewEvent) -> Result<()> {
        let url = format!("{API}/calendars/{}/events", encode(&event.calendar));
        self.request("POST", &url, json!({}), Some(event_body(event)?))?;
        Ok(())
    }

    /// Moves or resizes a timed event; Outlook tells the attendees.
    pub fn move_event(&mut self, id: &str, start: NaiveDateTime, end: NaiveDateTime) -> Result<()> {
        let url = format!("{API}/events/{}", encode(id));
        let body = json!({"Start": utc_time(start, false)?, "End": utc_time(end, false)?});
        self.request("PATCH", &url, json!({}), Some(body))?;
        Ok(())
    }

    /// Saves the fields in `changes` on an event; Outlook sends attendees an update.
    pub fn update_event(&mut self, id: &str, changes: Value) -> Result<()> {
        let url = format!("{API}/events/{}", encode(id));
        self.request("PATCH", &url, json!({}), Some(changes))?;
        Ok(())
    }

    /// Deletes an event; for a meeting you organize, Outlook sends the attendees a cancellation.
    pub fn delete_event(&mut self, id: &str) -> Result<()> {
        let url = format!("{API}/events/{}", encode(id));
        self.request("DELETE", &url, json!({}), None)?;
        Ok(())
    }

    /// Answers an invitation: `accept`, `tentativelyaccept` or `decline`; the organizer gets the answer.
    pub fn respond(&mut self, id: &str, action: &str) -> Result<()> {
        let url = format!("{API}/events/{}/{action}", encode(id));
        self.request("POST", &url, json!({}), Some(json!({"SendResponse": true})))?;
        Ok(())
    }

    pub fn mark_read(&mut self, id: &str) -> Result<()> {
        let url = format!("{API}/messages/{}", encode(id));
        self.request("PATCH", &url, json!({}), Some(json!({"IsRead": true})))?;
        Ok(())
    }
}

fn host_and_path(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    Some(rest.split_once('/').unwrap_or((rest, "")))
}

fn is_outlook_mail(url: &str) -> bool {
    host_and_path(url)
        .is_some_and(|(host, path)| OUTLOOK_HOSTS.contains(&host) && path.starts_with("mail"))
}

fn is_login_page(url: &str) -> bool {
    host_and_path(url).is_some_and(|(host, _)| LOGIN_HOSTS.contains(&host))
}

/// Waits until a tab shows Outlook mail, i.e. the user is signed in, and answers its target id.
/// With `give_up_on_login` it fails early when the tab stays on the Microsoft login page.
fn wait_for_mail_tab(cdp: &mut Cdp, wait: Duration, give_up_on_login: bool) -> Result<String> {
    let deadline = Instant::now() + wait;
    let mut on_login_since = None;
    while Instant::now() < deadline {
        let targets = cdp.call(None, "Target.getTargets", json!({}))?;
        // (target id, url) of every page tab
        let pages: Vec<(&str, &str)> = targets["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|target| target["type"] == "page")
            .filter_map(|target| Some((target["targetId"].as_str()?, target["url"].as_str()?)))
            .collect();
        if let Some((id, _)) = pages.iter().find(|(_, url)| is_outlook_mail(url)) {
            return Ok((*id).to_owned());
        }
        if pages.iter().any(|(_, url)| is_login_page(url)) {
            let since = *on_login_since.get_or_insert_with(Instant::now);
            if give_up_on_login && since.elapsed() > LOGIN_PAGE_WAIT {
                return Err("Outlook asks to sign in".into());
            }
        } else {
            on_login_since = None;
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err(t!("error.sign_in_timeout").into())
}

/// Rusty Teams' token lookup up to its `acquire` function, as a factory: `(factory)(options)` resolves to `acquire`.
fn acquirer_script() -> String {
    const ACQUIRE_CALL: &str = "const {token, refreshError} = await acquire(resource, scope);";
    let call_at = FETCH
        .find(ACQUIRE_CALL)
        .expect("fetch.js contains the acquire call");
    format!("{}return acquire;}})", &FETCH[..call_at])
        .replace("__UNSEAL__", UNSEAL)
        .replace("__ASKS_FOR_SIGN_IN__", "() => false") // Teams-specific check, not on Outlook
}

/// The Teams join link in an invitation's HTML; Outlook leaves `OnlineMeetingUrl` empty for Teams meetings.
fn teams_link(html: &str) -> Option<String> {
    let start = html.find("https://teams.microsoft.com/l/meetup-join/")?;
    let rest = &html[start..];
    let end = rest.find(['"', '\'', '<', ' ']).unwrap_or(rest.len());
    Some(rest[..end].replace("&amp;", "&"))
}

/// Teams puts its join details between two lines of underscores; the join button replaces them.
fn without_teams_block(body: &str) -> String {
    const LINE: &str = "________________";
    let past_line =
        |from: usize| from + body[from..].find(|c| c != '_').unwrap_or(body.len() - from);
    let Some(start) = body.find(LINE) else {
        return body.to_owned();
    };
    let after_first = past_line(start);
    let end = match body[after_first..].find(LINE) {
        Some(next) => past_line(after_first + next),
        None => body.len(),
    };
    format!("{}{}", &body[..start], &body[end..])
}

fn recipients(addresses: &[String]) -> Vec<Value> {
    addresses
        .iter()
        .map(|address| json!({"EmailAddress": {"Address": address}}))
        .collect()
}

/// The reply comment is HTML: escape the text and keep its line breaks.
fn text_to_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br>")
}

/// Splits "a@x.nl; b@y.nl, c@z.nl" into addresses; refuses an empty list or a word without `@`.
pub fn parse_recipients(input: &str) -> std::result::Result<Vec<String>, String> {
    let addresses: Vec<String> = input
        .split([',', ';'])
        .map(str::trim)
        .filter(|address| !address.is_empty())
        .map(str::to_owned)
        .collect();
    if addresses.is_empty() {
        return Err(t!("error.no_recipient").into());
    }
    match addresses
        .iter()
        .find(|address| !address.contains('@') || address.contains(' '))
    {
        Some(bad) => Err(t!("error.invalid_address", address = bad).into()),
        None => Ok(addresses),
    }
}

/// `$search` takes one quoted string; a quote typed by the user would end it early.
fn search_term(query: &str) -> String {
    format!("\"{}\"", query.replace('"', " ").trim())
}

/// Percent-encodes a message id for a URL path (ids are base64 and may hold `/`, `+` and `=`).
fn encode(id: &str) -> String {
    id.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_only_outlook_mail_pages() {
        assert!(is_outlook_mail(
            "https://outlook.cloud.microsoft/mail/inbox"
        ));
        assert!(is_outlook_mail("https://outlook.office.com/mail/"));
        assert!(!is_outlook_mail(
            "https://outlook.cloud.microsoft.evil.example/mail/"
        ));
        assert!(!is_outlook_mail("https://login.microsoftonline.com/mail"));
        assert!(!is_outlook_mail("http://outlook.office.com/mail/"));
    }

    #[test]
    fn acquirer_ends_in_a_factory() {
        let script = acquirer_script();
        assert!(script.ends_with("return acquire;})"));
        assert!(!script.contains("__UNSEAL__") && !script.contains("__ASKS_FOR_SIGN_IN__"));
    }

    #[test]
    fn reply_text_becomes_safe_html() {
        assert_eq!(text_to_html("a < b & c\nok"), "a &lt; b &amp; c<br>ok");
    }

    #[test]
    fn parses_recipients() {
        assert_eq!(
            parse_recipients(" a@x.nl; b@y.nl,,c@z.nl "),
            Ok(vec!["a@x.nl".into(), "b@y.nl".into(), "c@z.nl".into()])
        );
        assert!(parse_recipients("  ").is_err());
        assert!(parse_recipients("a@x.nl, jan").is_err());
    }

    #[test]
    fn formats_dutch_dates() {
        use chrono::TimeZone;
        rust_i18n::set_locale("nl");
        let at = Local.with_ymd_and_hms(2026, 12, 20, 9, 41, 0).unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(list_time(&at, day(2026, 12, 20)), "09:41");
        assert_eq!(list_time(&at, day(2026, 12, 22)), "zo");
        assert_eq!(list_time(&at, day(2027, 1, 5)), "20 dec");
        assert_eq!(day_group(&at, day(2026, 12, 21)), "Gisteren");
        assert_eq!(day_group(&at, day(2026, 12, 28)), "zo 20 dec");
        assert_eq!(day_group(&at, day(2027, 2, 1)), "zo 20 dec 2026");
        assert_eq!(long_time(&at, " · "), "zo 20 dec · 09:41");
    }

    #[test]
    fn reads_rest_events() {
        use chrono::Timelike;
        rust_i18n::set_locale("nl");
        let event: Event = serde_json::from_value(json!({
            "Id": "e", "Subject": "Q1 review", "IsAllDay": false,
            "Start": {"DateTime": "2026-12-21T09:00:00.0000000", "TimeZone": "UTC"},
            "End": {"DateTime": "2026-12-21T10:30:00.0000000", "TimeZone": "UTC"},
            "Location": {"DisplayName": "Zaal 2"}
        }))
        .unwrap();
        let start = event.starts_at().unwrap();
        assert_eq!(start.to_utc().hour(), 9);
        assert_eq!(event.location(), "Zaal 2");
        let all_day: Event = serde_json::from_value(json!({
            "Id": "d", "IsAllDay": true,
            "Start": {"DateTime": "2026-12-25T00:00:00.0000000"},
            "End": {"DateTime": "2026-12-26T00:00:00.0000000"}
        }))
        .unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(all_day.day(), Some(day(2026, 12, 25)));
        assert_eq!(all_day.time_range(), "Hele dag");
        assert_eq!(monday_of(day(2026, 12, 20)), day(2026, 12, 14));
        assert_eq!(monday_of(day(2026, 12, 21)), day(2026, 12, 21));
        assert_eq!(all_day.last_day(), Some(day(2026, 12, 25)));
        let mut moved = event.clone();
        let start = start.naive_local() + chrono::Duration::days(1);
        moved.set_times(start, start + chrono::Duration::minutes(45));
        assert_eq!(moved.starts_at().unwrap().naive_local(), start);
        assert_eq!(moved.time_range().len(), event.time_range().len());
        assert_eq!(
            range_title(day(2026, 12, 21), day(2026, 12, 25)),
            "21 – 25 december 2026"
        );
        assert_eq!(
            range_title(day(2026, 12, 28), day(2027, 1, 1)),
            "28 december – 1 januari 2027"
        );
        assert_eq!(
            range_title(day(2026, 12, 21), day(2026, 12, 21)),
            "21 december 2026"
        );
        assert_eq!(
            teams_link(
                r#"<a href="https://teams.microsoft.com/l/meetup-join/19%3a?a=1&amp;b=2">Join</a>"#
            ),
            Some("https://teams.microsoft.com/l/meetup-join/19%3a?a=1&b=2".into())
        );
        assert_eq!(
            agenda_day(day(2026, 12, 21), day(2026, 12, 20)),
            "Morgen · ma 21 dec"
        );
    }

    #[test]
    fn builds_new_event_bodies() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut event = NewEvent {
            calendar: "c".into(),
            subject: "Design review".into(),
            start: day.and_hms_opt(0, 0, 0).unwrap(),
            end: day.succ_opt().unwrap().and_hms_opt(0, 0, 0).unwrap(),
            all_day: true,
            teams: false,
            location: "Harbor room".into(),
            attendees: vec!["emma@example.com".into()],
            description: String::new(),
            repeat: Some("Weekly"),
            reminder: None,
            show_as: "Busy",
        };
        let body = event_body(&event).unwrap();
        assert_eq!(body["Start"]["DateTime"], "2026-12-22T00:00:00");
        assert_eq!(body["End"]["DateTime"], "2026-12-23T00:00:00");
        assert_eq!(
            body["Attendees"][0]["EmailAddress"]["Address"],
            "emma@example.com"
        );
        assert_eq!(body["Recurrence"]["Pattern"]["DaysOfWeek"][0], "Tuesday");
        assert_eq!(body["IsReminderOn"], false);
        assert!(body.get("IsOnlineMeeting").is_none());
        event.all_day = false;
        event.teams = true;
        event.repeat = None;
        let body = event_body(&event).unwrap();
        assert_eq!(body["OnlineMeetingProvider"], "TeamsForBusiness");
        assert!(body.get("Recurrence").is_none());

        let before = event.clone();
        assert_eq!(changes(&before, &event).unwrap(), json!({}));
        let edited = NewEvent {
            subject: "Design review v2".into(),
            teams: false,
            ..event
        };
        // The new subject goes; turning Teams off can't, so it is not sent.
        assert_eq!(
            changes(&before, &edited).unwrap(),
            json!({"Subject": "Design review v2"})
        );
    }

    #[test]
    fn drops_the_teams_join_block() {
        let line = "_".repeat(40);
        let body = format!(
            "<p>Agenda: demo</p><div>{line}</div><div>Microsoft Teams meeting<br>Join: https://teams</div><div>{line}</div><p>Thanks</p>"
        );
        let note = crate::html::plain(&crate::html::render(&without_teams_block(&body)));
        assert!(
            note.contains("Agenda: demo") && note.contains("Thanks"),
            "{note}"
        );
        assert!(!note.contains("Teams") && !note.contains('_'), "{note}");
        assert_eq!(without_teams_block(&format!("Hi {line} Join")), "Hi ");
        assert_eq!(without_teams_block("plain"), "plain");
    }

    #[test]
    fn quotes_search_terms() {
        assert_eq!(search_term(" offerte \"Feka\" "), "\"offerte  Feka\"");
        assert_eq!(encode(&search_term("a b")), "%22a%20b%22");
    }

    #[test]
    fn encodes_base64_ids() {
        assert_eq!(encode("AAMk/a+b=="), "AAMk%2Fa%2Bb%3D%3D");
    }

    #[test]
    fn reads_rest_messages() {
        rust_i18n::set_locale("nl");
        let mail: Mail = serde_json::from_value(json!({
            "Id": "x", "Subject": null, "IsRead": false, "ReceivedDateTime": "2026-12-20T00:00:26Z",
            "Flag": {"FlagStatus": "Flagged"},
            "From": {"EmailAddress": {"Name": null, "Address": "hans@example.com"}}
        }))
        .unwrap();
        assert_eq!(
            (mail.subject().as_ref(), mail.sender().as_ref()),
            ("(geen onderwerp)", "hans@example.com")
        );
        assert!(mail.received_at().is_some());
        let mut mail = mail;
        assert!(mail.flagged());
        mail.set_flagged(false);
        assert!(!mail.flagged());
        assert!(is_login_page(
            "https://login.microsoftonline.com/common/oauth2"
        ));
        assert!(!is_login_page(
            "https://login.microsoftonline.com.evil.example/"
        ));
    }
}
