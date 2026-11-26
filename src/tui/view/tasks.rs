//! The model's task list above the activity line (see
//! `spec/tui-conversation.md`, "Task list"): the whole list while a turn
//! runs, one folded row after it.

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::events::State;
use crate::tools::todo::{self, Task, TaskState};
use crate::tui::app::App;
use crate::tui::wrap::fit;

/// The most rows of the list while a turn runs.
pub const MAX_ROWS: usize = 8;

/// The rows of the list now; none when it is hidden.
pub fn lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let tasks = &app.tasks;
    if tasks.is_empty() || app.prompt.is_some() || app.ended.is_some() {
        return Vec::new();
    }
    let look = &app.settings.look;
    let styles = &look.styles;
    let more = look.symbols.more;
    if app.session.state != State::Working {
        if todo::done(tasks) == tasks.len() {
            return Vec::new();
        }
        let text = format!("Tasks {}", todo::summary(tasks));
        return vec![Line::from(Span::styled(
            fit(&text, width, more),
            styles.dim,
        ))];
    }
    let (start, shown) = window(tasks);
    let mut lines: Vec<Line<'static>> = tasks
        .iter()
        .skip(start)
        .take(shown)
        .map(|task| {
            let glyph = glyph(task.state, look.symbols.unicode);
            let room = width.saturating_sub(glyph.width() + 1);
            let text = fit(&task.text, room, more);
            let (glyph_style, text_style) = match task.state {
                TaskState::Done => (styles.success, styles.dim),
                TaskState::Active => (styles.accent, styles.text.add_modifier(Modifier::BOLD)),
                TaskState::Pending => (styles.dim, styles.text),
            };
            Line::from(vec![
                Span::styled(format!("{glyph} "), glyph_style),
                Span::styled(text, text_style),
            ])
        })
        .collect();
    let hidden = tasks.len() - shown;
    if hidden > 0 {
        let text = format!("  +{hidden} more");
        lines.push(Line::from(Span::styled(
            fit(&text, width, more),
            styles.dim,
        )));
    }
    lines
}

/// The first item shown and how many: all of a short list; of a long one
/// a row less than [`MAX_ROWS`], for the `+N more` row, around the active
/// item (or the first not done).
fn window(tasks: &[Task]) -> (usize, usize) {
    if tasks.len() <= MAX_ROWS {
        return (0, tasks.len());
    }
    let shown = MAX_ROWS - 1;
    let focus = tasks
        .iter()
        .position(|t| t.state == TaskState::Active)
        .or_else(|| tasks.iter().position(|t| t.state != TaskState::Done))
        .unwrap_or(0);
    let start = focus.saturating_sub(2).min(tasks.len() - shown);
    (start, shown)
}

fn glyph(state: TaskState, unicode: bool) -> &'static str {
    match (state, unicode) {
        (TaskState::Done, true) => "✓",
        (TaskState::Active, true) => "▸",
        (TaskState::Pending, true) => "○",
        (TaskState::Done, false) => "x",
        (TaskState::Active, false) => ">",
        (TaskState::Pending, false) => "-",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(active: Option<usize>, done: usize, n: usize) -> Vec<Task> {
        (0..n)
            .map(|i| Task {
                text: format!("step {i}"),
                state: if Some(i) == active {
                    TaskState::Active
                } else if i < done {
                    TaskState::Done
                } else {
                    TaskState::Pending
                },
            })
            .collect()
    }

    #[test]
    fn window_keeps_the_active_item() {
        assert_eq!(window(&list(Some(1), 1, 5)), (0, 5));
        assert_eq!(window(&list(Some(1), 1, 8)), (0, 8));
        assert_eq!(window(&list(Some(1), 1, 20)), (0, 7));
        assert_eq!(window(&list(Some(10), 10, 20)), (8, 7));
        assert_eq!(window(&list(Some(19), 19, 20)), (13, 7));
        // No active item: around the first not done.
        assert_eq!(window(&list(None, 12, 20)), (10, 7));
        assert_eq!(window(&list(None, 20, 20)), (0, 7));
    }
}
