//! Turns a mail's HTML into styled text runs (bold, italic, underline, colors, headings, lists,
//! links, font sizes), images, and the colored or bordered blocks around them. Cells side by side
//! end up below each other: "Openen in browser" shows the real layout.

use ego_tree::iter::Edge;
use scraper::{Html, Node};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub heading: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<[u8; 3]>,
    /// Pixels; `None` is the reading pane's size.
    pub size: Option<f32>,
    /// Only http(s) and mailto links; anything else stays plain text.
    pub link: Option<String>,
    /// The colored or bordered blocks the span sits in, outermost first.
    pub frames: Vec<Frame>,
    /// An image of its own, `data:` or http(s); `text` holds its alt text for quoting.
    pub image: Option<String>,
}

impl Span {
    /// Pixels the reading pane draws it at.
    pub fn shown_size(&self) -> f32 {
        self.size.unwrap_or(if self.heading { 20.0 } else { 14.0 })
    }

    pub fn remote_image(&self) -> Option<&str> {
        self.image
            .as_deref()
            .filter(|src| !src.starts_with("data:"))
    }
}

/// A block with a background or border, such as a table cell with `bgcolor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Tells apart two neighboring blocks that look the same.
    pub id: usize,
    pub background: Option<[u8; 3]>,
    pub border: Option<[u8; 3]>,
}

/// Elements that can carry a frame.
const BLOCKS: [&str; 12] = [
    "table",
    "tbody",
    "tr",
    "td",
    "th",
    "div",
    "p",
    "center",
    "blockquote",
    "section",
    "article",
    "body",
];

/// Elements whose content is never shown.
const HIDDEN: [&str; 6] = ["head", "script", "style", "title", "template", "noscript"];
/// Elements that start on a new line; paragraphs and headings also leave a blank line.
const LINES: [&str; 12] = [
    "div", "li", "tr", "table", "ul", "ol", "dl", "dt", "dd", "section", "article", "hr",
];
const PARAGRAPHS: [&str; 9] = ["p", "blockquote", "pre", "h1", "h2", "h3", "h4", "h5", "h6"];

pub fn render(html: &str) -> Vec<Span> {
    let document = Html::parse_document(html);
    let mut out = Renderer::default();
    let mut styles: Vec<Style> = Vec::new();
    let mut hidden = 0;
    for edge in document.tree.root().traverse() {
        match edge {
            Edge::Open(node) => match node.value() {
                Node::Element(element) => {
                    let name = element.name();
                    styles.push(out.style.clone());
                    if HIDDEN.contains(&name) {
                        hidden += 1;
                    }
                    if hidden > 0 {
                        continue;
                    }
                    out.open(element);
                }
                Node::Text(text) if hidden == 0 => out.text(text),
                _ => {}
            },
            Edge::Close(node) => {
                if let Node::Element(element) = node.value() {
                    let name = element.name();
                    if hidden == 0 {
                        out.close(name);
                    }
                    if HIDDEN.contains(&name) {
                        hidden -= 1;
                    }
                    out.style = styles.pop().unwrap_or_default();
                }
            }
        }
    }
    out.finish()
}

/// The text of the spans, e.g. to quote it in a reply.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    heading: bool,
    underline: bool,
    strike: bool,
    color: Option<[u8; 3]>,
    size: Option<f32>,
    pre: bool,
    link: Option<String>,
    frames: Vec<Frame>,
}

#[derive(Default)]
struct Renderer {
    spans: Vec<Span>,
    style: Style,
    /// Newlines at the end of the output so far, to avoid piling up blank lines.
    trailing_newlines: usize,
    pending_space: bool,
    frames: usize,
}

impl Renderer {
    fn open(&mut self, element: &scraper::node::Element) {
        let name = element.name();
        // The line break before a block belongs outside its frame.
        self.block_edge(name);
        if let Some(color) = element.attr("color").and_then(parse_color) {
            self.style.color = Some(color);
        }
        if name == "font"
            && let Some(size) = element
                .attr("size")
                .and_then(|size| size.trim().parse::<usize>().ok())
        {
            self.style.size = [10.0, 13.0, 14.0, 18.0, 24.0, 32.0, 48.0]
                .get(size.clamp(1, 7) - 1)
                .copied();
        }
        let mut background = element.attr("bgcolor").and_then(parse_color);
        let mut border = None;
        for (property, value) in element
            .attr("style")
            .into_iter()
            .flat_map(|style| style.split(';'))
            .filter_map(|rule| rule.split_once(':'))
        {
            let value = value.trim().to_ascii_lowercase();
            match property.trim().to_ascii_lowercase().as_str() {
                "color" => self.style.color = parse_color(&value).or(self.style.color),
                "background" | "background-color" => {
                    background = value
                        .split_whitespace()
                        .find_map(parse_color)
                        .or(background)
                }
                "border" | "border-color" | "border-left" | "border-right" | "border-top"
                | "border-bottom" => {
                    // "0 solid red" or "none" draws nothing.
                    let drawn = !value.split_whitespace().any(|part| {
                        matches!(part, "none" | "hidden")
                            || parse_size(part) == Some(0.0)
                            || part == "0"
                    });
                    border = value
                        .split_whitespace()
                        .find_map(parse_color)
                        .filter(|_| drawn)
                        .or(border)
                }
                // A zero-height first line makes cosmic-text loop forever, freezing the app.
                "font-size" => {
                    self.style.size = parse_size(&value)
                        .filter(|size| size.is_finite() && *size > 0.0)
                        .or(self.style.size)
                }
                "font-weight" => {
                    self.style.bold = value == "bold" || value.parse().is_ok_and(|w: u16| w >= 600)
                }
                "font-style" => self.style.italic = value == "italic",
                "text-decoration" | "text-decoration-line" => {
                    self.style.underline = value.contains("underline");
                    self.style.strike = value.contains("line-through");
                }
                _ => {}
            }
        }
        if (background.is_some() || border.is_some()) && BLOCKS.contains(&name) {
            self.frames += 1;
            self.style.frames.push(Frame {
                id: self.frames,
                background,
                border,
            });
        }
        match name {
            "b" | "strong" => self.style.bold = true,
            "i" | "em" | "cite" => self.style.italic = true,
            "u" | "ins" => self.style.underline = true,
            "s" | "strike" | "del" => self.style.strike = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.style.heading = true;
                self.style.bold = true;
            }
            "pre" => self.style.pre = true,
            "a" => {
                self.style.link = element
                    .attr("href")
                    .filter(|href| is_safe_link(href))
                    .map(str::to_owned)
            }
            "br" => self.newlines(1),
            "td" | "th" => self.pending_space = true,
            "img" => self.image(element),
            _ => {}
        }
        if name == "li" {
            self.push("• ");
        }
    }

    fn image(&mut self, element: &scraper::node::Element) {
        let alt = element
            .attr("alt")
            .map(str::trim)
            .filter(|alt| !alt.is_empty())
            .map(|alt| format!("[{alt}]"))
            .unwrap_or_default();
        // A 1×1 or 2×2 image is a tracking pixel or spacer, never worth showing.
        let tiny = ["width", "height"].iter().any(|side| {
            element
                .attr(side)
                .and_then(|size| size.trim().trim_end_matches("px").parse::<u32>().ok())
                .is_some_and(|size| size <= 2)
        });
        let src = element.attr("src").map(str::trim).filter(|src| {
            let lower = src.to_ascii_lowercase();
            lower.starts_with("data:image/")
                || lower.starts_with("https://")
                || lower.starts_with("http://")
        });
        match src {
            Some(src) if !tiny => {
                self.pending_space = false;
                self.spans.push(Span {
                    text: alt,
                    image: Some(src.to_owned()),
                    frames: self.style.frames.clone(),
                    ..Span::default()
                });
                // Text after it starts a run of its own, not glued onto the alt text.
                self.trailing_newlines = 1;
            }
            _ if !alt.is_empty() && !tiny => self.text(&alt),
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        self.block_edge(name);
    }

    fn block_edge(&mut self, name: &str) {
        if PARAGRAPHS.contains(&name) {
            self.newlines(2);
        } else if LINES.contains(&name) {
            self.newlines(1);
        }
    }

    fn text(&mut self, raw: &str) {
        if self.style.pre {
            self.push(raw);
            return;
        }
        if raw.starts_with(char::is_whitespace) {
            self.pending_space = true;
        }
        let mut words = raw.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if self.pending_space && self.trailing_newlines == 0 {
                // The space between words belongs to the text before it, not to a bold or link that follows.
                if let Some(last) = self.spans.last_mut() {
                    last.text.push(' ');
                }
            }
            self.push(word);
            self.pending_space = words.peek().is_some();
        }
        if raw.ends_with(char::is_whitespace) && !raw.trim().is_empty() {
            self.pending_space = true;
        }
    }

    fn newlines(&mut self, wanted: usize) {
        self.pending_space = false;
        if self.spans.is_empty() {
            return;
        }
        while self.trailing_newlines < wanted {
            self.push("\n");
        }
    }

    fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let ends_in_newlines = text.len() - text.trim_end_matches('\n').len();
        self.trailing_newlines = if ends_in_newlines == text.len() {
            self.trailing_newlines + ends_in_newlines
        } else {
            ends_in_newlines
        };
        let style = &self.style;
        match self.spans.last_mut() {
            Some(last)
                if last.image.is_none()
                    && (
                        last.bold,
                        last.italic,
                        last.heading,
                        last.underline,
                        last.strike,
                    ) == (
                        style.bold,
                        style.italic,
                        style.heading,
                        style.underline,
                        style.strike,
                    )
                    && (last.color, last.size, &last.link)
                        == (style.color, style.size, &style.link)
                    && last.frames == style.frames =>
            {
                last.text.push_str(text);
            }
            _ => self.spans.push(Span {
                text: text.to_owned(),
                bold: style.bold,
                italic: style.italic,
                heading: style.heading,
                underline: style.underline,
                strike: style.strike,
                color: style.color,
                size: style.size,
                link: style.link.clone(),
                frames: style.frames.clone(),
                image: None,
            }),
        }
    }

    fn finish(mut self) -> Vec<Span> {
        while let Some(last) = self.spans.last_mut().filter(|last| last.image.is_none()) {
            let trimmed = last.text.trim_end().len();
            last.text.truncate(trimmed);
            if !last.text.is_empty() {
                break;
            }
            self.spans.pop();
        }
        self.spans
    }
}

/// "13px" or "10pt" in pixels; relative sizes keep the size around them.
fn parse_size(value: &str) -> Option<f32> {
    let value = value.trim().trim_end_matches("!important").trim();
    if let Some(px) = value.strip_suffix("px") {
        return px.trim().parse().ok();
    }
    Some(value.strip_suffix("pt")?.trim().parse::<f32>().ok()? * 4.0 / 3.0)
}

/// `#rgb`, `#rrggbb` and `rgb(r, g, b)`; names and other forms keep the default color.
fn parse_color(value: &str) -> Option<[u8; 3]> {
    let value = value.trim().trim_end_matches("!important").trim();
    if let Some(hex) = value.strip_prefix('#') {
        let digit = |at: usize, len: usize| u8::from_str_radix(hex.get(at..at + len)?, 16).ok();
        return match hex.len() {
            3 => Some([digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17]),
            6 => Some([digit(0, 2)?, digit(2, 2)?, digit(4, 2)?]),
            _ => None,
        };
    }
    let inner = value.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = inner.split(',').map(|part| part.trim().parse::<u8>().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

pub fn is_safe_link(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_styles_and_structure() {
        let spans = render(
            "<html><head><style>p{}</style></head><body>\
             <h1>Hi</h1><p>Hello <b>bold</b>   and\n <a href=\"https://x.nl\">link</a>.</p>\
             <ul><li>one</li><li>two</li></ul><script>alert(1)</script></body></html>",
        );
        assert_eq!(plain(&spans), "Hi\n\nHello bold and link.\n\n• one\n• two");
        assert!(
            spans
                .iter()
                .any(|span| span.heading && span.text.starts_with("Hi"))
        );
        assert!(
            spans
                .iter()
                .any(|span| span.bold && span.text.trim() == "bold")
        );
        let link = spans
            .iter()
            .find(|span| span.text.trim() == "link")
            .unwrap();
        assert_eq!(link.link.as_deref(), Some("https://x.nl"));
    }

    #[test]
    fn keeps_colors_decoration_and_images() {
        let spans = render(
            "<p><font color=\"#f00\">red</font> <span style=\"background-color:#fff; color: rgb(0, 128, 0)\">green</span> \
             <u>under</u></p><img src=\"https://x.nl/a.png\" alt=\"logo\"><img src=\"https://x.nl/t.gif\" width=\"1\">\
             <img src=\"cid:abc\">after",
        );
        let find = |text: &str| spans.iter().find(|span| span.text.trim() == text).unwrap();
        assert_eq!(find("red").color, Some([255, 0, 0]));
        assert_eq!(find("green").color, Some([0, 128, 0]));
        assert!(find("under").underline);
        let images: Vec<_> = spans
            .iter()
            .filter_map(|span| span.image.as_deref())
            .collect();
        assert_eq!(images, ["https://x.nl/a.png"]);
        assert_eq!(find("[logo]").remote_image(), Some("https://x.nl/a.png"));
        assert!(plain(&spans).ends_with("[logo]after"));
    }

    #[test]
    fn frames_colored_blocks() {
        let spans = render(
            "<table style=\"border:1px solid #ccc\"><tr><td bgcolor=\"#286e75\"><span style=\"font-size:12pt\">Head</span></td></tr>\
             <tr><td style=\"background-color: #6b5a1e\">Bar</td></tr><tr><td>Plain</td></tr></table>",
        );
        let find = |text: &str| spans.iter().find(|span| span.text.trim() == text).unwrap();
        let (head, bar, plain) = (find("Head"), find("Bar"), find("Plain"));
        assert_eq!(head.size, Some(16.0));
        assert_eq!(head.frames.len(), 2);
        assert_eq!(head.frames[0].border, Some([204, 204, 204]));
        assert_eq!(head.frames[1].background, Some([0x28, 0x6e, 0x75]));
        assert_eq!(bar.frames[1].background, Some([0x6b, 0x5a, 0x1e]));
        assert_ne!(head.frames[1].id, bar.frames[1].id);
        assert_eq!(plain.frames.len(), 1);
        let none = render("<table><tr><td style=\"border:0 solid #ed3135\">x</td></tr></table>");
        assert!(none[0].frames.is_empty());
    }

    #[test]
    fn ignores_font_sizes_that_freeze_the_layout() {
        for size in ["0px", "0pt", "-1px", "NaNpx", "infpx"] {
            let spans = render(&format!("<div style=\"font-size:{size}\">a</div><p>b</p>"));
            assert_eq!(plain(&spans), "a\n\nb");
            assert!(spans.iter().all(|span| span.size.is_none()), "{size}");
        }
    }

    #[test]
    fn drops_unsafe_links_and_piles_of_breaks() {
        let spans = render("<a href=\"javascript:alert(1)\">x</a><br><br><br><br>y");
        assert!(spans.iter().all(|span| span.link.is_none()));
        assert_eq!(plain(&spans), "x\ny");
    }
}
