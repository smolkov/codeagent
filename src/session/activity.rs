//! What a session in a turn does now, for the Running tab of the agent box
//! (RFC 0036): as the TUI's activity line says it, but kept by the server
//! for every session.

use crate::events::{SessionEvent, State};

/// The activity after `event`; `None` when the session leaves the turn.
/// `current` is the activity before it, `None` outside a turn.
pub fn next(current: Option<&str>, event: &SessionEvent) -> Option<String> {
    let keep = || current.map(str::to_owned);
    match event {
        SessionEvent::State { state } => match state {
            State::Working | State::Waiting => Some(keep().unwrap_or_else(thinking)),
            State::Idle | State::Saved => None,
        },
        SessionEvent::TextDelta { .. } => Some("writing".to_owned()),
        SessionEvent::ToolCall(call) if call.state.is_final() => Some(thinking()),
        SessionEvent::ToolCall(call) => Some(match &call.summary {
            Some(summary) => format!("{} {summary}", call.name),
            None => call.name.clone(),
        }),
        SessionEvent::Usage { .. } if current == Some("writing") => Some(thinking()),
        SessionEvent::Retry { attempt, max, .. } => Some(format!("retrying ({attempt}/{max})")),
        SessionEvent::Ended { .. } => None,
        _ => keep(),
    }
}

fn thinking() -> String {
    "thinking".to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::events::{CallState, ToolCallEvent};

    fn call(state: CallState, summary: Option<&str>) -> SessionEvent {
        SessionEvent::ToolCall(ToolCallEvent {
            id: "c1".into(),
            name: "read_file".into(),
            state,
            summary: summary.map(Into::into),
            arguments: Value::Null,
            output: None,
            result: None,
            details: None,
        })
    }

    #[test]
    fn a_turn_as_it_goes() {
        let working = SessionEvent::State {
            state: State::Working,
        };
        let mut now = next(None, &working);
        assert_eq!(now.as_deref(), Some("thinking"));
        now = next(
            now.as_deref(),
            &SessionEvent::TextDelta { text: "a".into() },
        );
        assert_eq!(now.as_deref(), Some("writing"));
        now = next(now.as_deref(), &call(CallState::Pending, None));
        assert_eq!(now.as_deref(), Some("read_file"));
        now = next(now.as_deref(), &call(CallState::Running, Some("src/io.c")));
        assert_eq!(now.as_deref(), Some("read_file src/io.c"));
        // A question keeps it; `waiting` too.
        let waiting = SessionEvent::State {
            state: State::Waiting,
        };
        now = next(now.as_deref(), &waiting);
        assert_eq!(now.as_deref(), Some("read_file src/io.c"));
        now = next(now.as_deref(), &call(CallState::Done, Some("src/io.c")));
        assert_eq!(now.as_deref(), Some("thinking"));
        let retry = SessionEvent::Retry {
            attempt: 2,
            max: 3,
            reason: "HTTP 503".into(),
        };
        now = next(now.as_deref(), &retry);
        assert_eq!(now.as_deref(), Some("retrying (2/3)"));
        let idle = SessionEvent::State { state: State::Idle };
        assert_eq!(next(now.as_deref(), &idle), None);
    }
}
