//! The session row of the footer: session, workspace, agent, model, position
//! among the sessions, others waiting, context usage, tokens used. On a
//! narrow terminal the tokens go first, then the workspace, then the agent;
//! what is still too long is cut at the end.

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
    Agent,
    Other,
    Tokens,
}

/// The parts of `project · ~/ws/project · build · anthropic/sonnet · 1/3 ●1 ·
/// 12.3k/200k · in 45.1k out 3.2k`.
fn parts(app: &App) -> Vec<(Part, String)> {
    let symbols = &app.settings.look.symbols;
    let session = &app.session;
    let mut parts = vec![
        (Part::Name, session.name.clone()),
        (Part::Workspace, session.workspace.clone()),
        (
            Part::Agent,
            crate::text::safe::terminal(&session.agent).into_owned(),
        ),
        (Part::Other, session.model.clone()),
    ];
    if let Some(place) = app.place {
        let mut part = format!("{}/{}", place.position, place.total);
        if place.waiting > 0 {
            part.push_str(&format!(" {}{}", symbols.dot, place.waiting));
        }
        parts.push((Part::Other, part));
    }
    match app.context_window() {
        Some(window) => parts.push((
            Part::Other,
            format!("{}/{}", tokens(app.context_tokens), tokens(window)),
        )),
        // A model the server does not list: the size without a limit.
        None if app.context_tokens > 0 => parts.push((Part::Other, tokens(app.context_tokens))),
        None => {}
    }
    if let Some(usage) = app.usage {
        parts.push((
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

/// The row at `width` cells: the agent in its colour, the rest dim.
pub fn line(app: &App, width: usize) -> Line<'static> {
    let look = &app.settings.look;
    let dim = look.styles.dim;
    let separator = format!(" {} ", look.symbols.separator);
    let mut parts = parts(app);
    let long = |parts: &[(Part, String)]| {
        let texts: Vec<&str> = parts.iter().map(|(_, t)| t.as_str()).collect();
        texts.join(&separator).width() > width
    };
    for drop in [Part::Tokens, Part::Workspace, Part::Agent] {
        if !long(&parts) {
            break;
        }
        parts.retain(|(part, _)| *part != drop);
    }
    if long(&parts) {
        let texts: Vec<&str> = parts.iter().map(|(_, t)| t.as_str()).collect();
        return Line::styled(fit(&texts.join(&separator), width, look.symbols.more), dim);
    }
    let mut spans = Vec::new();
    for (i, (part, text)) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(separator.clone(), dim));
        }
        let style = if part == Part::Agent {
            agent_style(app, dim)
        } else {
            dim
        };
        spans.push(Span::styled(text, style));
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
