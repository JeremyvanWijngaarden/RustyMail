//! The calendar from the design: a sidebar with a small month and the calendars, a time grid, and the open event.

use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use rust_i18n::t;

use gpui::{
    AnyElement, Context, CursorStyle, Div, ElementId, FontWeight, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, SharedString, Stateful, Window, div, prelude::*, px, relative,
};

use crate::outlook::{self, Calendar, Event, NewEvent};
use crate::style::{self, Color, Colors, MONO, icon, icons};
use crate::ui::{Root, empty_pane, hline, icon_button, on, outline_button, vline};
use crate::{App, Field, Message, Recipients, View, compose, mail};

/// Pixels per hour in the time grid.
const HOUR: f32 = 68.0;
/// Width of the hour labels left of the grid.
const GUTTER: f32 = 56.0;
pub const GRID: &str = "calendar-grid";
/// The grid opens scrolled to 08:00, where the working day starts.
pub const OPENS_AT: f32 = 8.0 * HOUR;
/// The title field of a new event, focused when the card or form opens.
pub const DRAFT_TITLE: &str = "draft-title";
const REPEATS: [Option<&str>; 4] = [None, Some("Daily"), Some("Weekly"), Some("AbsoluteMonthly")];
const REMINDERS: [Option<u32>; 5] = [None, Some(5), Some(15), Some(30), Some(60)];
const SHOW_AS: [&str; 3] = ["Busy", "Tentative", "Free"];

/// How many days the grid shows, as the tabs in the design.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Range {
    Day,
    #[default]
    WorkWeek,
    Week,
    Month,
}

impl Range {
    pub fn first(self, day: NaiveDate) -> NaiveDate {
        match self {
            Range::Day => day,
            Range::Month => outlook::monday_of(outlook::first_of_month(day)),
            _ => outlook::monday_of(day),
        }
    }

    fn count(self) -> u64 {
        match self {
            Range::Day => 1,
            Range::WorkWeek => 5,
            Range::Week => 7,
            Range::Month => 42,
        }
    }

    /// Where the previous or next button goes from `day`.
    fn shift(self, day: NaiveDate, forward: bool) -> NaiveDate {
        let moved = match (self, forward) {
            (Range::Month, true) => day.checked_add_months(Months::new(1)),
            (Range::Month, false) => day.checked_sub_months(Months::new(1)),
            (Range::Day, true) => day.checked_add_days(Days::new(1)),
            (Range::Day, false) => day.checked_sub_days(Days::new(1)),
            (_, true) => day.checked_add_days(Days::new(7)),
            (_, false) => day.checked_sub_days(Days::new(7)),
        };
        moved.unwrap_or(day)
    }

    /// The days to load for `day`: its whole week, or the six weeks the month shows.
    pub fn loads(self, day: NaiveDate) -> (NaiveDate, u64) {
        match self {
            Range::Month => (self.first(day), 42),
            _ => (outlook::monday_of(day), 7),
        }
    }
}

/// A slot being dragged out in the grid, in pixels from midnight.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    pub date: NaiveDate,
    pub from: f32,
    pub to: f32,
}

impl Drag {
    /// (start, end) in minutes, on quarter hours; a click alone makes half an hour.
    pub fn minutes(self) -> (u32, u32) {
        let minute = |y: f32| (y.max(0.0) / HOUR * 60.0) as u32;
        let (top, bottom) = (
            minute(self.from.min(self.to)),
            minute(self.from.max(self.to)),
        );
        let start = (top / 15 * 15).min(24 * 60 - 30);
        let end = bottom.div_ceil(15) * 15;
        (start, end.max(start + 30).min(24 * 60))
    }
}

/// A new event being filled in: the small card beside the grid, or the full form.
pub struct Draft {
    /// The card beside a dragged slot; `false` is the full form.
    pub quick: bool,
    pub title: String,
    /// dd-mm-yyyy, as typed.
    pub date: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub teams: bool,
    pub location: String,
    pub attendees: Recipients,
    pub description: String,
    repeat: usize,
    reminder: usize,
    show_as: usize,
    calendar: usize,
    pub saving: bool,
    /// When editing: the event's id and the form as it was opened, so only changes are sent.
    pub editing: Option<(String, NewEvent)>,
    /// Editing one of a series: its pattern can't be changed here.
    recurring: bool,
}

#[derive(Debug, Clone)]
pub enum Edit {
    Title(String),
    Date(String),
    Start(String),
    End(String),
    AllDay(bool),
    Teams(bool),
    Location(String),
    Description(String),
    NextRepeat,
    NextReminder,
    NextShowAs,
    Calendar(usize),
    /// From the card to the full form.
    Expand,
}

impl Draft {
    /// From `start` to `end` minutes after midnight on `day`.
    pub fn new(day: NaiveDate, start: u32, end: u32, quick: bool) -> Self {
        let time = |minutes: u32| {
            let minutes = minutes.min(24 * 60 - 1);
            format!("{:02}:{:02}", minutes / 60, minutes % 60)
        };
        Draft {
            quick,
            title: String::new(),
            date: day.format("%d-%m-%Y").to_string(),
            start: time(start),
            end: time(end),
            all_day: false,
            teams: false,
            location: String::new(),
            attendees: Recipients::default(),
            description: String::new(),
            repeat: 0,
            reminder: 2,
            show_as: 0,
            calendar: 0,
            saving: false,
            editing: None,
            recurring: false,
        }
    }

    /// The form filled in from an event you organize; `None` when its times don't fit it,
    /// like a meeting past midnight.
    pub fn from_event(
        event: &Event,
        detail: &outlook::EventDetail,
        calendars: &[Calendar],
    ) -> Option<Self> {
        let (start, end) = (
            event.starts_at()?.naive_local(),
            event.ends_at()?.naive_local(),
        );
        let minutes = |at: NaiveDateTime| at.hour() * 60 + at.minute();
        let mut draft = Draft::new(start.date(), minutes(start), minutes(end), false);
        draft.title = event.title().to_owned();
        draft.all_day = event.is_all_day;
        draft.teams = detail.join_url.is_some();
        draft.location = event.location().to_owned();
        draft.attendees.chips = detail.addresses.clone();
        draft.description = crate::html::plain(&detail.note);
        let reminder = event
            .is_reminder_on
            .then_some(event.reminder_minutes_before_start);
        draft.reminder = REMINDERS.iter().position(|&r| r == reminder).unwrap_or(0);
        draft.show_as = SHOW_AS
            .iter()
            .position(|&kind| kind == event.show_as)
            .unwrap_or(0);
        draft.calendar = event.calendar;
        draft.recurring = event.recurring();
        let before = draft.to_event(calendars).ok()?;
        draft.editing = Some((event.id.clone(), before));
        Some(draft)
    }

    pub fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Title(title) => self.title = title,
            Edit::Date(date) => self.date = date,
            Edit::Start(start) => self.start = start,
            Edit::End(end) => self.end = end,
            Edit::AllDay(all_day) => self.all_day = all_day,
            Edit::Teams(teams) => self.teams = teams,
            Edit::Location(location) => self.location = location,
            Edit::Description(action) => self.description = action,
            Edit::NextRepeat => self.repeat = (self.repeat + 1) % REPEATS.len(),
            Edit::NextReminder => self.reminder = (self.reminder + 1) % REMINDERS.len(),
            Edit::NextShowAs => self.show_as = (self.show_as + 1) % SHOW_AS.len(),
            Edit::Calendar(index) => self.calendar = index,
            Edit::Expand => self.quick = false,
        }
    }

    /// Start and end in local time; the error says what to fix.
    pub fn times(&self) -> Result<(NaiveDateTime, NaiveDateTime), String> {
        let date = NaiveDate::parse_from_str(self.date.trim(), "%d-%m-%Y")
            .map_err(|_| t!("event.bad_date").to_string())?;
        if self.all_day {
            let next = date
                .succ_opt()
                .ok_or_else(|| t!("event.bad_date").to_string())?;
            return Ok((date.and_time(NaiveTime::MIN), next.and_time(NaiveTime::MIN)));
        }
        let time = |typed: &str| {
            NaiveTime::parse_from_str(typed.trim(), "%H:%M")
                .map_err(|_| t!("event.bad_time").to_string())
        };
        let (start, end) = (
            date.and_time(time(&self.start)?),
            date.and_time(time(&self.end)?),
        );
        if end <= start {
            return Err(t!("event.end_before_start").into());
        }
        Ok((start, end))
    }

    pub fn to_event(&self, calendars: &[Calendar]) -> Result<NewEvent, String> {
        let (start, end) = self.times()?;
        let calendar = calendars
            .get(self.calendar)
            .ok_or_else(|| t!("event.no_calendar").to_string())?;
        Ok(NewEvent {
            calendar: calendar.id.clone(),
            subject: self.title.trim().to_owned(),
            start,
            end,
            all_day: self.all_day,
            teams: self.teams,
            location: if self.teams {
                String::new()
            } else {
                self.location.trim().to_owned()
            },
            attendees: self.attendees.all()?,
            description: self.description.trim_end().to_owned(),
            repeat: REPEATS[self.repeat],
            reminder: REMINDERS[self.reminder],
            show_as: SHOW_AS[self.show_as],
        })
    }

    /// "1 h 30", shown after the times.
    fn duration(&self) -> String {
        match self.times() {
            Ok((start, end)) if !self.all_day => {
                let minutes = (end - start).num_minutes();
                match (minutes / 60, minutes % 60) {
                    (0, minutes) => t!("event.minutes", minutes = minutes).into(),
                    (hours, 0) => t!("event.hours", hours = hours).into(),
                    (hours, minutes) => {
                        format!("{} {minutes:02}", t!("event.hours", hours = hours))
                    }
                }
            }
            _ => String::new(),
        }
    }

    /// "Vandaag · ma 21 dec · 15:00 – 16:30".
    fn when(&self) -> String {
        match self.times() {
            Ok((start, end)) => {
                let day = outlook::agenda_day(start.date(), Local::now().date_naive());
                if self.all_day {
                    format!("{day} · {}", t!("calendar.all_day"))
                } else {
                    format!(
                        "{day} · {} – {}",
                        start.format("%H:%M"),
                        end.format("%H:%M")
                    )
                }
            }
            Err(error) => error,
        }
    }
}

fn visible(app: &App) -> impl Iterator<Item = &Event> {
    app.events
        .iter()
        .filter(|event| !app.hidden_calendars.contains(&event.calendar))
}

/// Which part of an event is being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    /// The whole event moves, to another time or day.
    Body,
    /// The start changes.
    Top,
    /// The end changes.
    Bottom,
}

/// An event being dragged: where the pointer was first seen in the grid, and where it is now.
#[derive(Debug, Clone)]
pub struct Move {
    pub event: String,
    pub part: Part,
    pub anchor: Option<(NaiveDate, f32)>,
    pub at: Option<(NaiveDate, f32)>,
}

/// The event being dragged and where it would land, in local time.
pub fn moved(app: &App) -> Option<(&Event, NaiveDateTime, NaiveDateTime)> {
    let moving = app.moving.as_ref()?;
    let event = app.events.iter().find(|event| event.id == moving.event)?;
    let (start, end) = (
        event.starts_at()?.naive_local(),
        event.ends_at()?.naive_local(),
    );
    let (days, minutes) = match (moving.anchor, moving.at) {
        (Some((from_day, from_y)), Some((to_day, to_y))) => {
            let minutes = ((to_y - from_y) / HOUR * 60.0 / 15.0).round() as i64 * 15;
            ((to_day - from_day).num_days(), minutes)
        }
        _ => (0, 0),
    };
    let (start, end) = shifted(start, end, moving.part, days, minutes);
    Some((event, start, end))
}

/// New times after dragging `part` by `days` and `minutes`; at least a quarter of an hour stays.
fn shifted(
    start: NaiveDateTime,
    end: NaiveDateTime,
    part: Part,
    days: i64,
    minutes: i64,
) -> (NaiveDateTime, NaiveDateTime) {
    let quarter = chrono::Duration::minutes(15);
    let by = chrono::Duration::minutes(minutes);
    match part {
        Part::Body => {
            let by = chrono::Duration::days(days) + by;
            (start + by, end + by)
        }
        Part::Top => ((start + by).min(end - quarter), end),
        Part::Bottom => (start, (end + by).max(start + quarter)),
    }
}

/// Side by side for overlapping events: (lane, lanes in its group) per (start, end), in order of start.
fn lanes(spans: &[(u32, u32)]) -> Vec<(usize, usize)> {
    let mut placed = vec![(0, 1); spans.len()];
    let mut group_start = 0;
    let mut lane_ends: Vec<u32> = Vec::new();
    let mut group_end = 0;
    for (index, &(start, end)) in spans.iter().enumerate() {
        if start >= group_end && index > 0 {
            for slot in &mut placed[group_start..index] {
                slot.1 = lane_ends.len();
            }
            group_start = index;
            lane_ends.clear();
        }
        let lane = match lane_ends.iter().position(|&lane_end| lane_end <= start) {
            Some(free) => {
                lane_ends[free] = end;
                free
            }
            None => {
                lane_ends.push(end);
                lane_ends.len() - 1
            }
        };
        placed[index].0 = lane;
        group_end = if index == group_start {
            end
        } else {
            group_end.max(end)
        };
    }
    for slot in &mut placed[group_start..] {
        slot.1 = lane_ends.len().max(1);
    }
    placed
}

/// (background, text) of an event in the calendar it belongs to.
fn tint(c: Colors, event: &Event) -> (Color, Color) {
    if event.is_cancelled {
        (c.panel2, c.muted)
    } else {
        c.events[event.calendar % c.events.len()]
    }
}

const DRAFT_DATE: &str = "draft-date";
const DRAFT_START: &str = "draft-start";
const DRAFT_END: &str = "draft-end";
const DRAFT_LOCATION: &str = "draft-location";
const DRAFT_DESCRIPTION: &str = "draft-description";
const ATTENDEES: &str = "attendees";

/// The text fields of the card and the form; Enter in a one-line field saves the event.
pub fn bind(root: &mut Root, cx: &mut Context<Root>) {
    let save = Some(Message::SaveDraft);
    root.bind(
        cx,
        (DRAFT_TITLE, t!("event.title_placeholder").into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.title),
        |typed| Message::Draft(Edit::Title(typed)),
        save.clone(),
    );
    root.bind(
        cx,
        (DRAFT_DATE, t!("event.date_hint").into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.date),
        |typed| Message::Draft(Edit::Date(typed)),
        save.clone(),
    );
    root.bind(
        cx,
        (DRAFT_START, "09:00".into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.start),
        |typed| Message::Draft(Edit::Start(typed)),
        save.clone(),
    );
    root.bind(
        cx,
        (DRAFT_END, "10:00".into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.end),
        |typed| Message::Draft(Edit::End(typed)),
        save.clone(),
    );
    root.bind(
        cx,
        (DRAFT_LOCATION, t!("event.in_person_hint").into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.location),
        |typed| Message::Draft(Edit::Location(typed)),
        save,
    );
    root.bind(
        cx,
        (DRAFT_DESCRIPTION, String::new(), true),
        |app| app.draft.as_ref().map(|draft| &draft.description),
        |typed| Message::Draft(Edit::Description(typed)),
        None,
    );
    root.bind(
        cx,
        (ATTENDEES, t!("compose.address_hint").into(), false),
        |app| app.draft.as_ref().map(|draft| &draft.attendees.typing),
        |typed| Message::RecipientInput(Field::Attendees, typed),
        Some(Message::CommitRecipient(Field::Attendees)),
    );
}

/// A filled accent button; faded without a message.
fn accent_button(
    id: impl Into<ElementId>,
    on_press: Option<Message>,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(c.accent)
        .text_color(c.on_accent)
        .font_weight(FontWeight::SEMIBOLD);
    match on_press {
        Some(message) => button
            .cursor_pointer()
            .hover(|button| button.opacity(0.88))
            .on_click(on(cx, message)),
        None => button.opacity(0.6),
    }
}

/// A button that is only its muted content until hovered.
fn plain_button(
    id: impl Into<ElementId>,
    message: Message,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .rounded(px(8.))
        .text_color(c.muted)
        .cursor_pointer()
        .hover(|button| button.bg(c.panel2))
        .on_click(on(cx, message))
}

/// An outlined button around content of its own; without a message it does nothing.
fn outlined(
    id: impl Into<ElementId>,
    on_press: Option<Message>,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel);
    match on_press {
        Some(message) => button
            .cursor_pointer()
            .hover(|button| button.bg(c.panel2))
            .on_click(on(cx, message)),
        None => button.text_color(c.muted),
    }
}

/// The new-event card and dialog: a raised panel with a shadow.
fn floating(c: Colors, background: Color, radius: f32) -> Div {
    div()
        .rounded(px(radius))
        .border_1()
        .border_color(c.line)
        .bg(background)
        .shadow_lg()
}

/// A key's name in a small box, like "Esc".
fn key_hint(name: &'static str, c: Colors) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel2)
        .text_size(px(11.))
        .font_family(MONO)
        .text_color(c.muted)
        .child(name)
}

/// A line between columns that takes the height of its row.
fn rule(c: Colors) -> Div {
    div().w(px(1.)).flex_none().bg(c.line)
}

fn sidebar(app: &App, c: Colors, cx: &mut Context<Root>) -> Div {
    let new_event = accent_button("new-event", Some(Message::NewEvent), c, cx)
        .h(px(38.))
        .px(px(12.))
        .child(icon(icons::PLUS, 16.0, c.on_accent))
        .child(t!("calendar.new_event").to_string());

    let month = app.month;
    let month_head = div()
        .flex_none()
        .flex()
        .items_center()
        .mt(px(16.))
        .pt(px(2.))
        .pb(px(8.))
        .pl(px(4.))
        .child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{} {}", outlook::long_month(month), month.year())),
        )
        .child(icon_button(
            "previous-month",
            icons::CHEVRON_LEFT,
            t!("calendar.previous_month"),
            month
                .checked_sub_months(Months::new(1))
                .map(Message::ShowMonth),
            c,
            cx,
        ))
        .child(icon_button(
            "next-month",
            icons::CHEVRON_RIGHT,
            t!("calendar.next_month"),
            month
                .checked_add_months(Months::new(1))
                .map(Message::ShowMonth),
            c,
            cx,
        ));

    let calendars: Vec<_> = app
        .calendars
        .iter()
        .enumerate()
        .map(|(index, calendar)| {
            let check = div().size(px(14.)).flex_none().rounded(px(4.));
            let check = if app.hidden_calendars.contains(&index) {
                check.border_1().border_color(c.line)
            } else {
                check
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(style::SWATCHES[index % style::SWATCHES.len()])
                    .child(icon(icons::CHECK, 10.0, style::hex(0xFFFFFF)))
            };
            div()
                .id(("calendar", index))
                .h(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|row| row.bg(c.sel))
                .on_click(on(cx, Message::ToggleCalendar(index)))
                .child(check)
                .child(div().min_w_0().truncate().child(calendar.name.clone()))
        })
        .collect();

    div()
        .w(px(260.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .px(px(12.))
        .py(px(14.))
        .bg(c.panel2)
        .child(new_event)
        .child(month_head)
        .child(mini_month(app, c, cx))
        .child(
            div()
                .flex_none()
                .pt(px(22.))
                .px(px(10.))
                .pb(px(6.))
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(t!("calendar.my_calendars").to_string()),
        )
        .child(
            div()
                .id("calendars")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(calendars),
        )
}

/// The month with week numbers: today filled, the days the grid shows tinted.
fn mini_month(app: &App, c: Colors, cx: &mut Context<Root>) -> Div {
    let today = Local::now().date_naive();
    let first_shown = app.range.first(app.day);
    let last_shown = first_shown + Days::new(app.range.count() - 1);
    let label = |value: String| {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .font_family(MONO)
            .text_color(c.muted)
            .child(value)
    };
    let days: Vec<_> = t!("date.days")
        .split(',')
        .map(|day| label(day.to_owned()))
        .collect();
    let head = div()
        .flex()
        .gap(px(2.))
        .child(label(t!("calendar.week_short").into()))
        .children(days);
    let mut weeks = div().flex_none().flex().flex_col().gap(px(2.)).child(head);

    let mut monday = outlook::monday_of(app.month);
    while monday.month() == app.month.month() || monday < app.month {
        let mut week = div()
            .flex()
            .gap(px(2.))
            .child(label(monday.iso_week().week().to_string()).h(px(26.)));
        for offset in 0..7 {
            let day = monday + Days::new(offset);
            let (fill, color, bold) = if day == today {
                (Some(c.accent), c.on_accent, true)
            } else if app.range != Range::Month && (first_shown..=last_shown).contains(&day) {
                (Some(c.accent_soft), c.text, false)
            } else if day.month() != app.month.month() {
                (None, c.muted, false)
            } else {
                (None, c.text, false)
            };
            week = week.child(
                div()
                    .id(("mini-day", day.num_days_from_ce() as usize))
                    .flex_1()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(color)
                    .when(bold, |cell| cell.font_weight(FontWeight::BOLD))
                    .map(|cell| match fill {
                        Some(fill) => cell.bg(fill),
                        None => cell.hover(|cell| cell.bg(c.sel)),
                    })
                    .cursor_pointer()
                    .on_click(on(cx, Message::GoTo(day)))
                    .child(day.day().to_string()),
            );
        }
        weeks = weeks.child(week);
        monday = monday + Days::new(7);
    }
    weeks
}

/// How far below midnight the pointer is: the day columns start where the scrolled content does.
fn grid_y(root: &Root, position: Point<Pixels>) -> f32 {
    let scroll = &root.grid_scroll;
    f32::from(position.y - scroll.bounds().top() - scroll.offset().y)
}

fn grid(root: &Root, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let today = Local::now().date_naive();
    let first = app.range.first(app.day);
    let dates: Vec<NaiveDate> = (0..app.range.count())
        .map(|i| first + Days::new(i))
        .collect();
    let last = dates[dates.len() - 1];
    let (previous, next) = match app.range {
        Range::Day => (t!("calendar.previous_day"), t!("calendar.next_day")),
        Range::Month => (t!("calendar.previous_month"), t!("calendar.next_month")),
        _ => (t!("calendar.previous"), t!("calendar.next")),
    };
    let (title, week) = match app.range {
        Range::Month => (
            format!("{} {}", outlook::long_month(app.day), app.day.year()),
            String::new(),
        ),
        _ => (
            outlook::range_title(first, last),
            t!("calendar.week_number", number = first.iso_week().week()).into(),
        ),
    };

    let tabs = [
        (Range::Day, t!("calendar.day")),
        (Range::WorkWeek, t!("calendar.work_week")),
        (Range::Week, t!("calendar.week")),
        (Range::Month, t!("calendar.month")),
    ]
    .map(|(range, label)| {
        let chosen = app.range == range;
        div()
            .id(("range", range as usize))
            .h(px(26.))
            .flex()
            .items_center()
            .px(px(10.))
            .rounded(px(6.))
            .text_size(px(12.5))
            .text_color(if chosen { c.text } else { c.muted })
            .when(chosen, |tab| {
                tab.bg(c.panel).font_weight(FontWeight::SEMIBOLD)
            })
            .cursor_pointer()
            .on_click(on(cx, Message::ShowRange(range)))
            .child(label.to_string())
    });
    let toolbar = div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .child(outline_button(
            "today",
            icons::CALENDAR,
            t!("calendar.today"),
            Some(Message::GoTo(today)),
            c,
            cx,
        ))
        .child(
            div()
                .flex()
                .child(icon_button(
                    "previous",
                    icons::CHEVRON_LEFT,
                    previous,
                    Some(Message::GoTo(app.range.shift(app.day, false))),
                    c,
                    cx,
                ))
                .child(icon_button(
                    "next",
                    icons::CHEVRON_RIGHT,
                    next,
                    Some(Message::GoTo(app.range.shift(app.day, true))),
                    c,
                    cx,
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .whitespace_nowrap()
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .font_family(MONO)
                        .text_color(c.muted)
                        .child(week),
                ),
        )
        .child(div().flex_1())
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(2.))
                .p(px(2.))
                .rounded(px(8.))
                .border_1()
                .border_color(c.line)
                .bg(c.panel2)
                .children(tabs),
        );

    let pane = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .bg(c.panel)
        .child(toolbar)
        .child(hline(c));
    if app.range == Range::Month {
        return pane.child(month_view(app, &dates, c, cx));
    }

    // Every day column starts with a line, like the design's border-left.
    let mut day_head = div()
        .flex_none()
        .flex()
        .child(div().w(px(GUTTER)).flex_none());
    for &date in &dates {
        day_head = day_head.child(rule(c)).child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .py(px(8.))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_family(MONO)
                        .text_color(c.muted)
                        .child(outlook::weekday(date)),
                )
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if date == today { c.accent } else { c.text })
                        .child(date.day().to_string()),
                ),
        );
    }

    let all_day: Vec<&Event> = visible(app).filter(|event| event.is_all_day).collect();
    let mut all_day_row = div().flex_none().flex().child(
        div()
            .w(px(GUTTER))
            .flex_none()
            .flex()
            .justify_end()
            .pt(px(8.))
            .pr(px(8.))
            .pb(px(8.))
            .text_size(px(10.))
            .font_family(MONO)
            .text_color(c.muted)
            .child(t!("calendar.all_day").to_string()),
    );
    for &date in &dates {
        let chips = all_day.iter().filter(|event| {
            event.day().is_some_and(|start| start <= date)
                && event.last_day().is_some_and(|end| date <= end)
        });
        let chips: Vec<_> = chips
            .map(|event| {
                let (background, foreground) = tint(c, event);
                let open = app.event.as_ref() == Some(&event.id);
                div()
                    .id(event_id(event, date))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .rounded(px(6.))
                    .border_2()
                    .border_color(ring(c, open))
                    .bg(background)
                    .cursor_pointer()
                    .on_click(on(cx, Message::OpenEvent(event.id.clone())))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(foreground)
                            .child(event.subject().into_owned()),
                    )
            })
            .collect();
        all_day_row = all_day_row.child(rule(c)).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(4.))
                .children(chips),
        );
    }

    let total = HOUR * 24.0;
    let mut gutter = div()
        .relative()
        .w(px(GUTTER))
        .h(px(total))
        .flex_none()
        .children((1..24).map(|hour| {
            div()
                .absolute()
                .top(px(hour as f32 * HOUR - 7.0))
                .left_0()
                .w(px(GUTTER - 8.0))
                .flex()
                .justify_end()
                .text_size(px(10.5))
                .font_family(MONO)
                .text_color(c.muted)
                .child(format!("{hour:02}:00"))
        }));
    if let Some((_, start, _)) = moved(app) {
        gutter = gutter.child(
            div()
                .absolute()
                .left(px(4.))
                .top(px((start.hour() as f32 + start.minute() as f32 / 60.0)
                    * HOUR
                    - 9.0))
                .w(px(46.))
                .h(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(c.accent)
                .text_size(px(10.5))
                .text_color(c.on_accent)
                .child(start.format("%H:%M").to_string()),
        );
    }
    let mut days = div().relative().w_full().h(px(total)).flex().child(gutter);
    for &date in &dates {
        days = days.child(rule(c)).child(day_column(root, date, c, cx));
    }
    // The card floats beside its day, or before it where the grid ends.
    if let Some(draft) = app.draft.as_ref().filter(|draft| draft.quick)
        && let Ok((start, _)) = draft.times()
        && let Some(index) = dates.iter().position(|&date| date == start.date())
    {
        // shortcut: the width is the last frame's, so the card lags one frame behind a
        // resize; measure in a `canvas` if that ever shows.
        let width = f32::from(root.grid_scroll.bounds().size.width);
        let count = dates.len() as f32;
        let column_width = (width - GUTTER - count) / count;
        let left = GUTTER + index as f32 * (column_width + 1.0) + 1.0;
        let x = if left + column_width + 330.0 <= width {
            left + column_width + 10.0
        } else {
            (left - 330.0).max(0.0)
        };
        let y = (start.hour() as f32 + start.minute() as f32 / 60.0) * HOUR;
        days = days.child(
            quick_card(root, draft, c, cx)
                .absolute()
                .left(px(x))
                .top(px(y.min(total - 330.0))),
        );
    }
    let body = div()
        .id(GRID)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&root.grid_scroll)
        // Let go outside the grid: the drag ends where it was last seen, instead of sticking.
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|root, _, _, cx| {
                if root.app.drag.is_some() || root.app.moving.is_some() {
                    root.send(Message::GridRelease, cx)
                }
            }),
        )
        .child(days);

    let toast = moved(app).map(|(event, start, _)| move_toast(app, event, start, c));
    pane.child(day_head)
        .child(hline(c))
        .child(all_day_row)
        .child(hline(c))
        .child(body)
        .children(toast)
}

/// An event's element id on `date`: a long event is drawn once per day.
fn event_id(event: &Event, date: NaiveDate) -> ElementId {
    (
        SharedString::from(event.id.clone()),
        date.num_days_from_ce() as usize,
    )
        .into()
}

/// The border of an event: the accent when it is the open one.
fn ring(c: Colors, open: bool) -> Color {
    if open {
        c.accent
    } else {
        Color { a: 0.0, ..c.accent }
    }
}

/// "Moving Approval workflow test to do 13:00 · 2 attendees get an update", with Esc and Alt.
fn move_toast(app: &App, event: &Event, start: NaiveDateTime, c: Colors) -> Div {
    let key = |name: &'static str, label: String| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(key_hint(name, c))
            .child(div().text_size(px(12.)).text_color(c.muted).child(label))
    };
    let attendees = app
        .event_detail
        .as_ref()
        .filter(|(id, _)| *id == event.id)
        .map_or(0, |(_, detail)| detail.attendees.len().saturating_sub(1));
    let doing = match (app.alt_held, app.moving.as_ref().map(|moving| moving.part)) {
        (true, _) => t!("calendar.copying"),
        (_, Some(Part::Body)) => t!("calendar.moving"),
        _ => t!("calendar.resizing"),
    };
    let when = format!(
        "{} {}",
        outlook::weekday(start.date()),
        start.format("%H:%M")
    );
    let bold = |value: String| div().font_weight(FontWeight::BOLD).child(value);
    let parts = div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(icon(icons::CLOCK, 16.0, c.accent))
        .child(doing.to_string())
        .child(bold(style::clip(&event.subject(), 32)))
        .child(t!("calendar.move_to").to_string())
        .child(bold(when))
        .when(attendees > 0 && !app.alt_held, |parts| {
            parts.child(
                div()
                    .text_color(c.muted)
                    .child(t!("calendar.attendees_update", count = attendees).to_string()),
            )
        });
    let toast = floating(c, c.panel2, 12.0)
        .flex()
        .items_center()
        .gap(px(12.))
        .whitespace_nowrap()
        .pt(px(10.))
        .pr(px(12.))
        .pb(px(10.))
        .pl(px(14.))
        .child(parts)
        .child(key("Esc", t!("calendar.key_cancel").into()))
        .child(key("Alt", t!("calendar.key_copy").into()));
    div()
        .absolute()
        .bottom(px(20.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(toast)
}

/// The face of a block: its times and title, and its place when there is room.
fn event_face(
    event: &Event,
    start: NaiveDateTime,
    end: NaiveDateTime,
    height: f32,
    foreground: Color,
) -> Div {
    let soft = Color {
        a: 0.85,
        ..foreground
    };
    let title = |subject: String| {
        div()
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(foreground)
            .child(subject)
    };
    let time = |value: String| {
        div()
            .flex_none()
            .text_size(px(10.5))
            .font_family(MONO)
            .text_color(soft)
            .child(value)
    };
    if height < 40.0 {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(time(start.format("%H:%M").to_string()))
            .child(title(style::clip(&event.subject(), 34)).whitespace_nowrap())
    } else {
        div()
            .flex()
            .flex_col()
            .child(time(format!(
                "{}–{}",
                start.format("%H:%M"),
                end.format("%H:%M")
            )))
            .child(title(event.subject().into_owned()))
            // Below 90 px the title takes the room; a half-cut location line reads as a glitch.
            .when(height >= 90.0, |face| {
                face.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(soft)
                        .whitespace_nowrap()
                        .child(style::clip(event.location(), 34)),
                )
            })
    }
}

/// A press on an event's `part` starts dragging it, from where the pointer is.
fn grab(
    event: &Event,
    part: Part,
    date: NaiveDate,
    cx: &mut Context<Root>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    let id = event.id.clone();
    cx.listener(move |root, press: &MouseDownEvent, _, cx| {
        // Not for the column below, which would drag out a new slot, nor for the whole
        // event when this is one of its bars.
        cx.stop_propagation();
        root.send(Message::MoveStart(id.clone(), part), cx);
        root.send(Message::GridHover(date, grid_y(root, press.position)), cx);
    })
}

/// One day of the grid: hour lines behind, each timed event pinned at its time.
fn day_column(root: &Root, date: NaiveDate, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let minutes = |at: Option<chrono::DateTime<Local>>, fallback: u32| {
        at.map_or(fallback, |at| {
            if at.date_naive() == date {
                at.hour() * 60 + at.minute()
            } else {
                fallback
            }
        })
    };
    // shortcut: an event over midnight shows on its first day only, cut at 24:00.
    let events: Vec<&Event> = visible(app)
        .filter(|event| !event.is_all_day && event.day() == Some(date))
        .collect();
    let spans: Vec<(u32, u32)> = events
        .iter()
        .map(|event| {
            let start = minutes(event.starts_at(), 0);
            (start, minutes(event.ends_at(), 24 * 60).max(start + 15))
        })
        .collect();

    let weekend = date.weekday().number_from_monday() > 5;
    let mut column = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(HOUR * 24.0))
        .bg(if weekend { c.panel2 } else { c.panel })
        .when(app.moving.is_some(), |column| {
            column.cursor(CursorStyle::ClosedHand)
        })
        // Only a drag needs to follow the pointer; a press says itself where it is.
        .on_mouse_move(cx.listener(move |root, moved: &MouseMoveEvent, _, cx| {
            if root.app.drag.is_some() || root.app.moving.is_some() {
                root.send(Message::GridHover(date, grid_y(root, moved.position)), cx)
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, press: &MouseDownEvent, _, cx| {
                root.send(Message::GridHover(date, grid_y(root, press.position)), cx);
                root.send(Message::GridPress, cx)
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|root, _, _, cx| root.send(Message::GridRelease, cx)),
        )
        .children((0..24).map(|hour| {
            div()
                .absolute()
                .top(px(hour as f32 * HOUR))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(c.line)
        }));

    for ((event, &(start, end)), (lane, lanes)) in events.iter().zip(&spans).zip(lanes(&spans)) {
        let height = ((end - start) as f32 / 60.0 * HOUR - 3.0).max(20.0);
        let (background, foreground) = tint(c, event);
        let local = |at: Option<chrono::DateTime<Local>>| at.map(|at| at.naive_local());
        let (Some(from), Some(to)) = (local(event.starts_at()), local(event.ends_at())) else {
            continue;
        };
        let moving = app
            .moving
            .as_ref()
            .is_some_and(|moving| moving.event == event.id);
        let open = app.event.as_ref() == Some(&event.id);
        let hovered = app.hovered_event.as_ref() == Some(&event.id) && app.moving.is_none();
        let draggable = event.is_organizer && !event.is_cancelled;
        let (ring, ring_width) = if open {
            (c.accent, 2.0)
        } else if hovered && draggable {
            (foreground, 1.0)
        } else {
            (foreground, 0.0)
        };
        // The event stays faint at its old place while its ghost moves.
        let background = if moving {
            Color {
                a: 0.35,
                ..background
            }
        } else {
            background
        };
        let handle = |part: Part, cx: &mut Context<Root>| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(8.))
                .flex()
                .justify_center()
                .cursor_ns_resize()
                .on_mouse_down(MouseButton::Left, grab(event, part, date, cx))
                .child(div().w(px(22.)).h(px(6.)).rounded(px(3.)).bg(foreground))
        };
        let id = event.id.clone();
        let block = div()
            .id(event_id(event, date))
            .relative()
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .rounded(px(6.))
            .bg(background)
            // The border takes room in the box, so the padding gives it back.
            .border_color(ring)
            .map(|block| match ring_width {
                2.0 => block.border_2(),
                1.0 => block.border_1(),
                _ => block,
            })
            .px(px(8.0 - ring_width))
            .map(|block| match height < 40.0 {
                true => block.flex().items_center(),
                false => block.py(px(5.0 - ring_width)),
            })
            .cursor(match (app.moving.is_some(), draggable) {
                (true, _) => CursorStyle::ClosedHand,
                (_, true) => CursorStyle::OpenHand,
                _ => CursorStyle::PointingHand,
            })
            .on_hover(cx.listener(move |root, hovered: &bool, _, cx| {
                if *hovered {
                    root.send(Message::HoverEvent(Some(id.clone())), cx)
                } else if root.app.hovered_event.as_ref() == Some(&id) {
                    // The next event may have been entered first: only leave this one.
                    root.send(Message::HoverEvent(None), cx)
                }
            }))
            .on_mouse_down(MouseButton::Left, grab(event, Part::Body, date, cx))
            .child(event_face(event, from, to, height, foreground))
            .when(hovered && draggable, |block| {
                block
                    .child(handle(Part::Top, cx).top_0())
                    .child(handle(Part::Bottom, cx).bottom_0())
            });
        // Overlapping events share the width: 4 px beside the day's edges, 2 px between them.
        column = column.child(
            div()
                .absolute()
                .top(px(start as f32 / 60.0 * HOUR + 1.0))
                .left(relative(lane as f32 / lanes as f32))
                .w(relative(1.0 / lanes as f32))
                .pl(px(if lane == 0 { 4. } else { 1. }))
                .pr(px(if lane + 1 == lanes { 4. } else { 1. }))
                .child(block),
        );
    }

    let dragged = app.drag.filter(|drag| drag.date == date).map(Drag::minutes);
    let drafted = app
        .draft
        .as_ref()
        .filter(|draft| draft.quick && !draft.all_day)
        .and_then(|draft| draft.times().ok())
        .filter(|(start, _)| start.date() == date)
        .map(|(start, end)| {
            let minutes = |at: NaiveDateTime| at.hour() * 60 + at.minute();
            (minutes(start), minutes(end))
        });
    if let Some((start, end)) = dragged.or(drafted) {
        let title = app.draft.as_ref().map_or("", |draft| draft.title.as_str());
        column = column.child(
            div()
                .absolute()
                .top(px(start as f32 / 60.0 * HOUR + 1.0))
                .left_0()
                .right_0()
                .px(px(4.))
                .child(
                    div()
                        .h(px((end - start) as f32 / 60.0 * HOUR - 3.0))
                        .px(px(6.))
                        .py(px(3.))
                        .overflow_hidden()
                        .rounded(px(6.))
                        .border_2()
                        .border_color(c.accent)
                        .bg(Color {
                            a: 0.14,
                            ..c.accent
                        })
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_owned()),
                ),
        );
    }

    if let Some((event, start, end)) = moved(app).filter(|(_, start, _)| start.date() == date) {
        let (background, foreground) = tint(c, event);
        let minutes = |at: NaiveDateTime| (at.hour() * 60 + at.minute()) as f32;
        let top = minutes(start) / 60.0 * HOUR;
        let bottom = if end.date() > date {
            HOUR * 24.0
        } else {
            minutes(end) / 60.0 * HOUR
        };
        let height = (bottom - top - 3.0).max(20.0);
        let label = format!(
            "{} {} – {}",
            outlook::weekday(date),
            start.format("%H:%M"),
            end.format("%H:%M")
        );
        column = column
            .child(
                div()
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(c.accent),
            )
            .child(
                div()
                    .absolute()
                    .top(px(top + 1.0))
                    .left_0()
                    .right_0()
                    .px(px(4.))
                    .child(
                        div()
                            .h(px(height))
                            .px(px(6.))
                            .map(|ghost| match height < 40.0 {
                                true => ghost.flex().items_center(),
                                false => ghost.py(px(3.)),
                            })
                            .overflow_hidden()
                            .rounded(px(6.))
                            .border_2()
                            .border_color(c.accent)
                            .bg(background)
                            .shadow_lg()
                            .child(event_face(event, start, end, height, foreground)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top(px((top - 29.0).max(0.0)))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(c.accent)
                    .text_size(px(11.))
                    .text_color(c.on_accent)
                    .whitespace_nowrap()
                    .child(label),
            );
    }
    column
}

/// Six weeks of the month, each day with its first events and a count of the rest.
fn month_view(app: &App, dates: &[NaiveDate], c: Colors, cx: &mut Context<Root>) -> Div {
    const SHOWN: usize = 3;
    let today = Local::now().date_naive();
    let head: Vec<_> = t!("date.days")
        .split(',')
        .map(|day| {
            div()
                .flex_1()
                .px(px(10.))
                .py(px(8.))
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(day.to_owned())
        })
        .collect();
    let mut weeks = div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(div().flex_none().flex().children(head))
        .child(hline(c));
    for week in dates.chunks(7) {
        let mut cells = div().flex_1().min_h_0().flex();
        for (index, &date) in week.iter().enumerate() {
            let key = date.num_days_from_ce() as usize;
            let mut events: Vec<&Event> = visible(app)
                .filter(|event| {
                    if event.is_all_day {
                        event.day().is_some_and(|start| start <= date)
                            && event.last_day().is_some_and(|end| date <= end)
                    } else {
                        event.day() == Some(date)
                    }
                })
                .collect();
            events.sort_by_key(|event| (!event.is_all_day, event.starts_at()));
            let number = div()
                .id(("month-day", key))
                .size(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(11.))
                .text_size(px(12.))
                .cursor_pointer()
                .on_click(on(cx, Message::OpenDay(date)))
                .map(|number| {
                    if date == today {
                        number
                            .bg(c.accent)
                            .text_color(c.on_accent)
                            .font_weight(FontWeight::BOLD)
                    } else if date.month() == app.day.month() {
                        number.hover(|number| number.bg(c.panel2))
                    } else {
                        number
                            .text_color(c.muted)
                            .hover(|number| number.bg(c.panel2))
                    }
                })
                .child(date.day().to_string());
            let weekend = date.weekday().number_from_monday() > 5;
            let mut cell = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(2.))
                .p(px(6.))
                .overflow_hidden()
                .bg(if weekend { c.panel2 } else { c.panel })
                .child(number);
            for event in events.iter().take(SHOWN) {
                let (background, foreground) = tint(c, event);
                let time = event
                    .starts_at()
                    .filter(|_| !event.is_all_day)
                    .map(|at| at.format("%H:%M").to_string())
                    .unwrap_or_default();
                let open = app.event.as_ref() == Some(&event.id);
                cell = cell.child(
                    div()
                        .id(event_id(event, date))
                        .w_full()
                        .h(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(4.))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(ring(c, open))
                        .bg(background)
                        .cursor_pointer()
                        .on_click(on(cx, Message::OpenEvent(event.id.clone())))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .font_family(MONO)
                                .text_color(Color {
                                    a: 0.85,
                                    ..foreground
                                })
                                .child(time),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(foreground)
                                .child(event.subject().into_owned()),
                        ),
                );
            }
            if events.len() > SHOWN {
                cell = cell.child(
                    plain_button(("more", key), Message::OpenDay(date), c, cx)
                        .px(px(6.))
                        .text_size(px(11.))
                        .child(t!("calendar.more", count = events.len() - SHOWN).to_string()),
                );
            }
            if index > 0 {
                cells = cells.child(rule(c));
            }
            cells = cells.child(cell);
        }
        weeks = weeks.child(cells).child(hline(c));
    }
    weeks
}

/// An on/off switch: accent when on, a line colour when off.
fn switch(
    id: &'static str,
    is_on: bool,
    edit: fn(bool) -> Edit,
    c: Colors,
    cx: &mut Context<Root>,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(44.))
        .h(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .when(is_on, |track| track.justify_end())
        .p(px(2.))
        .rounded_full()
        .bg(if is_on { c.accent } else { c.line })
        .cursor_pointer()
        .on_click(on(cx, Message::Draft(edit(!is_on))))
        .child(div().size(px(18.)).rounded_full().bg(style::hex(0xFFFFFF)))
}

fn attendees(root: &Root, draft: &Draft, c: Colors, cx: &mut Context<Root>) -> Div {
    div()
        .w_full()
        .px(px(8.))
        .py(px(2.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel2)
        .child(compose::recipients(
            root,
            Field::Attendees,
            ATTENDEES,
            &draft.attendees,
            !draft.saving,
            c,
            cx,
        ))
}

/// The accent-tinted square with the camera, beside a line about Teams.
fn teams_badge(c: Colors) -> Div {
    div()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(c.accent_soft)
        .child(icon(icons::VIDEO, 16.0, c.accent))
}

/// A semibold line over a muted hint.
fn titled(label: String, hint: String, c: Colors) -> Div {
    div()
        .min_w_0()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
        .child(div().text_size(px(11.5)).text_color(c.muted).child(hint))
}

/// The small card from the drag-to-create design: title, when, Teams, people.
fn quick_card(root: &Root, draft: &Draft, c: Colors, cx: &mut Context<Root>) -> Div {
    let teams = floating(c, c.panel, 9.0)
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(8.))
        .child(teams_badge(c))
        .child(
            titled(
                t!("event.teams").into(),
                t!("event.join_link_short").into(),
                c,
            )
            .flex_1(),
        )
        .child(switch("quick-teams", draft.teams, Edit::Teams, c, cx));
    let actions = div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            plain_button("more-options", Message::Draft(Edit::Expand), c, cx)
                .px(px(4.))
                .py(px(6.))
                .text_size(px(12.5))
                .text_color(c.accent)
                .child(t!("event.more").to_string()),
        )
        .child(div().flex_1())
        .child(
            plain_button("cancel-draft", Message::DiscardDraft, c, cx)
                .h(px(32.))
                .px(px(12.))
                .child(t!("event.cancel").to_string()),
        )
        .child(
            accent_button(
                "save-draft",
                (!draft.saving).then_some(Message::SaveDraft),
                c,
                cx,
            )
            .h(px(32.))
            .px(px(14.))
            .child(t!("event.save").to_string()),
        );
    floating(c, c.panel2, 12.0)
        .w(px(320.))
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        // A press on the card is not a press on the grid under it.
        .occlude()
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::BOLD)
                .child(root.field(DRAFT_TITLE)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.5))
                .text_color(c.muted)
                .child(icon(icons::CLOCK, 15.0, c.muted))
                .child(draft.when()),
        )
        .child(teams)
        .child(attendees(root, draft, c, cx))
        .child(actions)
}

/// The full new-event form from the design.
fn dialog(root: &Root, draft: &Draft, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let section = |label: String, content: Div| {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().text_size(px(11.)).text_color(c.muted).child(label))
            .child(content)
    };
    let field = || {
        div()
            .h(px(38.))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel2)
    };
    let bare = |name: &str| div().min_w_0().overflow_hidden().child(root.field(name));
    // All day has no times to type: they are shown, not edited.
    let time = |name: &str, value: &String| match draft.all_day {
        true => div().w(px(46.)).text_color(c.muted).child(value.clone()),
        false => bare(name).w(px(46.)),
    };

    let calendar = app.calendars.get(draft.calendar);
    let calendar_button = outlined(
        "draft-calendar",
        (app.calendars.len() > 1 && draft.editing.is_none())
            .then(|| Message::Draft(Edit::Calendar((draft.calendar + 1) % app.calendars.len()))),
        c,
        cx,
    )
    .h(px(28.))
    .text_size(px(12.5))
    .child(
        div()
            .size(px(10.))
            .flex_none()
            .rounded(px(3.))
            .bg(style::SWATCHES[draft.calendar % style::SWATCHES.len()]),
    )
    .child(calendar.map_or(String::new(), |calendar| calendar.name.clone()));
    let header = div()
        .h(px(56.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(12.))
        .pl(px(22.))
        .pr(px(12.))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::BOLD)
                .child(
                    if draft.editing.is_some() {
                        t!("event.edit_title")
                    } else {
                        t!("event.new_title")
                    }
                    .to_string(),
                ),
        )
        .child(calendar_button)
        .child(div().flex_1())
        .child(icon_button(
            "close-draft",
            icons::CLOSE,
            t!("event.close"),
            Some(Message::DiscardDraft),
            c,
            cx,
        ));

    let repeat = match REPEATS[draft.repeat] {
        None => t!("event.repeat_none"),
        Some("Daily") => t!("event.repeat_daily"),
        Some("Weekly") => t!("event.repeat_weekly"),
        Some(_) => t!("event.repeat_monthly"),
    };
    let when = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    field()
                        .child(icon(icons::CALENDAR, 15.0, c.muted))
                        .child(bare(DRAFT_DATE).flex_1()),
                )
                .child(
                    field()
                        .child(icon(icons::CLOCK, 15.0, c.muted))
                        .child(time(DRAFT_START, &draft.start))
                        .child(div().text_color(c.muted).child("→"))
                        .child(time(DRAFT_END, &draft.end))
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(c.muted)
                                .whitespace_nowrap()
                                .child(draft.duration()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    // A press takes the next choice, as it did before: there are only four.
                    outlined(
                        "draft-repeat",
                        (!draft.recurring).then_some(Message::Draft(Edit::NextRepeat)),
                        c,
                        cx,
                    )
                    .h(px(38.))
                    .flex_1()
                    .child(icon(icons::REPEAT, 15.0, c.muted))
                    .child(div().flex_1().child(repeat.to_string()))
                    .child(icon(icons::CHEVRON_DOWN, 14.0, c.muted)),
                )
                .child(
                    div()
                        .h(px(38.))
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(4.))
                        .child(switch("draft-all-day", draft.all_day, Edit::AllDay, c, cx))
                        .child(t!("event.all_day").to_string()),
                ),
        );

    let mut kind = |teams: bool, paths: &'static str, label: String, hint: String| {
        let chosen = draft.teams == teams;
        div()
            .id(("meeting-type", teams as usize))
            .flex_1()
            .min_w_0()
            .flex()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(9.))
            .border_1()
            .border_color(if chosen { c.accent } else { c.line })
            .bg(if chosen { c.accent_soft } else { c.panel2 })
            .cursor_pointer()
            .on_click(on(cx, Message::Draft(Edit::Teams(teams))))
            .child(icon(paths, 18.0, if chosen { c.accent } else { c.muted }))
            .child(titled(label, hint, c))
    };
    let kinds = div()
        .flex()
        .gap(px(8.))
        .child(kind(
            false,
            icons::PIN,
            t!("event.in_person").into(),
            t!("event.in_person_hint").into(),
        ))
        .child(kind(
            true,
            icons::VIDEO,
            t!("event.teams").into(),
            t!("event.teams_hint").into(),
        ));

    let place = if draft.teams {
        floating(c, c.panel2, 10.0)
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .py(px(12.))
            .child(teams_badge(c))
            .child(titled(
                t!("event.teams_link").into(),
                t!("event.teams_link_hint").into(),
                c,
            ))
    } else {
        section(
            t!("event.location").into(),
            div().flex().child(
                field()
                    .child(icon(icons::PIN, 15.0, c.muted))
                    .child(bare(DRAFT_LOCATION).flex_1()),
            ),
        )
    };

    let left = div()
        .w(relative(0.525))
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(
            div()
                .py(px(8.))
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .child(root.field(DRAFT_TITLE)),
        )
        .child(when)
        .child(section(t!("event.meeting_type").into(), kinds))
        .child(place);

    let people = draft.attendees.chips.len();
    let right = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(section(
            t!("event.attendees", count = people).into(),
            attendees(root, draft, c, cx),
        ))
        .child(section(
            t!("event.description").into(),
            div().child(
                div()
                    // shortcut: a press below the last line does not reach the field, as in
                    // the mail body; give `Input` a minimum height when that gets fixed there.
                    .id("draft-description-box")
                    .h(px(140.))
                    .overflow_y_scroll()
                    .track_scroll(&root.field(DRAFT_DESCRIPTION).read(cx).scroll)
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.line)
                    .bg(c.panel2)
                    .child(root.field(DRAFT_DESCRIPTION)),
            ),
        ));

    let reminder = match REMINDERS[draft.reminder] {
        None => t!("event.reminder_none"),
        Some(minutes) => t!("event.reminder", minutes = minutes),
    };
    let (show_as, swatch) = match SHOW_AS[draft.show_as] {
        "Busy" => (t!("event.show_busy"), c.events[1].1),
        "Tentative" => (t!("event.show_tentative"), c.events[1].0),
        _ => (t!("event.show_free"), c.line),
    };
    let send = if draft.editing.is_some()
        || draft.attendees.chips.is_empty() && draft.attendees.typing.trim().is_empty()
    {
        t!("event.save")
    } else {
        t!("event.send")
    };
    let footer = div()
        .h(px(64.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(24.))
        .pr(px(16.))
        .child(outline_button(
            "draft-reminder",
            icons::BELL,
            reminder,
            Some(Message::Draft(Edit::NextReminder)),
            c,
            cx,
        ))
        .child(
            outlined(
                "draft-show-as",
                Some(Message::Draft(Edit::NextShowAs)),
                c,
                cx,
            )
            .h(px(30.))
            .gap(px(6.))
            .text_size(px(12.5))
            .child(div().size(px(8.)).flex_none().rounded(px(2.)).bg(swatch))
            .child(show_as.to_string()),
        )
        .child(div().flex_1())
        .child(
            plain_button("discard-draft", Message::DiscardDraft, c, cx)
                .h(px(36.))
                .px(px(14.))
                .child(t!("event.discard").to_string()),
        )
        .child(key_hint("Ctrl ↵", c))
        .child(
            accent_button(
                "send-draft",
                (!draft.saving).then_some(Message::SaveDraft),
                c,
                cx,
            )
            .h(px(36.))
            .px(px(16.))
            .child(icon(icons::SENT, 16.0, c.on_accent))
            .child(send.to_string()),
        );

    floating(c, c.panel, 14.0)
        .w_full()
        .max_w(px(980.))
        .max_h_full()
        .flex()
        .flex_col()
        .child(header)
        .child(hline(c))
        .child(
            div().id("event-form").min_h_0().overflow_y_scroll().child(
                div()
                    .flex()
                    .gap(px(28.))
                    .px(px(24.))
                    .py(px(22.))
                    .child(left)
                    .child(right),
            ),
        )
        .child(hline(c))
        .child(footer)
}

/// The open event, as the design's right-hand panel.
fn details(root: &Root, c: Colors, cx: &mut Context<Root>) -> Div {
    let app = &root.app;
    let pane = div().w(px(320.)).h_full().flex_none().bg(c.panel);
    let Some(event) = app.open_event() else {
        return pane.child(empty_pane(
            icons::CALENDAR,
            t!("calendar.pick").to_string().into(),
            c,
        ));
    };
    let detail = app
        .event_detail
        .as_ref()
        .filter(|(id, _)| *id == event.id)
        .map(|(_, detail)| detail);
    let (background, foreground) = tint(c, event);
    let calendar = app
        .calendars
        .get(event.calendar)
        .map_or(String::new(), |calendar| calendar.name.clone());

    let mut head = div()
        .flex()
        .items_center()
        .child(
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .bg(background)
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(foreground)
                .child(calendar),
        )
        .child(div().flex_1());
    if event.is_organizer && !event.is_cancelled {
        head = head.child(icon_button(
            "edit-event",
            icons::PEN,
            t!("calendar.edit"),
            detail.is_some().then_some(Message::EditEvent),
            c,
            cx,
        ));
    }
    // Deleting asks once more: a second click on the same event confirms.
    if app.deleting.as_ref() == Some(&event.id) {
        head = head
            .gap(px(4.))
            .child(
                plain_button("cancel-delete", Message::CancelDelete, c, cx)
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(12.5))
                    .child(t!("event.cancel").to_string()),
            )
            .child(outline_button(
                "confirm-delete",
                icons::TRASH,
                t!("calendar.delete_confirm"),
                Some(Message::DeleteEvent),
                c,
                cx,
            ));
    } else {
        head = head.child(icon_button(
            "delete-event",
            icons::TRASH,
            t!("calendar.delete"),
            Some(Message::DeleteEvent),
            c,
            cx,
        ));
    }
    let mut parts = div().flex().flex_col().gap(px(18.)).p(px(20.)).child(head);
    if event.is_cancelled {
        parts = parts.child(
            div()
                .text_size(px(12.))
                .font_family(MONO)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.accent)
                .child(t!("calendar.cancelled").to_string()),
        );
    }
    parts = parts.child(
        div()
            .text_size(px(19.))
            .font_weight(FontWeight::BOLD)
            .child(event.subject().into_owned()),
    );

    let info = |paths: &'static str, value: String| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(paths, 16.0, c.muted))
            .child(div().min_w_0().child(value))
    };
    let mut rows = div().flex().flex_col().gap(px(10.));
    if let Some(start) = event.starts_at() {
        let day = outlook::agenda_day(start.date_naive(), Local::now().date_naive());
        rows = rows.child(info(
            icons::CLOCK,
            format!("{day} · {}", event.time_range()),
        ));
    }
    if !event.location().is_empty() {
        rows = rows.child(info(icons::PIN, event.location().to_owned()));
    }
    if event.recurring() {
        rows = rows.child(info(icons::REPEAT, t!("calendar.recurring").into()));
    }
    if event.is_reminder_on {
        rows = rows.child(info(
            icons::BELL,
            t!(
                "calendar.reminder",
                minutes = event.reminder_minutes_before_start
            )
            .into(),
        ));
    }
    parts = parts.child(rows);

    if let Some(url) = detail.and_then(|detail| detail.join_url.clone()) {
        parts = parts.child(
            accent_button("join", Some(Message::OpenLink(url)), c, cx)
                .w_full()
                .h(px(40.))
                .px(px(12.))
                .child(icon(icons::VIDEO, 17.0, c.on_accent))
                .child(t!("calendar.join").to_string()),
        );
    }

    if !event.is_organizer && event.response_requested && !event.is_cancelled {
        let mut answer = |action: &'static str, response: &str, label: String| {
            let chosen = event.response() == response;
            div()
                .id(action)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.5))
                .text_color(if chosen { c.text } else { c.muted })
                .when(chosen, |answer| {
                    answer.bg(c.sel).font_weight(FontWeight::SEMIBOLD)
                })
                .cursor_pointer()
                .hover(|answer| answer.bg(c.sel))
                .on_click(on(cx, Message::Answer(action)))
                .child(label)
        };
        parts = parts.child(
            div()
                .h(px(36.))
                .flex()
                .rounded(px(8.))
                .border_1()
                .border_color(c.line)
                .bg(c.panel)
                .overflow_hidden()
                .child(answer("accept", "Accepted", t!("calendar.accept").into()))
                .child(rule(c))
                .child(answer(
                    "tentativelyaccept",
                    "TentativelyAccepted",
                    t!("calendar.maybe").into(),
                ))
                .child(rule(c))
                .child(answer("decline", "Declined", t!("calendar.decline").into())),
        );
    }

    if let Some(detail) = detail.filter(|detail| !detail.attendees.is_empty()) {
        let people = detail.attendees.iter().map(|(name, response)| {
            let (label, color) = match response.as_str() {
                "Organizer" => (t!("calendar.organizer_role"), c.muted),
                "Accepted" => (t!("calendar.accepted"), c.events[2].1),
                "TentativelyAccepted" => (t!("calendar.tentative"), c.muted),
                "Declined" => (t!("calendar.declined"), c.muted),
                _ => (t!("calendar.no_response"), c.muted),
            };
            div()
                .h(px(36.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(style::avatar(name, 26.0))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(color)
                        .child(label.to_string()),
                )
        });
        parts = parts.child(
            div()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_family(MONO)
                        .text_color(c.muted)
                        .child(
                            t!("calendar.attendees", count = detail.attendees.len()).to_string(),
                        ),
                )
                .children(people),
        );
    }

    if let Some(detail) = detail.filter(|detail| !detail.note.is_empty()) {
        parts = parts.child(
            div()
                .w_full()
                .p(px(12.))
                .rounded(px(8.))
                .bg(c.panel2)
                .child(mail::body(&detail.note, None, app.dark, cx)),
        );
    }

    pane.child(
        div()
            .id("event-details")
            .size_full()
            .overflow_y_scroll()
            .child(parts),
    )
}

/// The sidebar, the grid and the open event.
pub fn view(root: &Root, c: Colors, cx: &mut Context<Root>) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .child(sidebar(&root.app, c, cx))
        .child(vline(c))
        .child(grid(root, c, cx))
        .child(vline(c))
        .child(details(root, c, cx))
        .into_any_element()
}

/// The full form of a new or edited event, over a dimmed window.
pub fn overlay(root: &Root, c: Colors, cx: &mut Context<Root>) -> Option<AnyElement> {
    let draft = root.app.draft.as_ref().filter(|draft| !draft.quick)?;
    if root.app.view != View::Calendar {
        return None;
    }
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(64.))
            .px(px(24.))
            .pb(px(24.))
            .bg(gpui::rgba(0x0506089E))
            // Nothing under the dialog is to be pressed, hovered or scrolled.
            .occlude()
            .child(dialog(root, draft, c, cx))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_events_share_the_width() {
        // 9–10 and 9:30–10:30 overlap; 11–12 stands alone; 13–15 holds 13–14 and then 14–15.
        let spans = [
            (540, 600),
            (570, 630),
            (660, 720),
            (780, 900),
            (780, 840),
            (840, 900),
        ];
        assert_eq!(
            lanes(&spans),
            vec![(0, 2), (1, 2), (0, 1), (0, 2), (1, 2), (1, 2)]
        );
        assert_eq!(lanes(&[]), vec![]);
    }

    #[test]
    fn moving_and_resizing_keep_a_quarter_hour() {
        let at = |day, hour, minute| {
            NaiveDate::from_ymd_opt(2026, 12, day)
                .unwrap()
                .and_hms_opt(hour, minute, 0)
                .unwrap()
        };
        let (start, end) = (at(23, 15, 0), at(23, 16, 0));
        assert_eq!(
            shifted(start, end, Part::Body, 1, -120),
            (at(24, 13, 0), at(24, 14, 0))
        );
        assert_eq!(shifted(start, end, Part::Top, 5, 30), (at(23, 15, 30), end));
        assert_eq!(shifted(start, end, Part::Top, 0, 90), (at(23, 15, 45), end));
        assert_eq!(
            shifted(start, end, Part::Bottom, 0, -90),
            (start, at(23, 15, 15))
        );
    }

    #[test]
    fn drags_snap_to_quarter_hours() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let at = |hours: f32| hours * HOUR;
        let drag = |from, to| Drag { date, from, to }.minutes();
        assert_eq!(drag(at(15.1), at(16.4)), (15 * 60, 16 * 60 + 30));
        // Upwards works too, and a click makes half an hour.
        assert_eq!(drag(at(16.4), at(15.1)), (15 * 60, 16 * 60 + 30));
        assert_eq!(drag(at(9.0), at(9.0)), (9 * 60, 9 * 60 + 30));
        assert_eq!(drag(at(23.9), at(23.9)), (23 * 60 + 30, 24 * 60));
    }

    #[test]
    fn reads_the_typed_times() {
        rust_i18n::set_locale("nl");
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut draft = Draft::new(date, 14 * 60, 15 * 60 + 30, false);
        let (start, end) = draft.times().unwrap();
        assert_eq!((start.hour(), end.hour(), end.minute()), (14, 15, 30));
        assert_eq!(draft.duration(), "1 u 30");
        draft.end = "13:00".into();
        assert!(draft.times().is_err());
        draft.all_day = true;
        let (start, end) = draft.times().unwrap();
        assert_eq!(end - start, chrono::Duration::days(1));
        draft.date = "22/12".into();
        assert!(draft.times().is_err());
    }
}
