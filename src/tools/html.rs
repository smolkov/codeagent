//! HTML as Markdown-like text for `fetch_url` (see `spec/tools-web.md`,
//! "fetch_url"; RFC 0046).
//!
//! Built on html5ever's tokenizer only, without a document tree: each tag
//! and text run is handled once, so the time is linear in the page, and
//! the only stack is the list nesting, which stops growing at
//! [`MAX_LISTS`]. (A tree-based converter took minutes for a deeply nested
//! page of a few MiB; see `spec/security.md`, "Findings".)

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, Tag, TagToken, Token, TokenSink,
    TokenSinkResult, Tokenizer, TokenizerOpts,
};
use url::Url;

/// Nested lists followed; deeper ones are indented as the deepest.
const MAX_LISTS: usize = 32;
/// Characters of a link target kept; longer targets are left out.
const MAX_HREF: usize = 500;

/// The text of `html`; relative links are resolved against `base`.
pub fn to_text(html: &str, base: &Url) -> String {
    let sink = Sink {
        state: RefCell::new(State::new(base.clone())),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    // The sink never stops the tokenizer, so one call reads everything;
    // the loop only guards against a change of that.
    let mut rounds = 0;
    while !input.is_empty() && rounds < 4 {
        let _ = tokenizer.feed(&input);
        rounds += 1;
    }
    tokenizer.end();
    tokenizer
        .sink
        .state
        .try_borrow()
        .map(|s| s.finish())
        .unwrap_or_default()
}

struct Sink {
    state: RefCell<State>,
}

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return TokenSinkResult::Continue;
        };
        match token {
            TagToken(tag) => return state.tag(&tag),
            CharacterTokens(text) => state.text(&text),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

struct State {
    base: Url,
    out: String,
    /// Inside `script`, `style`, `head`, `svg`, …: text is dropped.
    skip: usize,
    /// Inside `pre`: whitespace is kept.
    pre: usize,
    /// Open lists: `None` for `ul`, the next number for `ol`.
    lists: Vec<Option<u32>>,
    /// Lists opened beyond [`MAX_LISTS`], to close them again.
    deeper: usize,
    /// An open link: where its text starts in `out`, and its target.
    link: Option<(usize, Option<String>)>,
    /// A cell was written in the current table row.
    cell: bool,
}

/// Elements whose content is not text for the reader.
fn skipped(name: &str) -> bool {
    matches!(
        name,
        "script"
            | "style"
            | "head"
            | "noscript"
            | "template"
            | "svg"
            | "math"
            | "iframe"
            | "object"
            | "select"
    )
}

/// Elements that start and end on their own line.
fn block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "main"
            | "aside"
            | "blockquote"
            | "form"
            | "table"
            | "tr"
            | "dl"
            | "dt"
            | "dd"
            | "figure"
            | "figcaption"
            | "details"
            | "summary"
            | "address"
            | "fieldset"
    )
}

impl State {
    fn new(base: Url) -> State {
        State {
            base,
            out: String::new(),
            skip: 0,
            pre: 0,
            lists: Vec::new(),
            deeper: 0,
            link: None,
            cell: false,
        }
    }

    /// Ends the current line, if anything is on it.
    fn line(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    /// One empty line before what follows.
    fn paragraph(&mut self) {
        self.line();
        if !self.out.is_empty() && !self.out.ends_with("\n\n") {
            self.out.push('\n');
        }
    }

    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        let start = tag.kind == StartTag;
        // The tokenizer must read these as raw text, or a `<` inside a
        // script would start a tag.
        let raw = match name {
            "script" => Some(RawKind::ScriptData),
            "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(RawKind::Rawtext),
            "textarea" | "title" => Some(RawKind::Rcdata),
            _ => None,
        };
        if skipped(name) || name == "title" {
            if start && !tag.self_closing {
                self.skip += 1;
            } else if tag.kind == EndTag {
                self.skip = self.skip.saturating_sub(1);
            }
            return match raw {
                Some(kind) if start && !tag.self_closing => TokenSinkResult::RawData(kind),
                _ => TokenSinkResult::Continue,
            };
        }
        if self.skip > 0 {
            return TokenSinkResult::Continue;
        }
        match (name, start) {
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => {
                self.paragraph();
                let level = name
                    .get(1..)
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                self.out.push_str(&"#".repeat(level));
                self.out.push(' ');
            }
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => self.paragraph(),
            ("br", _) => self.out.push('\n'),
            ("hr", _) => {
                self.paragraph();
                self.out.push_str("---\n\n");
            }
            ("pre", true) => {
                self.paragraph();
                self.out.push_str("```\n");
                self.pre += 1;
            }
            ("pre", false) => {
                if self.pre > 0 {
                    self.pre -= 1;
                    self.line();
                    self.out.push_str("```\n\n");
                }
            }
            ("code", _) if self.pre == 0 => self.out.push('`'),
            ("ul" | "ol", true) => {
                if self.lists.is_empty() {
                    self.paragraph();
                } else {
                    self.line();
                }
                if self.lists.len() < MAX_LISTS {
                    self.lists.push((name == "ol").then_some(1));
                } else {
                    self.deeper += 1;
                }
            }
            ("ul" | "ol", false) => {
                if self.deeper > 0 {
                    self.deeper -= 1;
                } else {
                    self.lists.pop();
                }
                if self.lists.is_empty() {
                    self.paragraph();
                }
            }
            ("li", true) => {
                self.line();
                let depth = self.lists.len().max(1);
                self.out.push_str(&"  ".repeat(depth - 1));
                match self.lists.last_mut() {
                    Some(Some(n)) => {
                        self.out.push_str(&format!("{n}. "));
                        *n = n.saturating_add(1);
                    }
                    _ => self.out.push_str("- "),
                }
            }
            ("li", false) => self.line(),
            ("tr", true) => {
                self.line();
                self.cell = false;
            }
            ("td" | "th", true) => {
                if self.cell {
                    self.out.push_str(" | ");
                }
                self.cell = true;
            }
            ("a", true) => {
                self.end_link();
                let href = tag
                    .attrs
                    .iter()
                    .find(|a| &*a.name.local == "href")
                    .and_then(|a| self.target(&a.value));
                self.link = Some((self.out.len(), href));
            }
            ("a", false) => self.end_link(),
            ("img", _) => {
                if let Some(alt) = tag.attrs.iter().find(|a| &*a.name.local == "alt") {
                    let alt = alt.value.trim();
                    if !alt.is_empty() {
                        self.out.push_str(&format!("[image: {alt}]"));
                    }
                }
            }
            (name, _) if block(name) => self.line(),
            _ => {}
        }
        TokenSinkResult::Continue
    }

    /// An absolute `http`/`https` target, or `None`.
    fn target(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') || href.len() > MAX_HREF {
            return None;
        }
        let url = self.base.join(href).ok()?;
        matches!(url.scheme(), "http" | "https").then(|| url.to_string())
    }

    /// `[text](target)` for the open link; a link without text or target
    /// stays plain text.
    fn end_link(&mut self) {
        let Some((at, href)) = self.link.take() else {
            return;
        };
        let Some(href) = href else { return };
        let text = self.out.get(at..).unwrap_or_default().trim();
        if text.is_empty() || text == href {
            return;
        }
        if self.out.is_char_boundary(at) {
            self.out.insert(at, '[');
            self.out.push_str(&format!("]({href})"));
        }
    }

    fn text(&mut self, text: &str) {
        if self.skip > 0 {
            return;
        }
        if self.pre > 0 {
            self.out.push_str(text);
            return;
        }
        for c in text.chars() {
            if c.is_whitespace() {
                if !self.out.is_empty() && !self.out.ends_with([' ', '\n']) {
                    self.out.push(' ');
                }
            } else {
                self.out.push(c);
            }
        }
    }

    /// The text without trailing spaces on its lines and without runs of
    /// empty lines.
    fn finish(&self) -> String {
        let mut out = String::with_capacity(self.out.len());
        let mut empty = 0;
        for line in self.out.lines() {
            let line = line.trim_end();
            if line.is_empty() {
                empty += 1;
                if empty > 1 {
                    continue;
                }
            } else {
                empty = 0;
            }
            out.push_str(line);
            out.push('\n');
        }
        out.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn text(html: &str) -> String {
        to_text(
            html,
            &Url::parse("https://example.com/docs/page.html").unwrap(),
        )
    }

    #[test]
    fn markdown_like() {
        let html = r#"<html><head><title>T</title><style>p{color:red}</style>
            <script>if (a < b) { document.write("<p>no</p>") }</script></head>
            <body><h1>Parse</h1><p>The   <b>parser</b>
            reads <a href="lines.html">lines</a> and <a href="https://x.org/">x.org</a>.</p>
            <ul><li>one</li><li>two<ol><li>a</li><li>b</li></ol></li></ul>
            <pre>fn main() {
    run();
}</pre><p>See &lt;code&gt; &amp; <code>Vec</code>.</p>
            <table><tr><th>k</th><th>v</th></tr><tr><td>a</td><td>1</td></tr></table>
            <a href="javascript:alert(1)">js</a> <img alt="logo"></body></html>"#;
        assert_eq!(
            text(html),
            "# Parse\n\n\
             The parser reads [lines](https://example.com/docs/lines.html) and [x.org](https://x.org/).\n\n\
             - one\n\
             - two\n  \
             1. a\n  \
             2. b\n\n\
             ```\nfn main() {\n    run();\n}\n```\n\n\
             See <code> & `Vec`.\n\
             k | v\n\
             a | 1\n\
             js [image: logo]"
        );
    }

    #[test]
    fn deep_nesting_is_linear() {
        // A tree-based converter took 12 s for this page (550 KB).
        for open in ["<div>", "<ul><li>", "<table><tr><td>", "<b>", "<a href=x>"] {
            let html = format!("{}x", open.repeat(50_000));
            let started = Instant::now();
            let out = text(&html);
            assert!(out.contains('x'), "{open}");
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "{open}: {:?}",
                started.elapsed()
            );
        }
    }

    #[test]
    fn unclosed_raw_text_is_dropped() {
        assert_eq!(text("<p>a</p><script>never closed <p>b</p>"), "a");
        assert_eq!(text("<p>a</p><svg><text>b</text></svg><p>c</p>"), "a\nc");
    }
}
