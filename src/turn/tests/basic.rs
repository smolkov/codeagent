//! Plain answers, tool round trips, full outputs.

use super::*;

#[tokio::test]
async fn plain_answer() {
    let mut f = Fixture::new(vec![say("Hello.")]);
    let (end, events) = f.turn("hi", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!((end.requests, end.tool_calls), (1, 0));
    assert_eq!((end.input_tokens, end.output_tokens), (100, 10));
    assert_eq!(
        events,
        [
            SessionEvent::State {
                state: State::Working
            },
            SessionEvent::UserMessage {
                text: "hi".into(),
                images: Vec::new()
            },
            SessionEvent::TextDelta {
                text: "Hello.".into()
            },
            SessionEvent::TextDone {
                text: "Hello.".into()
            },
            SessionEvent::Usage {
                input_tokens: 100,
                output_tokens: 10,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                context_tokens: 110,
                model: "test/m".into(),
            },
            SessionEvent::TurnEnd(end),
            SessionEvent::State { state: State::Idle },
        ]
    );
    assert_eq!(
        f.messages(),
        [Message::user("hi"), Message::assistant("Hello.")]
    );
    let request = &f.requests()[0];
    assert_eq!(request.model, "model-1");
    assert_eq!(request.max_output_tokens, Some(1000));
    assert_eq!(request.tools.len(), 12);
    assert_eq!(request.tools[9].name, "ask_user");
    assert_eq!(request.tools[10].name, "todo");
    assert_eq!(request.tools[11].name, "command_output");
    assert!(request.system.contains("Today: 2026-11-01"));
}

#[tokio::test]
async fn tool_round_trip_in_order() {
    let mut first = vec![text("Reading the file.")];
    first.extend(call("c1", "read_file", json!({"path": "a.txt"})));
    first.extend(call("c2", "list_files", json!({})));
    first.extend(done(StopReason::ToolUse));
    let mut f = Fixture::new(vec![Step::Events(first), say("It says hello.")]);
    f.write("a.txt", "hello\n");
    let (end, events) = f.turn("what is in a.txt?", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!((end.requests, end.tool_calls), (2, 2));

    let messages = f.messages();
    assert_eq!(messages.len(), 4);
    let r = results(&messages[2]);
    assert!(
        r[0].0.contains("1\thello") || r[0].0.contains("hello"),
        "{r:?}"
    );
    assert!(r[1].0.contains("a.txt"), "{r:?}");
    assert!(!r[0].1 && !r[1].1);

    // The second request carries both results.
    let second = &f.requests()[1];
    assert_eq!(second.messages.len(), 3);

    // Each call: pending (start), pending (arguments), running, done.
    let c1: Vec<CallState> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCall(c) if c.id == "c1" => Some(c.state),
            _ => None,
        })
        .collect();
    assert_eq!(
        c1,
        [
            CallState::Pending,
            CallState::Pending,
            CallState::Running,
            CallState::Done
        ]
    );
    assert_eq!(
        final_states(&events),
        [
            ("c1".into(), CallState::Done),
            ("c2".into(), CallState::Done)
        ]
    );
    // A call allowed without a question sends its details with `running`,
    // once; a question sends them with `waiting`.
    let details: Vec<(CallState, bool)> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCall(c) if c.id == "c1" => Some((c.state, c.details.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(
        details,
        [
            (CallState::Pending, false),
            (CallState::Pending, false),
            (CallState::Running, true),
            (CallState::Done, false)
        ]
    );
    assert!(matches!(
        events.iter().find_map(|e| match e {
            SessionEvent::ToolCall(c) => c.details.as_deref(),
            _ => None,
        }),
        Some(crate::tools::Details::ReadFile { .. })
    ));
}

#[tokio::test]
async fn end_turn_with_calls_runs_them() {
    let mut first = call("c1", "list_files", json!({}));
    first.extend(done(StopReason::EndTurn));
    let mut f = Fixture::new(vec![Step::Events(first), say("ok")]);
    let (end, _) = f.turn("list", &no_questions()).await;
    assert_eq!((end.reason, end.requests), (EndReason::Done, 2));
}

#[tokio::test]
async fn full_output_is_kept() {
    let mut f = Fixture::new(vec![
        calls(&[(
            "c1",
            "run_command",
            json!({"command": "echo start; sleep 0; seq 100000 106000; echo end"}),
        )]),
        say("ok"),
    ]);
    // Distinct lines: the cleaner collapses runs of the same line.
    // `seq` is not allowed by the config; allow it.
    let asker = TestAsker::answers(vec![Answer::Allow]);
    f.turn("run", &asker).await;
    let r = last_results(&f);
    assert!(r[0].0.contains("characters cut"), "{}", r[0].0.len());
    let full = f.agent.history().full_output("c1").unwrap();
    assert!(full.len() > 40_000 && full.contains("end\nexit code 0"));
}
