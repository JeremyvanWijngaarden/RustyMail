//! The calendar from the design: a sidebar with a small month and the calendars, a time grid, and the open event.

use chrono::{Datelike, Days, Local, NaiveDate, Timelike};
use iced::widget::{button, column, container, pin, row, rule, scrollable, space, stack, text};
use iced::{Alignment, Color, Element, Length, Padding, font};
use rust_i18n::t;

use crate::outlook::{self, Event};
use crate::style::{self, Colors, MONO, SANS, icon, icons, weight};
use crate::{App, Message, body_view, empty_pane, icon_button, outline_button};

/// Pixels per hour in the time grid.
const HOUR: f32 = 68.0;
/// Width of the hour labels left of the grid.
const GUTTER: f32 = 56.0;
pub const GRID: &str = "calendar-grid";
/// The grid opens scrolled to 08:00, where the working day starts.
pub const OPENS_AT: f32 = 8.0 * HOUR;
/// Outlook Web's own new-event form; creating events here comes later.
pub const NEW_EVENT_URL: &str = "https://outlook.office.com/calendar/deeplink/compose";

/// How many days the grid shows, as the tabs in the design.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Range {
    Day,
    #[default]
    WorkWeek,
    Week,
}

impl Range {
    pub fn first(self, day: NaiveDate) -> NaiveDate {
        match self {
            Range::Day => day,
            _ => outlook::monday_of(day),
        }
    }

    fn count(self) -> u64 {
        match self {
            Range::Day => 1,
            Range::WorkWeek => 5,
            Range::Week => 7,
        }
    }

    /// Days the previous and next buttons move.
    pub fn step(self) -> u64 {
        if self == Range::Day { 1 } else { 7 }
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
    .on_press(Message::OpenLink(NEW_EVENT_URL.into()));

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
            } else if (first_shown..=last_shown).contains(&day) {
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
    let step = Days::new(app.range.step());
    let (previous, next) = if app.range == Range::Day {
        (t!("calendar.previous_day"), t!("calendar.next_day"))
    } else {
        (t!("calendar.previous"), t!("calendar.next"))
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
                Some(Message::GoTo(app.day - step)),
                c
            ),
            icon_button(
                icons::CHEVRON_RIGHT,
                next,
                Some(Message::GoTo(app.day + step)),
                c
            ),
        ],
        text(outlook::range_title(first, last))
            .size(16)
            .font(weight(SANS, font::Weight::Bold))
            .wrapping(text::Wrapping::None),
        text(t!("calendar.week_number", number = first.iso_week().week()))
            .size(11)
            .font(MONO)
            .color(c.muted),
        space::horizontal(),
        tabs,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let line = || rule::horizontal(1).style(style::line(c));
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
                    text(style::clip(&event.subject(), 28))
                        .size(12)
                        .font(weight(SANS, font::Weight::Semibold))
                        .color(foreground)
                        .wrapping(text::Wrapping::None),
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
    let mut body: Vec<Element<'_, Message>> = vec![gutter.into()];
    for &date in &dates {
        body.push(vline().into());
        body.push(day_column(app, date, c));
    }

    container(column![
        container(toolbar).center_y(52).padding([0, 16]),
        line(),
        day_head,
        line(),
        row(all_day_row).height(Length::Shrink),
        line(),
        scrollable(row(body).height(total))
            .id(GRID)
            .height(Length::Fill),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(style::pane(c.panel, c))
    .into()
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
        let soft = Color {
            a: 0.85,
            ..foreground
        };
        let time = |at: Option<chrono::DateTime<Local>>| {
            at.map(|at| at.format("%H:%M").to_string())
                .unwrap_or_default()
        };
        let title = |subject: String| {
            text(subject)
                .size(12.5)
                .font(weight(SANS, font::Weight::Semibold))
                .color(foreground)
        };
        let content: Element<'_, Message> = if height < 40.0 {
            row![
                text(time(event.starts_at()))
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
                text(format!(
                    "{}–{}",
                    time(event.starts_at()),
                    time(event.ends_at())
                ))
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
        };
        let block = button(
            container(content)
                .height(Length::Fill)
                .align_y(if height < 40.0 {
                    Alignment::Center
                } else {
                    Alignment::Start
                })
                .clip(true),
        )
        .width(Length::FillPortion(1))
        .height(height)
        .padding(if height < 40.0 { [0, 8] } else { [5, 8] })
        .style(style::event_button(
            c,
            background,
            app.event.as_ref() == Some(&event.id),
        ))
        .on_press(Message::OpenEvent(event.id.clone()));
        let mut slot: Vec<Element<'_, Message>> = Vec::new();
        if lane > 0 {
            slot.push(space().width(Length::FillPortion(lane as u16)).into());
        }
        slot.push(block.into());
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

    let weekend = date.weekday().number_from_monday() > 5;
    container(stack(layers).width(Length::Fill).height(HOUR * 24.0))
        .width(Length::Fill)
        .style(style::pane(if weekend { c.panel2 } else { c.panel }, c))
        .into()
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

    let mut parts: Vec<Element<'_, Message>> = vec![
        container(text(calendar).size(11).font(MONO).color(foreground))
            .padding([3, 8])
            .style(style::rounded(background, 6.0))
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
            container(body_view(&detail.note))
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
}
