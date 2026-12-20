//! Turns a mail's HTML into styled text runs: bold, italic, headings, lists and links.
//! Layout, colors, tables and images are dropped on purpose; "Openen in browser" shows those.

use ego_tree::iter::Edge;
use scraper::{Html, Node};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub heading: bool,
    /// Only http(s) and mailto links; anything else stays plain text.
    pub link: Option<String>,
}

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
                    out.open(name, element.attr("href"), element.attr("alt"));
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
    pre: bool,
    link: Option<String>,
}

#[derive(Default)]
struct Renderer {
    spans: Vec<Span>,
    style: Style,
    /// Newlines at the end of the output so far, to avoid piling up blank lines.
    trailing_newlines: usize,
    pending_space: bool,
}

impl Renderer {
    fn open(&mut self, name: &str, href: Option<&str>, alt: Option<&str>) {
        match name {
            "b" | "strong" => self.style.bold = true,
            "i" | "em" | "cite" => self.style.italic = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.style.heading = true;
                self.style.bold = true;
            }
            "pre" => self.style.pre = true,
            "a" => self.style.link = href.filter(|href| is_safe_link(href)).map(str::to_owned),
            "br" => self.newlines(1),
            "td" | "th" => self.pending_space = true,
            "img" => {
                if let Some(alt) = alt.map(str::trim).filter(|alt| !alt.is_empty()) {
                    self.text(&format!("[{alt}]"));
                }
            }
            _ => {}
        }
        self.block_edge(name);
        if name == "li" {
            self.push("• ");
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
                if (last.bold, last.italic, last.heading, &last.link)
                    == (style.bold, style.italic, style.heading, &style.link) =>
            {
                last.text.push_str(text);
            }
            _ => self.spans.push(Span {
                text: text.to_owned(),
                bold: style.bold,
                italic: style.italic,
                heading: style.heading,
                link: style.link.clone(),
            }),
        }
    }

    fn finish(mut self) -> Vec<Span> {
        while let Some(last) = self.spans.last_mut() {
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
    fn drops_unsafe_links_and_piles_of_breaks() {
        let spans = render("<a href=\"javascript:alert(1)\">x</a><br><br><br><br>y");
        assert!(spans.iter().all(|span| span.link.is_none()));
        assert_eq!(plain(&spans), "x\ny");
    }
}
