//! Writing a mail: recipients with suggestions, subject, body, the quoted original and files.

use gpui::{Context, Div, ExternalPaths, FontWeight, deferred, div, prelude::*, px};
use rust_i18n::t;

use crate::style::{self, Colors, MONO, icon, icons};
use crate::ui::{Root, hline, icon_button, on};
use crate::{Compose, Field, Message, Recipients, Respond, outlook};

/// One line of the compose header: a muted label, then its content.
fn field(label: impl Into<String>, content: impl IntoElement, c: Colors) -> Div {
    div()
        .flex_none()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(20.))
                .py(px(7.))
                .child(
                    div()
                        .w(px(74.))
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(c.muted)
                        .child(label.into()),
                )
                .child(div().flex_1().min_w_0().child(content)),
        )
        .child(hline(c))
}

/// Address chips with a remove button each, then a field for the next address.
pub fn recipients(
    root: &Root,
    which: Field,
    name: &'static str,
    recipients: &Recipients,
    editable: bool,
    c: Colors,
    cx: &mut Context<Root>,
) -> Div {
    let chips = recipients.chips.iter().enumerate().map(|(index, address)| {
        div()
            .h(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(3.))
            .pr(px(8.))
            .rounded(px(13.))
            .border_1()
            .border_color(c.line)
            .bg(c.panel2)
            .child(style::avatar(address, 20.0))
            .child(div().text_size(px(12.5)).child(address.clone()))
            .child(
                div()
                    .id((name, index))
                    .rounded(px(4.))
                    .when(editable, |close| {
                        close
                            .cursor_pointer()
                            .hover(|close| close.bg(c.sel))
                            .on_click(on(cx, Message::RemoveRecipient(which, index)))
                    })
                    .child(icon(icons::CLOSE, 12.0, c.muted)),
            )
    });
    let chips: Vec<_> = chips.collect();
    let line = div()
        .relative()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .children(chips)
        .child(
            div()
                .min_w(px(220.))
                .flex_1()
                .py(px(6.))
                .child(root.field(name)),
        );
    if recipients.suggestions.is_empty() || recipients.typing.trim().is_empty() || !editable {
        return line;
    }
    let options: Vec<_> = recipients
        .options()
        .enumerate()
        .map(|(index, (person, address))| {
            div()
                .id(("suggestion", index))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(index == recipients.highlight, |option| option.bg(c.sel))
                .hover(|option| option.bg(c.sel))
                .on_click(on(cx, Message::PickSuggestion(which, address.clone())))
                .child(style::avatar(&person.name, 24.0))
                .child(
                    div().child(person.name.clone()).child(
                        div()
                            .text_size(px(11.5))
                            .text_color(c.muted)
                            .child(address.clone()),
                    ),
                )
        })
        .collect();
    // Floats over the fields below, as Outlook's suggestions do.
    let menu = div()
        .id(("suggestions", which as usize))
        .absolute()
        .top_full()
        .left_0()
        .w(px(420.))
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
        .on_mouse_down_out(
            cx.listener(move |root, _, _, cx| root.send(Message::DismissSuggestions(which), cx)),
        )
        .children(options);
    line.child(deferred(menu))
}

pub fn view(root: &Root, compose: &Compose, c: Colors, cx: &mut Context<Root>) -> Div {
    let editable = !compose.sending;
    let how = compose.answers.as_ref().map(|(how, _)| *how);
    let title = match how {
        None => t!("compose.new"),
        Some(Respond::Reply) => t!("compose.reply"),
        Some(Respond::ReplyAll) => t!("compose.reply_all"),
        Some(Respond::Forward) => t!("compose.forward"),
    };
    let to = recipients(root, Field::To, "to", &compose.to, editable, c, cx);
    let to = match how {
        Some(Respond::Reply | Respond::ReplyAll) => div().child(compose.to_label.clone()),
        // Cc and Bcc for new mail; Outlook's forward takes only To.
        None if !compose.copies => div()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(to))
            .child(
                div()
                    .id("show-copies")
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(12.5))
                    .text_color(c.muted)
                    .cursor_pointer()
                    .hover(|button| button.bg(c.sel))
                    .on_click(on(cx, Message::ShowCopies))
                    .child("Cc  Bcc"),
            ),
        _ => to,
    };
    let copies = compose.copies.then(|| {
        let cc = recipients(root, Field::Cc, "cc", &compose.cc, editable, c, cx);
        let bcc = recipients(root, Field::Bcc, "bcc", &compose.bcc, editable, c, cx);
        div()
            .flex_none()
            .child(field("Cc", cc, c))
            .child(field("Bcc", bcc, c))
    });
    let subject = div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .map(|subject| match how {
            None => subject.child(root.field("subject")),
            Some(_) => subject.child(compose.subject.clone()),
        });
    let quote = how.map(|_| {
        div().flex_1().min_h_0().px(px(20.)).pb(px(12.)).child(
            div()
                .id("quote")
                .size_full()
                .overflow_y_scroll()
                .px(px(14.))
                .py(px(12.))
                .rounded(px(8.))
                .bg(c.panel2)
                .text_color(c.muted)
                .child(
                    div()
                        .pb(px(4.))
                        .text_size(px(11.))
                        .font_family(MONO)
                        .child(compose.quote_header.clone()),
                )
                .child(div().text_size(px(12.5)).child(compose.quote.clone())),
        )
    });
    let files: Vec<_> = compose
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            div()
                .h(px(26.))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .rounded(px(13.))
                .border_1()
                .border_color(c.line)
                .bg(c.panel2)
                .child(icon(icons::ATTACHMENT, 14.0, c.text))
                .child(div().text_size(px(12.5)).child(file.name.clone()))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_family(MONO)
                        .text_color(c.muted)
                        .child(outlook::size_label(file.bytes.len() as u64)),
                )
                .child(
                    div()
                        .id(("remove-file", index))
                        .rounded(px(4.))
                        .when(editable, |close| {
                            close
                                .cursor_pointer()
                                .hover(|close| close.bg(c.sel))
                                .on_click(on(cx, Message::RemoveFile(index)))
                        })
                        .child(icon(icons::CLOSE, 12.0, c.muted)),
                )
        })
        .collect();
    let send = div()
        .id("send")
        .h(px(36.))
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(14.))
        .rounded(px(8.))
        .bg(c.accent)
        .text_color(c.on_accent)
        .font_weight(FontWeight::SEMIBOLD)
        .map(|send| match editable {
            true => send
                .cursor_pointer()
                .hover(|send| send.opacity(0.9))
                .on_click(on(cx, Message::Send)),
            false => send.opacity(0.6),
        })
        .child(icon(icons::SENT, 15.0, c.on_accent))
        .child(
            if compose.sending {
                t!("compose.sending")
            } else {
                t!("compose.send")
            }
            .to_string(),
        );
    div()
        .size_full()
        .flex()
        .flex_col()
        // Files dropped anywhere on the mail are attached.
        .drag_over::<ExternalPaths>(move |pane, _, _, _| pane.bg(c.accent_soft))
        .on_drop(cx.listener(|root, dropped: &ExternalPaths, _, cx| {
            root.send(Message::Dropped(dropped.paths().to_vec()), cx)
        }))
        .child(
            div()
                .h(px(52.))
                .flex_none()
                .flex()
                .items_center()
                .pl(px(20.))
                .pr(px(16.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .child(title.to_string()),
                )
                .child(div().flex_1())
                .child(icon_button(
                    "close-compose",
                    icons::CLOSE,
                    t!("compose.close"),
                    editable.then_some(Message::Discard),
                    c,
                    cx,
                )),
        )
        .child(hline(c))
        .child(field(t!("compose.to"), to, c))
        .children(copies)
        .child(field(t!("compose.subject"), subject, c))
        .child(
            div()
                .id("compose-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&root.field("body").read(cx).scroll)
                .px(px(24.))
                .py(px(22.))
                .text_size(px(14.))
                .line_height(px(22.))
                .child(root.field("body")),
        )
        .children(quote)
        .when(!files.is_empty(), |pane| {
            pane.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .px(px(20.))
                    .pb(px(10.))
                    .children(files),
            )
        })
        .child(hline(c))
        .child(
            div()
                .h(px(64.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(20.))
                .child(send)
                .child(icon_button(
                    "attach",
                    icons::ATTACHMENT,
                    t!("compose.attach"),
                    editable.then_some(Message::Attach),
                    c,
                    cx,
                ))
                .child(div().flex_1())
                .child(icon_button(
                    "discard",
                    icons::TRASH,
                    t!("compose.discard"),
                    editable.then_some(Message::Discard),
                    c,
                    cx,
                )),
        )
}
