//! The mail view: folders, the message list and the reading pane.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText,
    StrikethroughStyle, StyledText, UnderlineStyle, deferred, div, img, prelude::*, px, relative,
};
use rust_i18n::t;

use crate::outlook::{self, Mail};
use crate::style::{self, Colors, MONO, icon, icons};
use crate::ui::{
    Root, empty_pane, hline, icon_button, on, outline_button, tinted_icon_button, vline,
};
use crate::{
    App, LOAD_MORE_WITHIN, Message, Respond, folder_icon, has_children, html, readable,
    shown_background, visible_folders,
};

pub fn sidebar(app: &App, c: Colors, cx: &mut Context<Root>) -> impl IntoElement + use<> {
    let new_mail = div()
        .id("new-mail")
        .h(px(38.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .rounded(px(8.))
        .bg(c.accent)
        .text_color(c.on_accent)
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|button| button.opacity(0.9))
        .on_click(on(cx, Message::NewMail))
        .child(icon(icons::PEN, 16.0, c.on_accent))
        .child(t!("compose.new").to_string());
    let folders: Vec<_> = visible_folders(&app.folders, &app.expanded)
        .map(|(index, folder)| {
            let open = app.expanded.contains(&folder.id);
            let chevron = if has_children(&app.folders, index) {
                div()
                    .id(("chevron", index))
                    .p(px(2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|chevron| chevron.bg(c.sel))
                    .on_click(on(cx, Message::ToggleFolder(folder.id.clone())))
                    .child(icon(
                        if open {
                            icons::CHEVRON_DOWN
                        } else {
                            icons::CHEVRON_RIGHT
                        },
                        12.0,
                        c.muted,
                    ))
                    .into_any_element()
            } else {
                div().w(px(16.)).flex_none().into_any_element()
            };
            let selected = app.folder.as_ref() == Some(&folder.id);
            // A folded shared mailbox shows its inbox's count, which comes right after it.
            let unread = match folder.is_shared_root() && !open {
                true => app
                    .folders
                    .get(index + 1)
                    .map_or(0, |inbox| inbox.unread_item_count),
                false => folder.unread_item_count,
            };
            let row = div()
                .id(("folder", index))
                .h(px(32.))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .rounded(px(7.))
                .cursor_pointer()
                .when(selected, |row| row.bg(c.sel))
                .hover(|row| row.bg(c.sel))
                .when(selected || unread > 0, |row| {
                    row.font_weight(FontWeight::SEMIBOLD)
                })
                // A shared mailbox's heading holds no mail: it folds open like Outlook's.
                .on_click(on(
                    cx,
                    if folder.is_shared_root() {
                        Message::ToggleFolder(folder.id.clone())
                    } else {
                        Message::SelectFolder(folder.id.clone())
                    },
                ))
                .child(icon(
                    folder_icon(index, folder),
                    16.0,
                    if selected { c.accent } else { c.muted },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(folder.display_name.clone()),
                )
                .when(unread > 0, |row| {
                    row.child(
                        div()
                            .text_size(px(11.))
                            .font_family(MONO)
                            .text_color(c.accent)
                            .child(unread.to_string()),
                    )
                });
            div()
                .flex()
                .items_center()
                .pl(px(14.0 * folder.depth as f32))
                .child(chevron)
                .child(row)
        })
        .collect();
    div()
        .w(px(240.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .px(px(10.))
        .py(px(14.))
        .bg(c.panel2)
        .child(new_mail)
        .child(
            div()
                .pt(px(14.))
                .pb(px(6.))
                .px(px(10.))
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(t!("sidebar.folders").to_string()),
        )
        .child(
            div()
                .id("folders")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(1.))
                .children(folders),
        )
}

pub fn list(root: &Root, c: Colors, cx: &mut Context<Root>) -> impl IntoElement + use<> {
    let app = &root.app;
    let folder = app
        .folders
        .iter()
        .find(|folder| app.folder.as_ref() == Some(&folder.id));
    let (title, subtitle) = match &app.searching {
        Some(query) => (
            t!("list.search_results").to_string(),
            format!("“{}”", style::clip(query, 24)),
        ),
        None => (
            folder.map_or(String::new(), |folder| folder.display_name.clone()),
            t!(
                "list.unread",
                count = folder.map_or(0, |folder| folder.unread_item_count)
            )
            .to_string(),
        ),
    };
    let head = div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(18.))
        .pr(px(10.))
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::BOLD)
                .truncate()
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(subtitle),
        )
        .child(div().flex_1())
        .child(icon_button(
            "refresh",
            icons::REFRESH,
            t!("list.refresh"),
            Some(Message::Tick),
            c,
            cx,
        ));
    let today = chrono::Local::now().date_naive();
    let mut items: Vec<AnyElement> = Vec::new();
    let mut group = None;
    for (index, mail) in app.mails.iter().enumerate() {
        let at = mail.received_at();
        // Search results come best match first, so day headings would jump around.
        let label = at
            .filter(|_| app.searching.is_none())
            .map(|at| outlook::day_group(&at, today));
        if label.is_some() && label != group {
            items.push(
                div()
                    .pt(px(12.))
                    .pb(px(6.))
                    .px(px(16.))
                    .text_size(px(11.))
                    .font_family(MONO)
                    .text_color(c.muted)
                    .child(label.clone().unwrap_or_default().to_string())
                    .into_any_element(),
            );
            group = label;
        }
        let time = at
            .map(|at| outlook::list_time(&at, today))
            .unwrap_or_default();
        let selected = app.open.as_ref() == Some(&mail.id);
        items.push(mail_row(index, mail, selected, time, c, cx).into_any_element());
    }
    let scroll = root.list_scroll.clone();
    div()
        .w(px(380.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .child(head)
        .child(hline(c))
        .child(
            div()
                .id("mails")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&root.list_scroll)
                .px(px(6.))
                .pb(px(8.))
                // Near the end the next page is fetched.
                .on_scroll(cx.listener(move |root, _, _, cx| {
                    let left = scroll.max_offset().y + scroll.offset().y;
                    root.send(Message::ListScrolled(left < px(LOAD_MORE_WITHIN)), cx)
                }))
                .children(items),
        )
}

fn mail_row(
    index: usize,
    mail: &Mail,
    selected: bool,
    time: String,
    c: Colors,
    cx: &mut Context<Root>,
) -> impl IntoElement + use<> {
    let unread = !mail.is_read;
    let strong = if unread {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    let top = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(strong)
                .child(mail.sender().to_string()),
        )
        .when(mail.has_attachments, |top| {
            top.child(icon(icons::ATTACHMENT, 13.0, c.muted))
        })
        .when(mail.flagged(), |top| {
            top.child(icon(icons::FLAG, 13.0, c.accent))
        })
        .child(
            div()
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(if unread { c.accent } else { c.muted })
                .child(time),
        );
    div()
        .id(("mail", index))
        .flex()
        .gap(px(8.))
        .pt(px(11.))
        .pb(px(11.))
        .pl(px(6.))
        .pr(px(14.))
        .rounded(px(8.))
        .cursor_pointer()
        .when(selected, |row| row.bg(c.sel))
        .hover(|row| row.bg(c.sel))
        .on_click(on(cx, Message::Open(mail.id.clone())))
        .child(
            div()
                .mt(px(13.))
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .when(unread, |dot| dot.bg(c.accent)),
        )
        .child(style::avatar(&mail.sender(), 32.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(top)
                .child(
                    div()
                        .truncate()
                        .font_weight(strong)
                        .child(mail.subject().to_string()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(c.muted)
                        .child(style::clip(mail.preview(), 80)),
                ),
        )
}

/// The right pane: the open message, or what stands in for it.
pub fn reading(root: &Root, c: Colors, cx: &mut Context<Root>) -> impl IntoElement + use<> {
    let app = &root.app;
    let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
    match (&app.compose, app.open_mail()) {
        (Some(compose), _) => pane.child(crate::compose::view(root, compose, c, cx)),
        (None, Some(mail)) => match &app.pdf {
            Some(pdf) if pdf.mail == mail.id => pdf_view(pane, pdf, c, cx),
            _ => message(pane, app, mail, c, cx),
        },
        (None, None) => pane.child(empty_pane(icons::MAIL, t!("reading.pick").into(), c)),
    }
}

/// A PDF attachment's pages, in place of the message.
fn pdf_view(pane: Div, pdf: &crate::Pdf, c: Colors, cx: &mut Context<Root>) -> Div {
    let toolbar = div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(16.))
        .child(icon_button(
            "close-pdf",
            icons::CLOSE,
            t!("pdf.back"),
            Some(Message::ClosePdf),
            c,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(pdf.name.clone()),
        )
        .child(outline_button(
            "save-pdf",
            icons::DOWNLOAD,
            t!("pdf.save"),
            Some(Message::Attachment {
                id: pdf.attachment.clone(),
                save: true,
            }),
            c,
            cx,
        ))
        .child(outline_button(
            "open-pdf",
            icons::EXTERNAL,
            t!("pdf.open_in_app"),
            Some(Message::OpenPdfExternally),
            c,
            cx,
        ));
    let pages = pdf.pages.iter().map(|page| img(page.clone()).w_full());
    pane.child(toolbar).child(hline(c)).child(
        div()
            .id("pdf")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(900.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(32.))
                    .py(px(20.))
                    .children(pages),
            ),
    )
}

/// The button that moves the open mail, with the folders of its mailbox under it once pressed.
fn move_button(app: &App, mail: &Mail, c: Colors, cx: &mut Context<Root>) -> Div {
    let button = div().relative().child(icon_button(
        "move",
        icons::FOLDER,
        t!("reading.move"),
        Some(Message::MoveMenu(true)),
        c,
        cx,
    ));
    if !app.move_menu {
        return button;
    }
    let current = mail.parent_folder_id.as_ref().or(app.folder.as_ref());
    let folders: Vec<_> = app
        .folders
        .iter()
        .enumerate()
        .filter(|(_, folder)| {
            !folder.is_shared_root()
                && Some(&folder.id) != current
                && outlook::same_mailbox(&folder.id, &mail.id)
        })
        .map(|(index, folder)| {
            let depth = folder.depth.saturating_sub(folder.top_depth());
            div()
                .id(("move-to", index))
                .h(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .pl(px(8.0 + 14.0 * depth as f32))
                .pr(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|row| row.bg(c.sel))
                .on_click(on(cx, Message::MoveTo(folder.id.clone())))
                .child(icon(folder_icon(index, folder), 16.0, c.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(folder.display_name.clone()),
                )
        })
        .collect();
    // Floats over the mail, as the address suggestions do over the compose.
    let menu = div()
        .id("move-menu")
        .absolute()
        .top_full()
        .left_0()
        .w(px(260.))
        .max_h(px(360.))
        .overflow_y_scroll()
        .occlude()
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.line)
        .bg(c.panel)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(1.))
        .on_mouse_down_out(cx.listener(|root, _, _, cx| root.send(Message::MoveMenu(false), cx)))
        .children(folders);
    button.child(deferred(menu))
}

fn message(pane: Div, app: &App, mail: &Mail, c: Colors, cx: &mut Context<Root>) -> Div {
    let toolbar = div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(16.))
        .child(outline_button(
            "reply",
            icons::REPLY,
            t!("reading.reply"),
            Some(Message::Respond(Respond::Reply)),
            c,
            cx,
        ))
        .child(outline_button(
            "reply-all",
            icons::REPLY_ALL,
            t!("reading.reply_all"),
            Some(Message::Respond(Respond::ReplyAll)),
            c,
            cx,
        ))
        .child(outline_button(
            "forward",
            icons::FORWARD,
            t!("reading.forward"),
            Some(Message::Respond(Respond::Forward)),
            c,
            cx,
        ))
        .child(vline(c).h(px(20.)))
        .child(icon_button(
            "archive",
            icons::ARCHIVE,
            t!("reading.archive"),
            Some(Message::Archive),
            c,
            cx,
        ))
        .child(move_button(app, mail, c, cx))
        .child(tinted_icon_button(
            "read",
            icons::MAIL,
            if mail.is_read {
                t!("reading.mark_unread")
            } else {
                t!("reading.mark_read")
            },
            Some(Message::ToggleRead),
            c,
            if mail.is_read { c.muted } else { c.accent },
            cx,
        ))
        .child(tinted_icon_button(
            "flag",
            icons::FLAG,
            if mail.flagged() {
                t!("reading.unflag")
            } else {
                t!("reading.flag")
            },
            Some(Message::ToggleFlag),
            c,
            if mail.flagged() { c.accent } else { c.muted },
            cx,
        ))
        .child(icon_button(
            "delete",
            icons::TRASH,
            t!("reading.delete"),
            Some(Message::Delete),
            c,
            cx,
        ))
        .child(div().flex_1())
        .child(outline_button(
            "open-in-browser",
            icons::EXTERNAL,
            t!("reading.open_in_browser"),
            app.body_html.as_ref().map(|_| Message::OpenInBrowser),
            c,
            cx,
        ));
    let sender = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(style::avatar(&mail.sender(), 40.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(mail.sender().to_string()),
                )
                .when(!app.body_to.is_empty(), |names| {
                    names.child(
                        div()
                            .text_size(px(12.5))
                            .text_color(c.muted)
                            .child(t!("reading.to", names = app.body_to.join(", ")).to_string()),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_family(MONO)
                .text_color(c.muted)
                .child(
                    mail.received_at()
                        .map(|at| outlook::long_time(&at, " · "))
                        .unwrap_or_default(),
                ),
        );
    let attachments = app
        .attachments
        .iter()
        .enumerate()
        .map(|(index, attachment)| {
            let open = |save| Message::Attachment {
                id: attachment.id.clone(),
                save,
            };
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .id(("attachment", index))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(c.line)
                        .cursor_pointer()
                        .hover(|button| button.bg(c.sel))
                        .on_click(on(cx, open(false)))
                        .child(icon(icons::ATTACHMENT, 15.0, c.text))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(attachment.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_family(MONO)
                                .text_color(c.muted)
                                .child(attachment.size_label()),
                        ),
                )
                .child(icon_button(
                    ("save-attachment", index),
                    icons::DOWNLOAD,
                    t!("attachment.save_downloads"),
                    Some(open(true)),
                    c,
                    cx,
                ))
        })
        .collect::<Vec<_>>();
    let blocked = !app.prefs.load_images
        && !app.show_images
        && app.body.iter().any(|span| span.remote_image().is_some());
    let notice = blocked.then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel2)
            .child(icon(icons::IMAGE, 14.0, c.muted))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(c.muted)
                    .child(t!("reading.images_blocked").to_string()),
            )
            .child(outline_button(
                "load-images",
                icons::DOWNLOAD,
                t!("reading.load_images"),
                Some(Message::LoadImages),
                c,
                cx,
            ))
    });
    pane.child(toolbar).child(hline(c)).child(
        div()
            .id("reading")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(px(820.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .px(px(32.))
                    .py(px(26.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .child(mail.subject().to_string()),
                    )
                    .child(sender)
                    .when(!attachments.is_empty(), |page| {
                        page.child(div().flex().flex_wrap().gap(px(10.)).children(attachments))
                    })
                    .children(notice)
                    .child(body(&app.body, Some(&app.images), app.dark, cx)),
            ),
    )
}

/// A mail's text, images and colored blocks.
pub fn body(
    spans: &[html::Span],
    images: Option<&HashMap<usize, Arc<gpui::Image>>>,
    dark: bool,
    cx: &mut Context<Root>,
) -> Div {
    let mut texts = 0;
    blocks(spans, 0..spans.len(), 0, None, images, dark, &mut texts, cx)
}

#[allow(clippy::too_many_arguments)]
fn blocks(
    spans: &[html::Span],
    range: Range<usize>,
    depth: usize,
    back: Option<[u8; 3]>,
    images: Option<&HashMap<usize, Arc<gpui::Image>>>,
    dark: bool,
    texts: &mut usize,
    cx: &mut Context<Root>,
) -> Div {
    let rgb = |[r, g, b]: [u8; 3]| style::hex(u32::from_be_bytes([0, r, g, b]));
    let mut out = div().w_full().flex().flex_col().gap(px(10.));
    let mut at = range.start;
    while at < range.end {
        let part = &spans[at];
        if let Some(frame) = part.frames.get(depth) {
            let stop = (at..range.end)
                .find(|&i| spans[i].frames.get(depth).map(|f| f.id) != Some(frame.id))
                .unwrap_or(range.end);
            let background = shown_background(frame, dark);
            let inner = background.or(back);
            let inner = blocks(spans, at..stop, depth + 1, inner, images, dark, texts, cx);
            let boxed = background.is_some() || frame.border.is_some();
            out = out.child(
                inner
                    .rounded(px(4.))
                    .when(boxed, |inner| inner.p(px(14.)))
                    .when_some(background, |inner, back| inner.bg(rgb(back)))
                    .when_some(frame.border, |inner, border| {
                        inner.border_1().border_color(rgb(border))
                    }),
            );
            at = stop;
        } else if part.image.is_some() {
            match images.and_then(|images| images.get(&at)) {
                Some(image) => {
                    out = out.child(img(image.clone()).max_w_full());
                }
                // Not loaded (yet): the alt text stands in.
                None => out = out.children(text(&spans[at..=at], back, dark, texts, cx)),
            }
            at += 1;
        } else {
            // shortcut: one text block has one size, so a change of size starts a new block;
            // lay out runs by hand if a mail needs sizes mixed within a line.
            let size = part.shown_size();
            let stop = (at..range.end)
                .find(|&i| {
                    spans[i].frames.len() > depth
                        || spans[i].image.is_some()
                        || spans[i].shown_size() != size
                })
                .unwrap_or(range.end);
            out = out.children(text(&spans[at..stop], back, dark, texts, cx));
            at = stop;
        }
    }
    out
}

fn text(
    spans: &[html::Span],
    back: Option<[u8; 3]>,
    dark: bool,
    texts: &mut usize,
    cx: &mut Context<Root>,
) -> Option<Div> {
    if spans.iter().all(|part| part.text.trim().is_empty()) {
        return None;
    }
    let last = spans.len() - 1;
    let mut all = String::new();
    let mut highlights = Vec::new();
    let mut links = Vec::new();
    for (at, part) in spans.iter().enumerate() {
        // The line breaks around a block are its frame's padding now.
        let mut words = part.text.as_str();
        if at == 0 {
            words = words.trim_start_matches('\n');
        }
        if at == last {
            words = words.trim_end_matches('\n');
        }
        let range = all.len()..all.len() + words.len();
        all.push_str(words);
        if range.is_empty() {
            continue;
        }
        let color = readable(part.color, back, dark);
        highlights.push((
            range.clone(),
            HighlightStyle {
                color: color.map(Into::into),
                font_weight: part.bold.then_some(FontWeight::BOLD),
                font_style: part.italic.then_some(FontStyle::Italic),
                underline: (part.link.is_some() || part.underline).then(|| UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: part.strike.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ));
        if let Some(link) = &part.link {
            links.push((range, link.clone()));
        }
    }
    *texts += 1;
    let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    let root = cx.entity().downgrade();
    let styled = StyledText::new(all).with_highlights(highlights);
    Some(
        div()
            .text_size(px(spans[0].shown_size()))
            .line_height(relative(1.6))
            .child(
                InteractiveText::new(("body-text", *texts), styled).on_click(
                    ranges,
                    move |link, _, cx| {
                        let url = urls[link].clone();
                        let _ = root.update(cx, |root, cx| root.send(Message::OpenLink(url), cx));
                    },
                ),
            ),
    )
}
