//! The calendar from the design: a sidebar with a small month and the calendars, a time grid, and the open event.

use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use iced::widget::{
    button, column, container, mouse_area, opaque, pin, responsive, row, rule, scrollable, space,
    stack, text, text_editor, text_input, toggler,
};
use iced::{Alignment, Color, Element, Length, Padding, font, mouse};
use rust_i18n::t;

use crate::outlook::{self, Calendar, Event, NewEvent};
use crate::style::{self, Colors, MONO, SANS, icon, icons, weight};
use crate::{
    App, Field, Message, Recipients, body_view, empty_pane, icon_button, outline_button,
    recipients_view,
};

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
    pub description: text_editor::Content,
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
    Description(text_editor::Action),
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
            description: text_editor::Content::new(),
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
        draft.description = text_editor::Content::with_text(&crate::html::plain(&detail.note));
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
            Edit::Description(action) => self.description.perform(action),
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
            description: self.description.text().trim_end().to_owned(),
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

/// (background, text) of an event in the calendar it belongs to.
fn tint(c: Colors, event: &Event) -> (Color, Color) {
    if event.is_cancelled {
        (c.panel2, c.muted)
    } else {
        c.events[event.calendar % c.events.len()]
    }
}

fn visible(app: &App) -> impl Iterator<Item = &Event> {
    app.events
        .iter()
        .filter(|event| !app.hidden_calendars.contains(&event.calendar))
}

pub fn sidebar(app: &App, c: Colors) -> Element<'_, Message> {
    let new_event = button(
        row![
            icon(icons::PLUS, 16.0, c.on_accent),
            text(t!("calendar.new_event")).font(weight(SANS, font::Weight::Semibold)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .height(Length::Fill),
    )
    .height(38)
    .width(Length::Fill)
    .padding([0, 12])
    .style(style::accent_button(c))
    .on_press(Message::NewEvent);

    let month = app.month;
    let month_head = row![
        text(format!("{} {}", outlook::long_month(month), month.year()))
            .font(weight(SANS, font::Weight::Semibold)),
        space::horizontal(),
        icon_button(
            icons::CHEVRON_LEFT,
            t!("calendar.previous_month"),
            month
                .checked_sub_months(chrono::Months::new(1))
                .map(Message::ShowMonth),
            c
        ),
        icon_button(
            icons::CHEVRON_RIGHT,
            t!("calendar.next_month"),
            month
                .checked_add_months(chrono::Months::new(1))
                .map(Message::ShowMonth),
            c
        ),
    ]
    .align_y(Alignment::Center)
    .padding(Padding {
        top: 2.0,
        right: 0.0,
        bottom: 8.0,
        left: 4.0,
    });

    let calendars = column(app.calendars.iter().enumerate().map(|(index, calendar)| {
        let swatch = style::SWATCHES[index % style::SWATCHES.len()];
        let check: Element<'_, Message> = if app.hidden_calendars.contains(&index) {
            container(space())
                .width(14)
                .height(14)
                .style(style::boxed(iced::Color::TRANSPARENT, c, 4.0))
                .into()
        } else {
            container(icon(icons::CHECK, 10.0, iced::Color::WHITE))
                .center(14)
                .style(style::rounded(swatch, 4.0))
                .into()
        };
        button(
            row![check, text(&calendar.name).wrapping(text::Wrapping::None)]
                .spacing(10)
                .align_y(Alignment::Center)
                .height(Length::Fill),
        )
        .height(30)
        .width(Length::Fill)
        .padding([0, 10])
        .style(style::row_button(c, false, 7.0))
        .on_press(Message::ToggleCalendar(index))
        .into()
    }));

    container(column![
        new_event,
        space().height(16),
        month_head,
        mini_month(app, c),
        container(
            text(t!("calendar.my_calendars"))
                .size(11)
                .font(MONO)
                .color(c.muted)
        )
        .padding(Padding {
            top: 22.0,
            right: 10.0,
            bottom: 6.0,
            left: 10.0
        }),
        scrollable(calendars).height(Length::Fill),
    ])
    .width(260)
    .height(Length::Fill)
    .padding([14, 12])
    .style(style::pane(c.panel2, c))
    .into()
}

/// The month with week numbers: today filled, the days the grid shows tinted.
fn mini_month(app: &App, c: Colors) -> Element<'_, Message> {
    let today = Local::now().date_naive();
    let first_shown = app.range.first(app.day);
    let last_shown = first_shown + Days::new(app.range.count() - 1);
    let label = |value: String| {
        text(value)
            .size(10)
            .font(MONO)
            .color(c.muted)
            .width(Length::Fill)
            .align_x(Alignment::Center)
    };
    let mut head = vec![label(t!("calendar.week_short").into()).into()];
    head.extend(
        t!("date.days")
            .split(',')
            .map(|day| label(day.to_owned()).into()),
    );
    let mut weeks = vec![row(head).spacing(2).into()];

    let mut monday = outlook::monday_of(app.month);
    while monday.month() == app.month.month() || monday < app.month {
        let mut cells = vec![
            container(label(monday.iso_week().week().to_string()))
                .center_y(26)
                .into(),
        ];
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
            let number = text(day.day().to_string())
                .size(12)
                .color(color)
                .font(if bold {
                    weight(SANS, font::Weight::Bold)
                } else {
                    SANS
                });
            cells.push(
                button(container(number).center(Length::Fill))
                    .width(Length::Fill)
                    .height(26)
                    .padding(0)
                    .style(style::cell_button(c, fill))
                    .on_press(Message::GoTo(day))
                    .into(),
            );
        }
        weeks.push(row(cells).spacing(2).into());
        monday = monday + Days::new(7);
    }
    column(weeks).spacing(2).into()
}

pub fn grid(app: &App, c: Colors) -> Element<'_, Message> {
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

    let tab = |range: Range, label| {
        let chosen = app.range == range;
        button(
            text(label)
                .size(12.5)
                .color(if chosen { c.text } else { c.muted })
                .font(if chosen {
                    weight(SANS, font::Weight::Semibold)
                } else {
                    SANS
                }),
        )
        .height(26)
        .padding([4, 10])
        .style(style::tab_button(c, chosen))
        .on_press(Message::ShowRange(range))
    };
    let tabs = container(
        row![
            tab(Range::Day, t!("calendar.day")),
            tab(Range::WorkWeek, t!("calendar.work_week")),
            tab(Range::Week, t!("calendar.week")),
            tab(Range::Month, t!("calendar.month")),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(style::boxed(c.panel2, c, 8.0));

    let toolbar = row![
        outline_button(
            icons::CALENDAR,
            t!("calendar.today"),
            Some(Message::GoTo(today)),
            c
        ),
        row![
            icon_button(
                icons::CHEVRON_LEFT,
                previous,
                Some(Message::GoTo(app.range.shift(app.day, false))),
                c
            ),
            icon_button(
                icons::CHEVRON_RIGHT,
                next,
                Some(Message::GoTo(app.range.shift(app.day, true))),
                c
            ),
        ],
        container(
            row![
                text(title)
                    .size(16)
                    .font(weight(SANS, font::Weight::Bold))
                    .wrapping(text::Wrapping::None),
                text(week)
                    .size(11)
                    .font(MONO)
                    .color(c.muted)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ),
        space::horizontal(),
        tabs,
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let toolbar = container(toolbar).center_y(52).padding([0, 16]);

    let line = || rule::horizontal(1).style(style::line(c));
    if app.range == Range::Month {
        return container(column![toolbar, line(), month_view(app, &dates, c)])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::pane(c.panel, c))
            .into();
    }
    let vline = || rule::vertical(1).style(style::line(c));
    // Every day column starts with a line, like the design's border-left.
    let columns = |cell: &dyn Fn(NaiveDate) -> Element<'static, Message>| {
        let mut cells: Vec<Element<'_, Message>> = vec![space().width(GUTTER).into()];
        for &date in &dates {
            cells.push(vline().into());
            cells.push(cell(date));
        }
        cells
    };

    let day_head = row(columns(&|date| {
        container(
            column![
                text(outlook::weekday(date))
                    .size(11)
                    .font(MONO)
                    .color(c.muted),
                text(date.day().to_string())
                    .size(20)
                    .font(weight(SANS, font::Weight::Semibold))
                    .color(if date == today { c.accent } else { c.text }),
            ]
            .spacing(0),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .into()
    }))
    .height(Length::Shrink);

    let all_day: Vec<&Event> = visible(app).filter(|event| event.is_all_day).collect();
    let mut all_day_row: Vec<Element<'_, Message>> = vec![
        container(
            text(t!("calendar.all_day"))
                .size(10)
                .font(MONO)
                .color(c.muted),
        )
        .width(GUTTER)
        .align_right(GUTTER)
        .padding(Padding {
            top: 8.0,
            right: 8.0,
            bottom: 8.0,
            left: 0.0,
        })
        .into(),
    ];
    for &date in &dates {
        let chips = all_day.iter().filter(|event| {
            event.day().is_some_and(|start| start <= date)
                && event.last_day().is_some_and(|end| date <= end)
        });
        all_day_row.push(vline().into());
        all_day_row.push(
            column(chips.map(|event| {
                let (background, foreground) = tint(c, event);
                button(
                    container(
                        text(event.subject())
                            .size(12)
                            .font(weight(SANS, font::Weight::Semibold))
                            .color(foreground)
                            .wrapping(text::Wrapping::None),
                    )
                    .width(Length::Fill)
                    .clip(true),
                )
                .width(Length::Fill)
                .height(22)
                .padding([3, 8])
                .style(style::event_button(
                    c,
                    background,
                    app.event.as_ref() == Some(&event.id),
                ))
                .on_press(Message::OpenEvent(event.id.clone()))
                .into()
            }))
            .spacing(2)
            .padding(4)
            .width(Length::Fill)
            .into(),
        );
    }

    let total = HOUR * 24.0;
    let body = responsive(move |size| {
        let gutter = stack((1..24).map(|hour| {
            pin(container(
                text(format!("{hour:02}:00"))
                    .size(10.5)
                    .font(MONO)
                    .color(c.muted),
            )
            .width(GUTTER - 8.0)
            .align_right(GUTTER - 8.0))
            .y(hour as f32 * HOUR - 7.0)
            .into()
        }))
        .width(GUTTER)
        .height(total);
        let pill = moved(app).map(|(_, start, _)| {
            pin(container(
                text(start.format("%H:%M").to_string())
                    .size(10.5)
                    .color(c.on_accent),
            )
            .center(Length::Fixed(18.0))
            .width(46)
            .style(style::rounded(c.accent, 5.0)))
            .x(4)
            .y((start.hour() as f32 + start.minute() as f32 / 60.0) * HOUR - 9.0)
        });
        let gutter = stack![gutter].push(pill).width(GUTTER).height(total);
        let mut columns: Vec<Element<'_, Message>> = vec![gutter.into()];
        for &date in &dates {
            columns.push(rule::vertical(1).style(style::line(c)).into());
            columns.push(day_column(app, date, c));
        }
        let mut layers: Vec<Element<'_, Message>> = vec![row(columns).height(total).into()];
        // The card floats beside its day, or before it where the grid ends.
        if let Some(draft) = app.draft.as_ref().filter(|draft| draft.quick)
            && let Ok((start, _)) = draft.times()
            && let Some(index) = dates.iter().position(|&date| date == start.date())
        {
            let count = dates.len() as f32;
            let column_width = (size.width - GUTTER - count) / count;
            let left = GUTTER + index as f32 * (column_width + 1.0) + 1.0;
            let x = if left + column_width + 330.0 <= size.width {
                left + column_width + 10.0
            } else {
                (left - 330.0).max(0.0)
            };
            let y = (start.hour() as f32 + start.minute() as f32 / 60.0) * HOUR;
            layers.push(
                pin(quick_card(draft, c))
                    .x(x)
                    .y(y.min(total - 330.0))
                    .into(),
            );
        }
        scrollable(stack(layers).width(Length::Fill).height(total))
            .id(GRID)
            .height(Length::Fill)
            .into()
    });

    let grid = container(column![
        toolbar,
        line(),
        day_head,
        line(),
        row(all_day_row).height(Length::Shrink),
        line(),
        body,
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(style::pane(c.panel, c));
    // Always a stack: wrapping the grid only while dragging would reset its scroll to 00:00.
    let toast = moved(app).map(|(event, start, _)| move_toast(app, event, start, c));
    stack![grid].push(toast).into()
}

/// "Moving Approval workflow test to do 13:00 · 2 attendees get an update", with Esc and Alt.
fn move_toast<'a>(
    app: &'a App,
    event: &'a Event,
    start: NaiveDateTime,
    c: Colors,
) -> Element<'a, Message> {
    let key = |name: &'static str, label| {
        row![
            container(text(name).size(11).font(MONO).color(c.muted))
                .padding([3, 6])
                .style(style::boxed(c.panel2, c, 5.0)),
            text(label).size(12).color(c.muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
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
    let mut parts = row![
        icon(icons::CLOCK, 16.0, c.accent),
        text(doing),
        text(style::clip(&event.subject(), 32)).font(weight(SANS, font::Weight::Bold)),
        text(t!("calendar.move_to")),
        text(when).font(weight(SANS, font::Weight::Bold)),
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    if attendees > 0 && !app.alt_held {
        parts = parts.push(text(t!("calendar.attendees_update", count = attendees)).color(c.muted));
    }
    let toast = container(
        row![
            parts,
            key("Esc", t!("calendar.key_cancel")),
            key("Alt", t!("calendar.key_copy")),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: 10.0,
        right: 12.0,
        bottom: 10.0,
        left: 14.0,
    })
    .style(style::floating(c, c.panel2, 12.0));
    container(toast)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(20)
        .into()
}

/// The face of a block: its times and title, and its place when there is room.
fn event_face<'a>(
    event: &'a Event,
    start: NaiveDateTime,
    end: NaiveDateTime,
    height: f32,
    foreground: Color,
) -> Element<'a, Message> {
    let soft = Color {
        a: 0.85,
        ..foreground
    };
    let title = |subject: String| {
        text(subject)
            .size(12.5)
            .font(weight(SANS, font::Weight::Semibold))
            .color(foreground)
    };
    if height < 40.0 {
        row![
            text(start.format("%H:%M").to_string())
                .size(10.5)
                .font(MONO)
                .color(soft),
            title(style::clip(&event.subject(), 34)).wrapping(text::Wrapping::None),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    } else {
        column![
            text(format!("{}–{}", start.format("%H:%M"), end.format("%H:%M")))
                .size(10.5)
                .font(MONO)
                .color(soft),
            title(event.subject().into_owned()),
        ]
        // Below 90 px the title takes the room; a half-cut location line reads as a glitch.
        .push((height >= 90.0).then(|| {
            text(style::clip(event.location(), 34))
                .size(11.5)
                .color(soft)
                .wrapping(text::Wrapping::None)
        }))
        .into()
    }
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

/// One day of the grid: hour lines behind, each timed event pinned at its time.
fn day_column<'a>(app: &'a App, date: NaiveDate, c: Colors) -> Element<'a, Message> {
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

    let mut layers: Vec<Element<'_, Message>> = vec![
        mouse_area(space().width(Length::Fill).height(HOUR * 24.0))
            .on_move(move |point| Message::GridHover(date, point.y))
            .on_press(Message::GridPress)
            .on_release(Message::GridRelease)
            .into(),
        column((0..24).map(|_| {
            column![
                rule::horizontal(1).style(style::line(c)),
                space().height(HOUR - 1.0)
            ]
            .into()
        }))
        .into(),
    ];
    for ((event, &(start, end)), (lane, lanes)) in events.iter().zip(&spans).zip(lanes(&spans)) {
        let height = ((end - start) as f32 / 60.0 * HOUR - 3.0).max(20.0);
        let (background, foreground) = tint(c, event);
        let local = |at: Option<chrono::DateTime<Local>>| at.map(|at| at.naive_local());
        let (Some(from), Some(to)) = (local(event.starts_at()), local(event.ends_at())) else {
            continue;
        };
        let content = event_face(event, from, to, height, foreground);
        let moving = app
            .moving
            .as_ref()
            .is_some_and(|moving| moving.event == event.id);
        let open = app.event.as_ref() == Some(&event.id);
        let hovered = app.hovered_event.as_ref() == Some(&event.id) && app.moving.is_none();
        let draggable = event.is_organizer && !event.is_cancelled;
        let ring = if open {
            (c.accent, 2.0)
        } else if hovered && draggable {
            (foreground, 1.0)
        } else {
            (Color::TRANSPARENT, 0.0)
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
        let face = mouse_area(
            container(content)
                .width(Length::Fill)
                .height(height)
                .align_y(if height < 40.0 {
                    Alignment::Center
                } else {
                    Alignment::Start
                })
                .padding(if height < 40.0 { [0, 8] } else { [5, 8] })
                .clip(true)
                .style(style::event_box(background, ring.0, ring.1, false)),
        )
        .on_press(Message::MoveStart(event.id.clone(), Part::Body))
        .interaction(if draggable {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::Pointer
        });
        let handle = |part: Part| -> Element<'_, Message> {
            let bar = container(space())
                .width(22)
                .height(6)
                .style(style::rounded(foreground, 3.0));
            mouse_area(container(bar).center_x(Length::Fill).height(8))
                .on_press(Message::MoveStart(event.id.clone(), part))
                .interaction(mouse::Interaction::ResizingVertically)
                .into()
        };
        let block: Element<'_, Message> = if hovered && draggable {
            stack![
                face,
                column![
                    handle(Part::Top),
                    space().height(Length::Fill),
                    handle(Part::Bottom)
                ]
                .height(height)
            ]
            .into()
        } else {
            face.into()
        };
        // Hover is watched around the bars too: over a bar the block itself loses the pointer.
        let block: Element<'_, Message> = mouse_area(container(block).width(Length::Fill))
            .on_enter(Message::HoverEvent(Some(event.id.clone())))
            .on_exit(Message::HoverEvent(None))
            .into();
        let block: Element<'_, Message> = container(block).width(Length::FillPortion(1)).into();
        let mut slot: Vec<Element<'_, Message>> = Vec::new();
        if lane > 0 {
            slot.push(space().width(Length::FillPortion(lane as u16)).into());
        }
        slot.push(block);
        if lanes - lane > 1 {
            slot.push(
                space()
                    .width(Length::FillPortion((lanes - lane - 1) as u16))
                    .into(),
            );
        }
        layers.push(
            pin(row(slot)
                .spacing(2)
                .padding([0, 4])
                .align_y(Alignment::Center))
            .y(start as f32 / 60.0 * HOUR + 1.0)
            .into(),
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
        layers.push(
            pin(container(
                container(
                    text(title)
                        .size(12.5)
                        .font(weight(SANS, font::Weight::Semibold)),
                )
                .width(Length::Fill)
                .height((end - start) as f32 / 60.0 * HOUR - 3.0)
                .padding([5, 8])
                .clip(true)
                .style(style::selection(c)),
            )
            .padding([0, 4]))
            .y(start as f32 / 60.0 * HOUR + 1.0)
            .width(Length::Fill)
            .into(),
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
        layers.push(
            pin(rule::horizontal(2).style(move |_| rule::Style {
                color: c.accent,
                radius: 0.0.into(),
                fill_mode: rule::FillMode::Full,
                snap: true,
            }))
            .y(top)
            .width(Length::Fill)
            .into(),
        );
        layers.push(
            pin(container(
                container(event_face(event, start, end, height, foreground))
                    .width(Length::Fill)
                    .height(height)
                    .padding(if height < 40.0 { [0, 8] } else { [5, 8] })
                    .clip(true)
                    .style(style::event_box(background, c.accent, 2.0, true)),
            )
            .padding([0, 4]))
            .y(top + 1.0)
            .width(Length::Fill)
            .into(),
        );
        let label = format!(
            "{} {} – {}",
            outlook::weekday(date),
            start.format("%H:%M"),
            end.format("%H:%M")
        );
        layers.push(
            pin(container(text(label).size(11).color(c.on_accent))
                .center_y(22)
                .padding([0, 8])
                .style(style::rounded(c.accent, 6.0)))
            .x(8)
            .y((top - 29.0).max(0.0))
            .into(),
        );
    }
    if app.moving.is_some() {
        layers.push(
            mouse_area(space().width(Length::Fill).height(HOUR * 24.0))
                .on_move(move |point| Message::GridHover(date, point.y))
                .on_release(Message::GridRelease)
                .interaction(mouse::Interaction::Grabbing)
                .into(),
        );
    }

    let weekend = date.weekday().number_from_monday() > 5;
    container(stack(layers).width(Length::Fill).height(HOUR * 24.0))
        .width(Length::Fill)
        .style(style::pane(if weekend { c.panel2 } else { c.panel }, c))
        .into()
}

/// Six weeks of the month, each day with its first events and a count of the rest.
fn month_view<'a>(app: &'a App, dates: &[NaiveDate], c: Colors) -> Element<'a, Message> {
    const SHOWN: usize = 3;
    let today = Local::now().date_naive();
    let line = || rule::horizontal(1).style(style::line(c));
    let vline = || rule::vertical(1).style(style::line(c));
    let head = row(t!("date.days").split(',').map(|day| {
        container(text(day.to_owned()).size(11).font(MONO).color(c.muted))
            .padding([8, 10])
            .width(Length::Fill)
            .into()
    }));
    let cell = |date: NaiveDate| -> Element<'a, Message> {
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
        let number: Element<'_, Message> = if date == today {
            container(
                text(date.day().to_string())
                    .size(12)
                    .font(weight(SANS, font::Weight::Bold))
                    .color(c.on_accent),
            )
            .center(22)
            .style(style::rounded(c.accent, 11.0))
            .into()
        } else {
            let in_month = date.month() == app.day.month();
            container(text(date.day().to_string()).size(12).color(if in_month {
                c.text
            } else {
                c.muted
            }))
            .center(22)
            .into()
        };
        let mut lines: Vec<Element<'_, Message>> = vec![
            button(number)
                .padding(0)
                .style(style::icon_button(c))
                .on_press(Message::OpenDay(date))
                .into(),
        ];
        for event in events.iter().take(SHOWN) {
            let (background, foreground) = tint(c, event);
            let time = event
                .starts_at()
                .filter(|_| !event.is_all_day)
                .map(|at| at.format("%H:%M").to_string())
                .unwrap_or_default();
            lines.push(
                button(
                    row![
                        text(time).size(10.5).font(MONO).color(Color {
                            a: 0.85,
                            ..foreground
                        }),
                        container(
                            text(event.subject())
                                .size(11.5)
                                .font(weight(SANS, font::Weight::Semibold))
                                .color(foreground)
                                .wrapping(text::Wrapping::None),
                        )
                        .width(Length::Fill)
                        .clip(true),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .height(20)
                .padding([1, 6])
                .style(style::event_button(
                    c,
                    background,
                    app.event.as_ref() == Some(&event.id),
                ))
                .on_press(Message::OpenEvent(event.id.clone()))
                .into(),
            );
        }
        if events.len() > SHOWN {
            lines.push(
                button(
                    text(t!("calendar.more", count = events.len() - SHOWN))
                        .size(11)
                        .color(c.muted),
                )
                .padding([0, 6])
                .style(style::icon_button(c))
                .on_press(Message::OpenDay(date))
                .into(),
            );
        }
        let weekend = date.weekday().number_from_monday() > 5;
        container(column(lines).spacing(2))
            .padding(6)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .style(style::pane(if weekend { c.panel2 } else { c.panel }, c))
            .into()
    };
    let mut weeks: Vec<Element<'_, Message>> = vec![head.into(), line().into()];
    for week in dates.chunks(7) {
        let mut cells: Vec<Element<'_, Message>> = Vec::new();
        for (index, &date) in week.iter().enumerate() {
            if index > 0 {
                cells.push(vline().into());
            }
            cells.push(cell(date));
        }
        weeks.push(row(cells).height(Length::Fill).into());
        weeks.push(line().into());
    }
    column(weeks).height(Length::Fill).into()
}

fn switch<'a>(on: bool, edit: fn(bool) -> Edit, c: Colors) -> Element<'a, Message> {
    toggler(on)
        .on_toggle(move |on| Message::Draft(edit(on)))
        .size(22)
        .style(style::switch(c))
        .into()
}

fn title_input(draft: &Draft, size: f32) -> text_input::TextInput<'_, Message> {
    text_input(&t!("event.title_placeholder"), &draft.title)
        .id(DRAFT_TITLE)
        .on_input(|title| Message::Draft(Edit::Title(title)))
        .on_submit(Message::SaveDraft)
        .size(size)
        .font(weight(SANS, font::Weight::Bold))
        .padding(0)
}

fn attendees(draft: &Draft, c: Colors) -> Element<'_, Message> {
    container(recipients_view(
        Field::Attendees,
        &draft.attendees,
        !draft.saving,
        c,
    ))
    .padding([2, 8])
    .width(Length::Fill)
    .style(style::boxed(c.panel2, c, 8.0))
    .into()
}

/// The small card from the drag-to-create design: title, when, Teams, people.
fn quick_card(draft: &Draft, c: Colors) -> Element<'_, Message> {
    let teams = container(
        row![
            container(icon(icons::VIDEO, 16.0, c.accent))
                .center(32)
                .style(style::rounded(c.accent_soft, 8.0)),
            column![
                text(t!("event.teams")).font(weight(SANS, font::Weight::Semibold)),
                text(t!("event.join_link_short")).size(11.5).color(c.muted),
            ]
            .width(Length::Fill),
            switch(draft.teams, Edit::Teams, c),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([8, 10])
    .style(style::floating(c, c.panel, 9.0));
    let actions = row![
        button(text(t!("event.more")).size(12.5).color(c.accent))
            .padding([6, 4])
            .style(style::icon_button(c))
            .on_press(Message::Draft(Edit::Expand)),
        space::horizontal(),
        button(text(t!("event.cancel")).color(c.muted))
            .height(32)
            .padding([6, 12])
            .style(style::icon_button(c))
            .on_press(Message::DiscardDraft),
        button(text(t!("event.save")).font(weight(SANS, font::Weight::Semibold)))
            .height(32)
            .padding([6, 14])
            .style(style::accent_button(c))
            .on_press_maybe((!draft.saving).then_some(Message::SaveDraft)),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    opaque(
        container(
            column![
                title_input(draft, 16.0).style(style::bare_input(c)),
                row![
                    icon(icons::CLOCK, 15.0, c.muted),
                    text(draft.when()).size(12.5).color(c.muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                teams,
                attendees(draft, c),
                actions,
            ]
            .spacing(12),
        )
        .width(320)
        .padding(14)
        .style(style::floating(c, c.panel2, 12.0)),
    )
}

/// The full new-event form from the design, over a dimmed calendar.
pub fn dialog<'a>(app: &'a App, draft: &'a Draft, c: Colors) -> Element<'a, Message> {
    let section = |label: String, content: Element<'a, Message>| -> Element<'a, Message> {
        column![text(label).size(11).color(c.muted), content]
            .spacing(6)
            .into()
    };
    let field = |content: Element<'a, Message>| {
        container(content)
            .height(38)
            .width(Length::Fill)
            .padding([0, 10])
            .center_y(38)
            .style(style::boxed(c.panel2, c, 8.0))
    };
    let bare = |placeholder: &str, value: &str, edit: Option<fn(String) -> Edit>| {
        text_input(placeholder, value)
            .on_input_maybe(edit.map(|edit| move |typed| Message::Draft(edit(typed))))
            .on_submit(Message::SaveDraft)
            .style(style::bare_input(c))
            .padding(0)
            .size(13)
    };
    let timed = (!draft.all_day).then_some(());

    let calendar = app.calendars.get(draft.calendar);
    let swatch = style::SWATCHES[draft.calendar % style::SWATCHES.len()];
    let calendar_button = button(
        row![
            container(space())
                .width(10)
                .height(10)
                .style(style::rounded(swatch, 3.0)),
            text(calendar.map_or("", |calendar| calendar.name.as_str())).size(12.5),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .height(28)
    .padding([5, 10])
    .style(style::outline_button(c))
    .on_press_maybe(
        (app.calendars.len() > 1 && draft.editing.is_none())
            .then(|| Message::Draft(Edit::Calendar((draft.calendar + 1) % app.calendars.len()))),
    );
    let header = row![
        text(if draft.editing.is_some() {
            t!("event.edit_title")
        } else {
            t!("event.new_title")
        })
        .size(15)
        .font(weight(SANS, font::Weight::Bold)),
        calendar_button,
        space::horizontal(),
        icon_button(
            icons::CLOSE,
            t!("event.close"),
            Some(Message::DiscardDraft),
            c
        ),
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let repeat = match REPEATS[draft.repeat] {
        None => t!("event.repeat_none"),
        Some("Daily") => t!("event.repeat_daily"),
        Some("Weekly") => t!("event.repeat_weekly"),
        Some(_) => t!("event.repeat_monthly"),
    };
    let when = column![
        row![
            field(
                row![
                    icon(icons::CALENDAR, 15.0, c.muted),
                    bare(&t!("event.date_hint"), &draft.date, Some(Edit::Date)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            ),
            field(
                row![
                    icon(icons::CLOCK, 15.0, c.muted),
                    bare(
                        "09:00",
                        &draft.start,
                        timed.map(|()| Edit::Start as fn(String) -> Edit)
                    )
                    .width(46),
                    text("→").color(c.muted),
                    bare(
                        "10:00",
                        &draft.end,
                        timed.map(|()| Edit::End as fn(String) -> Edit)
                    )
                    .width(46),
                    space::horizontal(),
                    text(draft.duration()).size(11).color(c.muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into()
            ),
        ]
        .spacing(8),
        row![
            button(
                row![
                    icon(icons::REPEAT, 15.0, c.muted),
                    text(repeat).size(13).width(Length::Fill),
                    icon(icons::CHEVRON_DOWN, 14.0, c.muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(38)
            .padding([0, 10])
            .style(style::outline_button(c))
            .on_press_maybe((!draft.recurring).then_some(Message::Draft(Edit::NextRepeat))),
            row![
                switch(draft.all_day, Edit::AllDay, c),
                text(t!("event.all_day")),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .height(38)
            .width(Length::Fill)
            .padding([0, 4]),
        ]
        .spacing(8),
    ]
    .spacing(8);

    let kind = |teams: bool, paths: &'static str, label, hint| {
        let chosen = draft.teams == teams;
        button(
            row![
                icon(paths, 18.0, if chosen { c.accent } else { c.muted }),
                column![
                    text(label).font(weight(SANS, font::Weight::Semibold)),
                    text(hint).size(11.5).color(c.muted),
                ],
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding([10, 12])
        .style(style::choice_card(c, chosen))
        .on_press(Message::Draft(Edit::Teams(teams)))
    };
    let kinds = row![
        kind(
            false,
            icons::PIN,
            t!("event.in_person"),
            t!("event.in_person_hint")
        ),
        kind(
            true,
            icons::VIDEO,
            t!("event.teams"),
            t!("event.teams_hint")
        ),
    ]
    .spacing(8);

    let place: Element<'_, Message> = if draft.teams {
        container(
            row![
                container(icon(icons::VIDEO, 16.0, c.accent))
                    .center(32)
                    .style(style::rounded(c.accent_soft, 8.0)),
                column![
                    text(t!("event.teams_link")).font(weight(SANS, font::Weight::Semibold)),
                    text(t!("event.teams_link_hint")).size(11.5).color(c.muted),
                ],
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([12, 14])
        .style(style::floating(c, c.panel2, 10.0))
        .into()
    } else {
        section(
            t!("event.location").into(),
            field(
                row![
                    icon(icons::PIN, 15.0, c.muted),
                    bare(
                        &t!("event.in_person_hint"),
                        &draft.location,
                        Some(Edit::Location)
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .into(),
            )
            .into(),
        )
    };

    let left = column![
        title_input(draft, 22.0)
            .style(style::bare_input(c))
            .padding([8, 0]),
        when,
        section(t!("event.meeting_type").into(), kinds.into()),
        place,
    ]
    .spacing(18)
    .width(Length::FillPortion(42));

    let people = draft.attendees.chips.len();
    let right = column![
        section(
            t!("event.attendees", count = people).into(),
            attendees(draft, c)
        ),
        section(
            t!("event.description").into(),
            container(
                text_editor(&draft.description)
                    .on_action(|action| Message::Draft(Edit::Description(action)))
                    .height(140)
                    .padding([10, 12])
                    .style(style::bare_editor(c)),
            )
            .style(style::boxed(c.panel2, c, 8.0))
            .into(),
        ),
    ]
    .spacing(18)
    .width(Length::FillPortion(38));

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
    let footer = row![
        outline_button(
            icons::BELL,
            reminder,
            Some(Message::Draft(Edit::NextReminder)),
            c
        ),
        button(
            row![
                container(space())
                    .width(8)
                    .height(8)
                    .style(style::rounded(swatch, 2.0)),
                text(show_as).size(12.5),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .height(Length::Fill),
        )
        .height(30)
        .padding([0, 10])
        .style(style::outline_button(c))
        .on_press(Message::Draft(Edit::NextShowAs)),
        space::horizontal(),
        button(text(t!("event.discard")).color(c.muted))
            .height(36)
            .padding([8, 14])
            .style(style::icon_button(c))
            .on_press(Message::DiscardDraft),
        container(text("Ctrl ↵").size(11).font(MONO))
            .padding([3, 6])
            .style(style::boxed(c.panel2, c, 5.0)),
        button(
            row![
                icon(icons::SENT, 16.0, c.on_accent),
                text(send).font(weight(SANS, font::Weight::Semibold)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .height(Length::Fill),
        )
        .height(36)
        .padding([0, 16])
        .style(style::accent_button(c))
        .on_press_maybe((!draft.saving).then_some(Message::SaveDraft)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let line = || rule::horizontal(1).style(style::line(c));
    let form = container(column![
        container(header).center_y(56).padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 0.0,
            left: 22.0,
        }),
        line(),
        scrollable(row![left, right].spacing(28).padding([22, 24])).height(Length::Shrink),
        line(),
        container(footer).center_y(64).padding(Padding {
            top: 0.0,
            right: 16.0,
            bottom: 0.0,
            left: 24.0,
        }),
    ])
    .max_width(980)
    .style(style::floating(c, c.panel, 14.0));
    opaque(
        container(form)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .padding(Padding {
                top: 64.0,
                right: 24.0,
                bottom: 24.0,
                left: 24.0,
            })
            .style(style::backdrop),
    )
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

/// The open event, as the design's right-hand panel.
pub fn details<'a>(app: &'a App, c: Colors) -> Element<'a, Message> {
    let pane = |content: Element<'a, Message>| -> Element<'a, Message> {
        container(content)
            .width(320)
            .height(Length::Fill)
            .style(style::pane(c.panel, c))
            .into()
    };
    let Some(event) = app.open_event() else {
        return pane(empty_pane(icons::CALENDAR, t!("calendar.pick"), c));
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
        .map_or("", |calendar| calendar.name.as_str());

    // Deleting asks once more: a second click on the same event confirms.
    let delete: Element<'_, Message> = if app.deleting.as_ref() == Some(&event.id) {
        row![
            button(text(t!("event.cancel")).size(12.5).color(c.muted))
                .padding([6, 8])
                .style(style::icon_button(c))
                .on_press(Message::CancelDelete),
            outline_button(
                icons::TRASH,
                t!("calendar.delete_confirm"),
                Some(Message::DeleteEvent),
                c
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    } else {
        icon_button(
            icons::TRASH,
            t!("calendar.delete"),
            Some(Message::DeleteEvent),
            c,
        )
    };
    let edit = (event.is_organizer && !event.is_cancelled).then(|| {
        icon_button(
            icons::PEN,
            t!("calendar.edit"),
            detail.is_some().then_some(Message::EditEvent),
            c,
        )
    });
    let mut parts: Vec<Element<'_, Message>> = vec![
        row![
            container(text(calendar).size(11).font(MONO).color(foreground))
                .padding([3, 8])
                .style(style::rounded(background, 6.0)),
            space::horizontal(),
        ]
        .push(edit)
        .push(delete)
        .align_y(Alignment::Center)
        .into(),
    ];
    if event.is_cancelled {
        parts.push(
            text(t!("calendar.cancelled"))
                .size(12)
                .font(weight(MONO, font::Weight::Semibold))
                .color(c.accent)
                .into(),
        );
    }
    parts.push(
        text(event.subject())
            .size(19)
            .font(weight(SANS, font::Weight::Bold))
            .into(),
    );

    let info = |paths: &'static str, value: String| -> Element<'_, Message> {
        row![icon(paths, 16.0, c.muted), text(value)]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
    };
    let mut rows = Vec::new();
    if let Some(start) = event.starts_at() {
        let day = outlook::agenda_day(start.date_naive(), Local::now().date_naive());
        rows.push(info(
            icons::CLOCK,
            format!("{day} · {}", event.time_range()),
        ));
    }
    if !event.location().is_empty() {
        rows.push(info(icons::PIN, event.location().to_owned()));
    }
    if event.recurring() {
        rows.push(info(icons::REPEAT, t!("calendar.recurring").into()));
    }
    if event.is_reminder_on {
        rows.push(info(
            icons::BELL,
            t!(
                "calendar.reminder",
                minutes = event.reminder_minutes_before_start
            )
            .into(),
        ));
    }
    parts.push(column(rows).spacing(10).into());

    if let Some(url) = detail.and_then(|detail| detail.join_url.clone()) {
        parts.push(
            button(
                row![
                    icon(icons::VIDEO, 17.0, c.on_accent),
                    text(t!("calendar.join")).font(weight(SANS, font::Weight::Semibold)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(40)
            .padding([0, 12])
            .style(style::accent_button(c))
            .on_press(Message::OpenLink(url))
            .into(),
        );
    }

    if !event.is_organizer && event.response_requested && !event.is_cancelled {
        let answer = |action: &'static str, response: &str, label| -> Element<'_, Message> {
            let chosen = event.response() == response;
            button(
                container(
                    text(label)
                        .size(12.5)
                        .color(if chosen { c.text } else { c.muted })
                        .font(if chosen {
                            weight(SANS, font::Weight::Semibold)
                        } else {
                            SANS
                        }),
                )
                .center(Length::Fill),
            )
            .width(Length::Fill)
            .height(34)
            .padding(0)
            .style(style::segment_button(c, chosen))
            .on_press(Message::Answer(action))
            .into()
        };
        let vline = || rule::vertical(1).style(style::line(c));
        parts.push(
            container(
                row![
                    answer("accept", "Accepted", t!("calendar.accept")),
                    vline(),
                    answer(
                        "tentativelyaccept",
                        "TentativelyAccepted",
                        t!("calendar.maybe")
                    ),
                    vline(),
                    answer("decline", "Declined", t!("calendar.decline")),
                ]
                .height(34),
            )
            .padding(1)
            .style(style::boxed(c.panel, c, 8.0))
            .into(),
        );
    }

    if let Some(detail) = detail.filter(|detail| !detail.attendees.is_empty()) {
        let mut people = vec![
            text(t!("calendar.attendees", count = detail.attendees.len()))
                .size(11)
                .font(MONO)
                .color(c.muted)
                .into(),
        ];
        people.extend(detail.attendees.iter().map(|(name, response)| {
            let (label, color) = match response.as_str() {
                "Organizer" => (t!("calendar.organizer_role"), c.muted),
                "Accepted" => (t!("calendar.accepted"), c.events[2].1),
                "TentativelyAccepted" => (t!("calendar.tentative"), c.muted),
                "Declined" => (t!("calendar.declined"), c.muted),
                _ => (t!("calendar.no_response"), c.muted),
            };
            row![
                style::avatar(name, 26.0),
                text(name)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::None),
                text(label).size(12).color(color),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .height(36)
            .into()
        }));
        parts.push(column(people).into());
    }

    if let Some(detail) = detail.filter(|detail| !detail.note.is_empty()) {
        parts.push(
            container(body_view(&detail.note, None, app.dark))
                .width(Length::Fill)
                .padding(12)
                .style(style::rounded(c.panel2, 8.0))
                .into(),
        );
    }

    pane(scrollable(column(parts).spacing(18).padding(20)).into())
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
