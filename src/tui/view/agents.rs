//! The agent box (see `spec/tui-boxes.md`, "Agents").

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::agents::Mode;
use crate::events::State;
use crate::protocol::AgentInfo;
use crate::protocol::SessionInfo;
use crate::text::safe::terminal;
use crate::tui::agents::{AgentsBox, Row, Tab, running};
use crate::tui::app::App;
use crate::tui::style::Look;
use crate::tui::wrap::fit;

/// The rows that are not agents: filter and a blank line; the selected
/// agent, the warnings and the keys.
const CHROME: usize = 5;
const FILTER: &str = "Filter: ";

/// A path as the box shows it: relative to the workspace, `~/…`, or as it
/// is.
fn shown(app: &App, agents: &AgentsBox, path: &Path) -> String {
    crate::skills::display(path, &app.session.path, agents.info.home.as_deref())
}

/// Text from an agent file, safe for the screen: no control characters.
fn clean(text: &str) -> String {
    terminal(text).replace(char::is_control, " ")
}

/// The rows, and which line holds the selected one.
fn list(app: &App, agents: &AgentsBox, width: usize) -> (Vec<Line<'static>>, usize) {
    let look = &app.settings.look;
    let symbols = &look.symbols;
    let rows = agents.rows();
    let selected = agents.selected_row();
    let name_width = rows
        .iter()
        .filter_map(|r| match r {
            Row::Missing(c) => Some(clean(&c.name).width()),
            Row::Agent(a) => Some(clean(&a.name).width()),
            Row::Heading(..) => None,
        })
        .max()
        .unwrap_or(0);
    let mut lines = Vec::new();
    let mut at = 0;
    for (i, row) in rows.iter().enumerate() {
        let is_selected = selected == Some(i);
        let pointer = if is_selected { symbols.pointer } else { " " };
        let (text, style) = match row {
            Row::Heading(dir, source) => {
                let heading = match dir {
                    Some(dir) => format!("{} ({})", shown(app, agents, dir), source.name()),
                    None => source.name().to_owned(),
                };
                lines.push(Line::styled(
                    fit(&clean(&heading), width, symbols.more),
                    look.styles.heading,
                ));
                continue;
            }
            Row::Missing(current) => (
                format!(
                    "  {:<name_width$}   not found any more {} {} current",
                    clean(&current.name),
                    symbols.separator,
                    symbols.done
                ),
                look.styles.warning,
            ),
            Row::Agent(agent) => {
                let name = clean(&agent.name);
                match (&agent.shadowed_by, agent.mode) {
                    (Some(by), _) => (
                        format!("  {name:<name_width$}   shadowed by {}", clean(by)),
                        look.styles.dim,
                    ),
                    (None, Mode::Subagent) => (
                        format!("  {name:<name_width$}   subagent: not supported yet"),
                        look.styles.dim,
                    ),
                    (None, _) => {
                        let mut about = clean(&agent.description);
                        let current = agents.is_current(agent);
                        if current {
                            let changed = agents
                                .info
                                .current
                                .as_ref()
                                .is_some_and(|c| c.changed_on_disk);
                            let mark = if changed {
                                format!("{} current, changed on disk", symbols.done)
                            } else {
                                format!("{} current", symbols.done)
                            };
                            about = format!("{mark} {} {about}", symbols.separator);
                        }
                        let style = if current {
                            look.styles.accent
                        } else {
                            look.styles.text
                        };
                        (format!("{pointer} {name:<name_width$}   {about}"), style)
                    }
                }
            }
        };
        let style = if is_selected {
            at = lines.len();
            look.styles.selection
        } else {
            style
        };
        lines.push(Line::styled(
            fit(text.trim_end(), width, symbols.more),
            style,
        ));
    }
    (lines, at)
}

/// The line under the list: what the selected agent does.
pub fn summary(agent: &AgentInfo, session_model: &str, separator: &str) -> String {
    let model = match &agent.model {
        Some(model) => model.clone(),
        None => format!("session's ({session_model})"),
    };
    let tools = if agent.tools.is_empty() {
        "all".to_owned()
    } else {
        format!("without {}", agent.tools.join(", "))
    };
    let rules = if agent.rules.is_empty() {
        "none".to_owned()
    } else {
        agent.rules.join(", ")
    };
    let mut parts = vec![
        agent.name.clone(),
        agent.source.name().to_owned(),
        format!("model: {model}"),
        format!("tools: {tools}"),
        format!("rules: {rules}"),
    ];
    if agent.widens {
        parts.push("widens permissions".to_owned());
    }
    if agent.hidden {
        parts.push("hidden".to_owned());
    }
    parts.join(&format!(" {separator} "))
}

/// The warnings: their count, the first one in full.
fn warnings(agents: &AgentsBox, width: usize, look: &Look) -> Line<'static> {
    let list = &agents.info.warnings;
    let Some(first) = list.first() else {
        return Line::raw("");
    };
    let count = list.len();
    let noun = if count == 1 { "warning" } else { "warnings" };
    let text = format!("{} {count} {noun}: {}", look.symbols.warning, clean(first));
    Line::styled(fit(&text, width, look.symbols.more), look.styles.warning)
}

fn keys(look: &Look) -> Line<'static> {
    let rule = look.symbols.rule;
    Line::styled(
        format!("Enter select {rule} Tab running {rule} Esc cancel"),
        look.styles.dim,
    )
}

/// The rows the box wants at `width` cells (RFC 0024).
pub fn wanted(app: &App, width: usize) -> usize {
    let Some(agents) = &app.agents_box else {
        return 0;
    };
    match agents.tab {
        Tab::Agents => list(app, agents, width).0.len().max(1) + CHROME,
        // The heading, the sessions, a blank line, the selected one, the
        // keys.
        Tab::Running => running(&app.sessions).len().max(1) + 4,
    }
}

/// The title: the tabs, the one shown bright; on the Running tab, how
/// many run, at the right.
fn title(app: &App, agents: &AgentsBox) -> (Line<'static>, Option<Line<'static>>) {
    let look = &app.settings.look;
    let bar = if look.symbols.unicode { "│" } else { "|" };
    let tab = |text: String, on: bool| {
        Span::styled(
            text,
            if on {
                look.styles.heading
            } else {
                look.styles.dim
            },
        )
    };
    let on_running = agents.tab == Tab::Running;
    let left = Line::from(vec![
        Span::raw(" "),
        tab(
            format!("Agent for \"{}\"", clean(&agents.session)),
            !on_running,
        ),
        Span::raw(format!(" {bar} ")),
        tab("Running".to_owned(), on_running),
        Span::raw(" "),
    ]);
    let right =
        on_running.then(|| Line::raw(format!(" {} running ", running(&app.sessions).len())));
    (left, right)
}

/// `—` where a value is not known.
fn none(app: &App) -> &'static str {
    if app.settings.look.symbols.unicode {
        "—"
    } else {
        "-"
    }
}

/// What a session does now: its question, its activity, or nothing.
fn now(app: &App, session: &SessionInfo) -> String {
    if let Some(question) = &session.question {
        return format!("asks: {}", question.summary);
    }
    session
        .running
        .as_ref()
        .map_or_else(|| none(app).to_owned(), |r| r.activity.clone())
}

/// How long the session's turn has run.
fn turn(app: &App, session: &SessionInfo, now_ms: u64) -> String {
    session
        .running
        .as_ref()
        .and_then(|r| r.turn_started)
        .map_or_else(
            || none(app).to_owned(),
            |started| crate::text::status::duration(now_ms.saturating_sub(started)),
        )
}

/// The Running tab: a heading and a row per running session, the selected
/// one under the list, the keys.
fn running_lines(app: &App, agents: &AgentsBox, width: usize, height: usize) -> Vec<Line<'static>> {
    let look = &app.settings.look;
    let symbols = &look.symbols;
    let sessions = running(&app.sessions);
    let chosen = agents.running_chosen(&app.sessions, app.session.id);
    let head = ["NAME", "AGENT", "MODEL", "STATE", "NOW", "TURN", "TOKENS"];
    let mut rows: Vec<Vec<String>> = vec![head.iter().map(|h| (*h).to_owned()).collect()];
    for s in &sessions {
        let state = match s.state {
            State::Waiting => format!("{} waiting", symbols.dot),
            other => crate::text::sessions::state_name(other).to_owned(),
        };
        let tokens = s.usage.input_tokens.saturating_add(s.usage.output_tokens);
        rows.push(vec![
            clean(&s.name),
            clean(&s.agent),
            clean(&s.model),
            state,
            clean(&now(app, s)),
            turn(app, s, agents.now_ms),
            crate::text::tokens(tokens),
        ]);
    }
    // On a narrow box TOKENS goes first, then TURN; NOW is cut.
    let mut keep = head.len();
    let fits = |keep: usize| {
        let cut: Vec<Vec<String>> = rows
            .iter()
            .map(|r| r.iter().take(keep).cloned().collect())
            .collect();
        crate::output::columns(&cut, &[crate::output::Align::Left; 7])
            .iter()
            .all(|l| l.width() + 2 <= width)
    };
    while keep > 5 && !fits(keep) {
        keep -= 1;
    }
    let cut: Vec<Vec<String>> = rows
        .iter()
        .map(|r| r.iter().take(keep).cloned().collect())
        .collect();
    let texts = crate::output::columns(&cut, &[crate::output::Align::Left; 7]);
    let mut lines = Vec::new();
    let mut texts = texts.into_iter();
    if let Some(heading) = texts.next() {
        lines.push(Line::styled(
            fit(&format!("  {heading}"), width, symbols.more),
            look.styles.dim,
        ));
    }
    if sessions.is_empty() {
        lines.push(Line::styled("  no running session", look.styles.dim));
    }
    for (text, s) in texts.zip(&sessions) {
        let selected = chosen.is_some_and(|c| c.id == s.id);
        let attached = s.id == app.session.id;
        let mark = if selected {
            symbols.pointer
        } else if attached {
            symbols.done
        } else {
            " "
        };
        let style = if selected {
            look.styles.selection
        } else if attached {
            look.styles.accent
        } else if s.state == State::Waiting {
            look.styles.warning
        } else {
            look.styles.text
        };
        lines.push(Line::styled(
            fit(&format!("{mark} {text}"), width, symbols.more),
            style,
        ));
    }
    lines.resize(height.saturating_sub(2), Line::raw(""));
    lines.push(match chosen {
        Some(s) => Line::styled(
            fit(
                &clean(&about_session(s, agents.now_ms / 1000, symbols.separator)),
                width,
                symbols.more,
            ),
            look.styles.dim,
        ),
        None => Line::raw(""),
    });
    let rule = symbols.rule;
    lines.push(Line::styled(
        format!("Enter attach {rule} a agent… {rule} Tab agents {rule} Esc close"),
        look.styles.dim,
    ));
    lines
}

/// The line under the Running list: `api-work · ~/ws/api · 14 turns · 2
/// queued · question open for 2m 10s`.
pub fn about_session(s: &SessionInfo, now_secs: u64, separator: &str) -> String {
    let count = crate::text::status::count;
    let mut parts = vec![
        s.name.clone(),
        s.workspace.clone(),
        count(s.turns, "turn", "turns"),
    ];
    if s.queued > 0 {
        parts.push(format!("{} queued", s.queued));
    }
    if let Some(q) = &s.question {
        let open = now_secs.saturating_sub(q.opened).saturating_mul(1000);
        parts.push(format!(
            "question open for {}",
            crate::text::status::duration(open)
        ));
    }
    parts.join(&format!(" {separator} "))
}

pub fn draw(app: &App, frame: &mut Frame<'_>, area: Rect) {
    let Some(agents) = &app.agents_box else {
        return;
    };
    let look = &app.settings.look;
    let width = usize::from(area.width);
    let area = super::open_panel(frame, area, title(app, agents), look);
    if agents.tab == Tab::Running {
        let lines = running_lines(app, agents, width, usize::from(area.height));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    let (rows, selected) = list(app, agents, width);
    let room = usize::from(area.height).saturating_sub(CHROME).max(1);
    let first = (selected + 1).saturating_sub(room);

    let filter_width = width.saturating_sub(FILTER.len()).max(1);
    let (filter_rows, (cursor_row, cursor_cell)) = agents.filter.rows(filter_width);
    let typed = filter_rows.get(cursor_row).cloned().unwrap_or_default();
    let mut lines = vec![Line::styled(format!("{FILTER}{typed}"), look.styles.text)];
    lines.push(Line::raw(""));
    if rows.is_empty() {
        lines.push(Line::styled("no agent", look.styles.dim));
    }
    lines.extend(rows.into_iter().skip(first).take(room));
    lines.resize(area.height.saturating_sub(3).into(), Line::raw(""));
    lines.push(match agents.chosen() {
        Some(agent) => Line::styled(
            fit(
                &clean(&summary(agent, &app.session.model, look.symbols.separator)),
                width,
                look.symbols.more,
            ),
            look.styles.dim,
        ),
        None => Line::raw(""),
    });
    lines.push(warnings(agents, width, look));
    lines.push(keys(look));
    frame.render_widget(Paragraph::new(lines), area);
    if let Ok(cell) = u16::try_from(FILTER.len() + cursor_cell) {
        frame.set_cursor_position((area.x + cell, area.y));
    }
}
