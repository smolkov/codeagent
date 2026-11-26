//! The conversation of `codeagent chat`.

use super::*;

#[test]
fn conversation_streams() {
    let mut c = Conversation::new(true, false);
    let call = |state, result: Option<&str>| {
        SessionEvent::ToolCall(ToolCallEvent {
            details: None,
            id: "c1".into(),
            name: "read_file".into(),
            state,
            summary: (state == CallState::Running).then(|| "a.rs".to_owned()),
            arguments: json!({"path": "a.rs"}),
            output: None,
            result: result.map(|t| CallResult {
                text: t.into(),
                is_error: false,
            }),
        })
    };
    c.sent("hi");
    let mut out = String::new();
    for event in [
        SessionEvent::UserMessage {
            text: "hi".into(),
            images: Vec::new(),
        },
        SessionEvent::TextDelta {
            text: "Let me ".into(),
        },
        SessionEvent::TextDelta {
            text: "look.".into(),
        },
        call(CallState::Running, None),
        call(CallState::Done, Some("x\ny\n")),
        SessionEvent::TextDelta {
            text: "Done".into(),
        },
        SessionEvent::TextDone {
            text: "Done".into(),
        },
        SessionEvent::Notice {
            text: "turn cancelled".into(),
        },
    ] {
        out.push_str(&c.event(&event, false));
    }
    assert_eq!(
        out,
        "Let me look.\n✓ read_file a.rs — 2 lines\nDone\ncodeagent: turn cancelled\n"
    );
    // Messages from the log and from other clients are shown.
    assert_eq!(
        c.event(
            &SessionEvent::UserMessage {
                text: "hi".into(),
                images: Vec::new()
            },
            true
        ),
        "> hi\n"
    );
    assert_eq!(
        c.event(&SessionEvent::TextDelta { text: "a".into() }, false),
        "a"
    );
    assert!(c.mid_line());
    assert_eq!(
        c.event(
            &SessionEvent::UserMessage {
                text: "x".into(),
                images: Vec::new()
            },
            false
        ),
        "\n> x\n"
    );
}

#[test]
fn plain_output_leaves_out_escape_sequences() {
    let mut c = Conversation::new(true, true);
    let out = c.event(
        &SessionEvent::TextDelta {
            text: "copied\u{1b}]52;c;ZXZpbA==\u{7} \u{1b}[2Kdone\n".into(),
        },
        false,
    );
    assert_eq!(out, "copied done\n");
    // The colours of codeagent itself stay.
    let note = c.note("hi \u{1b}[31mthere");
    assert_eq!(note, "\u{1b}[2mcodeagent: hi there\u{1b}[0m\n");

    let mut r = super::events::Renderer::new(true);
    r.event(&SessionEvent::TextDone {
        text: "answer\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\".into(),
    });
    r.event(&SessionEvent::TurnEnd(crate::events::TurnEnd {
        reason: crate::events::EndReason::Done,
        requests: 1,
        tool_calls: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
    }));
    assert_eq!(r.answer(), Some("answerlink"));
}

#[test]
fn chat_shows_a_task_list_change_as_one_line() {
    use crate::tools::todo::{Task, TaskState};
    let mut c = Conversation::new(true, false);
    let items = vec![
        Task {
            text: "Read".into(),
            state: TaskState::Done,
        },
        Task {
            text: "Fix the parser".into(),
            state: TaskState::Active,
        },
    ];
    let out = c.event(&SessionEvent::TodoChanged { items }, false);
    assert_eq!(out, "tasks 1/2 done · now: Fix the parser\n");
    // The done call itself adds no line; a failed one does.
    let call = |state| {
        SessionEvent::ToolCall(ToolCallEvent {
            details: None,
            id: "c1".into(),
            name: "todo".into(),
            state,
            summary: None,
            arguments: json!({"items": []}),
            output: None,
            result: Some(CallResult {
                text: "item 1: text is empty".into(),
                is_error: state == CallState::Error,
            }),
        })
    };
    assert_eq!(c.event(&call(CallState::Done), false), "");
    assert!(!c.event(&call(CallState::Error), false).is_empty());
    // `codeagent run` leaves out the done call too.
    let mut r = super::events::Renderer::new(true);
    assert_eq!(r.event(&call(CallState::Done)), "");
    assert!(r.event(&call(CallState::Error)).starts_with("✗ todo"));
    let out = c.event(&SessionEvent::TodoChanged { items: Vec::new() }, false);
    assert_eq!(out, "tasks cleared\n");
}
