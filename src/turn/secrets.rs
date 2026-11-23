//! Secrets hidden from the model and put back into edited files (RFC 0030).

use serde_json::Value;

use super::Runner;
use super::calls::CallIn;
use crate::events::{EventSink, SessionEvent};
use crate::secrets::Redactor;
use crate::tools;

/// The bullet about placeholders, for the system prompt.
const SECRETS_BULLET: &str = "- Secrets in files, output and messages are shown as \
     [secret: KIND #ID]. Never ask for their values. You may write a placeholder into a file \
     you edit and the real value is kept; in commands, use the environment variable instead.\n";

/// The prompt with the bullet about placeholders, before the one about
/// focused changes.
pub(super) fn with_secrets(system: &str) -> String {
    match system.find("- Keep changes focused") {
        Some(at) => format!(
            "{}{SECRETS_BULLET}{}",
            system.get(..at).unwrap_or(""),
            system.get(at..).unwrap_or("")
        ),
        None => format!("{system}\n{SECRETS_BULLET}"),
    }
}

/// The details of a call with the secrets in their strings hidden.
pub(super) fn hide_in_details(secrets: &Redactor, details: &tools::Details) -> tools::Details {
    serde_json::to_value(details)
        .ok()
        .map(|value| secrets.redact_json(&value))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_else(|| details.clone())
}

impl Runner {
    /// The user's message with its secrets hidden, and a notice that says
    /// which.
    pub(super) fn hide_in_message(&self, message: String, events: &EventSink) -> String {
        let Some(secrets) = &self.secrets else {
            return message;
        };
        let redacted = secrets.redact(&message);
        if redacted.hidden.is_empty() {
            return message;
        }
        let mut names: Vec<&str> = redacted
            .hidden
            .iter()
            .map(|p| {
                p.strip_prefix("[secret: ")
                    .and_then(|p| p.strip_suffix(']'))
                    .unwrap_or(p)
            })
            .collect();
        names.dedup();
        events.emit(SessionEvent::Notice {
            text: format!(
                "hidden from the model in your message: {}",
                names.join(", ")
            ),
        });
        redacted.text
    }

    /// The arguments of `edit_file` and `write_file` with the values of the
    /// placeholders the session has seen put back, for files in the
    /// workspace and the writable extra directories (RFC 0030). `None`
    /// when nothing changes; an error for an `old_text` with a placeholder
    /// whose value is not known.
    pub(super) fn restore_secrets(&self, call: &CallIn) -> Result<Option<Value>, String> {
        let Some(secrets) = &self.secrets else {
            return Ok(None);
        };
        let fields: &[&str] = match call.name.as_str() {
            "edit_file" => &["old_text", "new_text"],
            "write_file" => &["content"],
            _ => return Ok(None),
        };
        let Some(path) = call.arguments.get("path").and_then(Value::as_str) else {
            return Ok(None);
        };
        let resolved = self.env.workspace.resolve(path);
        if resolved.is_outside() || self.env.workspace.in_scratch(&resolved) {
            return Ok(None);
        }
        let mut arguments = call.arguments.clone();
        let mut changed = false;
        for field in fields {
            let Some(text) = arguments.get(*field).and_then(Value::as_str) else {
                continue;
            };
            let restored = secrets.restore(text);
            if *field == "old_text"
                && let Some(first) = restored.unknown.first()
            {
                return Err(format!(
                    "old_text contains {first}, whose value is not known in this session; \
                     read the file again"
                ));
            }
            if restored.text != text
                && let Some(slot) = arguments.get_mut(*field)
            {
                *slot = Value::String(restored.text);
                changed = true;
            }
        }
        Ok(changed.then_some(arguments))
    }
}
