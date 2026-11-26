//! `todo`: the model keeps a short task list (see `spec/tools-model.md`, "todo",
//! and RFC 0046). Pure: the session log keeps the list; this checks the
//! arguments and makes the spec.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::provider::ToolSpec;

pub const NAME: &str = "todo";

const MAX_ITEMS: usize = 30;
const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Pending,
    Active,
    Done,
}

/// One item of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub text: String,
    pub state: TaskState,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    items: Vec<ItemIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemIn {
    text: String,
    state: String,
}

/// The list a call gives, or what is wrong with it.
pub fn check(arguments: &Value) -> Result<Vec<Task>, String> {
    let args: Args = serde_json::from_value(arguments.clone())
        .map_err(|e| format!("invalid arguments for todo: {e}"))?;
    if args.items.len() > MAX_ITEMS {
        return Err(format!("{} items; at most {MAX_ITEMS}", args.items.len()));
    }
    let mut tasks = Vec::with_capacity(args.items.len());
    let mut active = 0;
    for (i, item) in args.items.into_iter().enumerate() {
        let n = i + 1;
        // One line, without controls: clients show it as it is.
        let text = crate::text::safe::terminal(&item.text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            return Err(format!("item {n}: text is empty"));
        }
        let chars = text.chars().count();
        if chars > MAX_TEXT {
            return Err(format!(
                "item {n}: text has {chars} characters; at most {MAX_TEXT}"
            ));
        }
        let state = match item.state.as_str() {
            "pending" => TaskState::Pending,
            "active" => TaskState::Active,
            "done" => TaskState::Done,
            other => {
                return Err(format!(
                    "item {n}: state must be pending, active or done, not {other:?}"
                ));
            }
        };
        if state == TaskState::Active {
            active += 1;
            if active > 1 {
                return Err(format!(
                    "item {n}: only one item may be active; mark the others pending or done"
                ));
            }
        }
        tasks.push(Task { text, state });
    }
    Ok(tasks)
}

/// The number of items done.
pub fn done(tasks: &[Task]) -> usize {
    tasks.iter().filter(|t| t.state == TaskState::Done).count()
}

/// The active item.
pub fn active(tasks: &[Task]) -> Option<&Task> {
    tasks.iter().find(|t| t.state == TaskState::Active)
}

/// `2/5 done`, or `cleared` for an empty list.
pub fn summary(tasks: &[Task]) -> String {
    if tasks.is_empty() {
        "cleared".to_owned()
    } else {
        format!("{}/{} done", done(tasks), tasks.len())
    }
}

/// The result for the model: the counts, not the list again.
pub fn result_text(tasks: &[Task]) -> String {
    if tasks.is_empty() {
        return "ok: the list is empty".to_owned();
    }
    let active = usize::from(active(tasks).is_some());
    let done = done(tasks);
    let pending = tasks.len() - done - active;
    format!("ok: {done} done, {active} active, {pending} pending")
}

/// `tasks 2/5 done · now: Fix the parser`: one line for a change of the
/// list, in `codeagent chat`.
pub fn change_line(tasks: &[Task], separator: &str) -> String {
    match active(tasks) {
        Some(task) => format!("tasks {} {separator} now: {}", summary(tasks), task.text),
        None => format!("tasks {}", summary(tasks)),
    }
}

/// The result of a call when `todo = "deny"`.
pub const NOT_AVAILABLE: &str = "todo is not available; keep track of the steps yourself";

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: NAME.into(),
        description: "Keep a short task list for work with several steps, so you and the \
                      user see what is done and what is left. Send the whole list each time; \
                      it replaces the last one. Mark one item active while you work on it, \
                      and mark items done as soon as they are. Not needed for a task of one \
                      or two steps."
            .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "maxItems": MAX_ITEMS,
                    "description": "The whole list, in order; empty to clear it.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "text": {"type": "string", "description": "The step, in a few words."},
                            "state": {"type": "string", "enum": ["pending", "active", "done"]}
                        },
                        "required": ["text", "state"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["items"],
            "additionalProperties": false
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, state: &str) -> Value {
        json!({"text": text, "state": state})
    }

    #[test]
    fn checks() {
        let tasks = check(&json!({"items": [
            item(" Read the parser ", "done"),
            item("Fix the bug", "active"),
            item("Run the tests", "pending")
        ]}))
        .unwrap();
        assert_eq!(tasks[0].text, "Read the parser");
        let cleaned =
            check(&json!({"items": [item("Fix\n the\u{1b}[2J \u{202e}bug", "active")]})).unwrap();
        assert_eq!(cleaned[0].text, "Fix the bug");
        assert_eq!(summary(&tasks), "1/3 done");
        assert_eq!(result_text(&tasks), "ok: 1 done, 1 active, 1 pending");
        assert_eq!(active(&tasks).unwrap().text, "Fix the bug");

        assert_eq!(
            change_line(&tasks, "·"),
            "tasks 1/3 done · now: Fix the bug"
        );
        let empty = check(&json!({"items": []})).unwrap();
        assert_eq!(summary(&empty), "cleared");
        assert_eq!(result_text(&empty), "ok: the list is empty");
    }

    #[test]
    fn errors() {
        let e = check(&json!({"items": [item("a", "active"), item("b", "active")]})).unwrap_err();
        assert_eq!(
            e,
            "item 2: only one item may be active; mark the others pending or done"
        );
        let e = check(&json!({"items": [item("a", "done"), item("  ", "done")]})).unwrap_err();
        assert_eq!(e, "item 2: text is empty");
        let e = check(&json!({"items": [item("a", "started")]})).unwrap_err();
        assert_eq!(
            e,
            "item 1: state must be pending, active or done, not \"started\""
        );
        let long = "x".repeat(201);
        let e = check(&json!({"items": [item(&long, "done")]})).unwrap_err();
        assert_eq!(e, "item 1: text has 201 characters; at most 200");
        let many: Vec<_> = (0..31).map(|i| item(&i.to_string(), "pending")).collect();
        let e = check(&json!({"items": many})).unwrap_err();
        assert_eq!(e, "31 items; at most 30");
        let e = check(&json!({"tasks": []})).unwrap_err();
        assert!(e.starts_with("invalid arguments for todo"), "{e}");
    }
}
