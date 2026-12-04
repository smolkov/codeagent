//! The session row of the footer: session, workspace, git state (RFC 0050),
//! agent, model, position among the sessions, others waiting, context usage,
//! tokens used. On a narrow terminal the tokens go first, then the
//! workspace, then ahead and behind, then the agent, then the branch; what
//! is still too long is cut at the end.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::config::Colour;
use crate::text::tokens;
use crate::tui::app::App;
use crate::tui::style::{Colouring, colour_of};
use crate::tui::wrap::fit;

/// A part of the row, and whether it is left out on a narrow terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Name,
    Workspace,
    /// The branch, with ahead and behind and an operation in progress.
    Git,
    Agent,
    Other,
    Tokens,
}

/// How a piece of the row is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Dim,
    Agent,
    /// The branch.
    Accent,
    /// An operation in progress.
    Warning,
}

/// A part of the row: pieces with their tones, joined with spaces.
#[derive(Debug, Clone)]
struct Item {
    part: Part,
    pieces: Vec<(String, Tone)>,
}

impl Item {
    fn new(part: Part, text: String) -> Item {
        let tone = if part == Part::Agent {
            Tone::Agent
        } else {
            Tone::Dim
        };
        Item {
            part,
            pieces: vec![(text, tone)],
        }
    }

    fn text(&self) -> String {
        let texts: Vec<&str> = self.pieces.iter().map(|(t, _)| t.as_str()).collect();
        texts.join(" ")
    }
}

/// What is left out on a narrow terminal, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drop {
    Part(Part),
    /// Ahead and behind; the branch stays.
    Counts,
}

const DROPS: [Drop; 5] = [
    Drop::Part(Part::Tokens),
    Drop::Part(Part::Workspace),
    Drop::Counts,
    Drop::Part(Part::Agent),
    Drop::Part(Part::Git),
];

/// The git part: the branch in `accent`, ahead and behind dim, an operation
/// in progress in `warning`.
fn git_item(app: &App) -> Option<Item> {
    let info = app.git()?;
    let text = crate::text::git::GitText::new(info, app.settings.look.symbols.unicode);
    let mut pieces = vec![(text.branch, Tone::Accent)];
    if let Some(counts) = text.counts {
        pieces.push((counts, Tone::Dim));
    }
    if let Some(operation) = text.operation {
        pieces.push((operation, Tone::Warning));
    }
    Some(Item {
        part: Part::Git,
        pieces,
    })
}

/// The parts of `project · ~/ws/project · main ↑2 ↓1 · build ·
/// anthropic/sonnet · 1/3 ●1 · 12.3k/200k · in 45.1k out 3.2k`.
fn parts(app: &App) -> Vec<Item> {
    let symbols = &app.settings.look.symbols;
    let session = &app.session;
    let mut parts = vec![
        Item::new(Part::Name, session.name.clone()),
        Item::new(Part::Workspace, session.workspace.clone()),
    ];
    parts.extend(git_item(app));
    parts.extend([
        Item::new(
            Part::Agent,
            crate::text::safe::terminal(&session.agent).into_owned(),
        ),
        Item::new(Part::Other, session.model.clone()),
    ]);
    if let Some(place) = app.place {
        let mut part = format!("{}/{}", place.position, place.total);
        if place.waiting > 0 {
            part.push_str(&format!(" {}{}", symbols.dot, place.waiting));
        }
        parts.push(Item::new(Part::Other, part));
    }
    match app.context_window() {
        Some(window) => parts.push(Item::new(
            Part::Other,
            format!("{}/{}", tokens(app.context_tokens), tokens(window)),
        )),
        // A model the server does not list: the size without a limit.
        None if app.context_tokens > 0 => {
            parts.push(Item::new(Part::Other, tokens(app.context_tokens)));
        }
        None => {}
    }
    if let Some(usage) = app.usage {
        parts.push(Item::new(
            Part::Tokens,
            format!(
                "in {} out {}",
                tokens(usage.input_tokens),
                tokens(usage.output_tokens)
            ),
        ));
    }
    parts
}

/// The style of the agent's name: its colour, when it has one and the
/// terminal shows colours.
fn agent_style(app: &App, dim: Style) -> Style {
    let colouring = app.settings.theming.colouring;
    match app.agent_color.as_deref().and_then(rgb) {
        Some((r, g, b)) if colouring != Colouring::None => {
            dim.fg(colour_of(Colour::Rgb(r, g, b), colouring))
        }
        _ => dim,
    }
}

/// `#rrggbb` as its parts.
fn rgb(text: &str) -> Option<(u8, u8, u8)> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    Some((part(0)?, part(2)?, part(4)?))
}

/// The row at `width` cells: the agent in its colour, the branch in
/// `accent`, an operation in progress in `warning`, the rest dim.
pub fn line(app: &App, width: usize) -> Line<'static> {
    let look = &app.settings.look;
    let dim = look.styles.dim;
    let separator = format!(" {} ", look.symbols.separator);
    let mut parts = parts(app);
    let joined = |parts: &[Item]| {
        let texts: Vec<String> = parts.iter().map(Item::text).collect();
        texts.join(&separator)
    };
    for drop in DROPS {
        if joined(&parts).width() <= width {
            break;
        }
        match drop {
            Drop::Part(gone) => parts.retain(|item| item.part != gone),
            Drop::Counts => {
                for item in parts.iter_mut().filter(|i| i.part == Part::Git) {
                    item.pieces.retain(|(_, tone)| *tone != Tone::Dim);
                }
            }
        }
    }
    if joined(&parts).width() > width {
        return Line::styled(fit(&joined(&parts), width, look.symbols.more), dim);
    }
    let style = |tone: Tone| match tone {
        Tone::Dim => dim,
        Tone::Agent => agent_style(app, dim),
        Tone::Accent => look.styles.accent,
        Tone::Warning => look.styles.warning,
    };
    let mut spans = Vec::new();
    for (i, item) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(separator.clone(), dim));
        }
        for (j, (text, tone)) in item.pieces.into_iter().enumerate() {
            if j > 0 {
                spans.push(Span::styled(" ", dim));
            }
            spans.push(Span::styled(text, style(tone)));
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(rgb("#7aa2f7"), Some((0x7a, 0xa2, 0xf7)));
        assert_eq!(rgb("7aa2f7"), None);
        assert_eq!(rgb("#7aa2f"), None);
        assert_eq!(rgb("#ééé"), None);
    }
}
