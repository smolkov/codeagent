//! Cancelling while streaming, waiting, or running a command; command output.

use super::*;

#[tokio::test]
async fn cancel_answer_cancels_the_turn() {
    let mut f = Fixture::new(vec![calls(&[
        ("c1", "write_file", json!({"path": "a.txt", "content": "a"})),
        ("c2", "list_files", json!({})),
    ])]);
    let asker = TestAsker::answers(vec![Answer::Cancel]);
    let (end, events) = f.turn("write", &asker).await;
    assert_eq!(end.reason, EndReason::Cancelled);
    assert_eq!(end.requests, 1);
    let r = last_results(&f);
    assert_eq!(r[0], ("cancelled by the user".into(), true));
    assert_eq!(r[1], ("cancelled by the user".into(), true));
    assert_eq!(notices(&events), ["turn cancelled"]);
    assert_eq!(
        final_states(&events),
        [
            ("c1".into(), CallState::Cancelled),
            ("c2".into(), CallState::Cancelled)
        ]
    );
}

#[tokio::test]
async fn cancel_while_streaming() {
    let mut events = vec![text("Let me look")];
    events.extend(call("c1", "list_files", json!({})));
    events.push(Ok(Event::ToolCallStart {
        id: "c2".into(),
        name: "read_file".into(),
    }));
    let mut f = Fixture::new(vec![Step::Hang(events), say("next")]);
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        token.cancel();
    });
    let (end, events) = f.turn_with("look", &no_questions(), cancel).await;
    assert_eq!(end.reason, EndReason::Cancelled);
    // The text is kept, the calls are left out.
    assert_eq!(
        f.messages(),
        [Message::user("look"), Message::assistant("Let me look")]
    );
    assert_eq!(
        final_states(&events),
        [
            ("c2".into(), CallState::Cancelled),
            ("c1".into(), CallState::Cancelled)
        ]
    );

    // The next turn goes on from there.
    let (end, _) = f.turn("again", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
}

#[tokio::test]
async fn cancel_while_waiting() {
    let mut f = Fixture::new(vec![calls(&[(
        "c1",
        "write_file",
        json!({"path": "a.txt", "content": "a"}),
    )])]);
    let cancel = CancellationToken::new();
    let asker = TestAsker::new(vec![Act::CancelTurn(cancel.clone())]);
    let (end, events) = f.turn_with("write", &asker, cancel).await;
    assert_eq!(end.reason, EndReason::Cancelled);
    assert_eq!(last_results(&f)[0], ("cancelled by the user".into(), true));
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::QuestionClosed {
            closed: Closed::Cancelled,
            ..
        }
    )));
}

#[tokio::test]
async fn cancel_while_a_command_runs() {
    let mut f = Fixture::new(vec![calls(&[
        (
            "c1",
            "run_command",
            json!({"command": "echo start; sleep 5"}),
        ),
        ("c2", "list_files", json!({})),
    ])]);
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        token.cancel();
    });
    let started = Instant::now();
    let (end, events) = f.turn_with("run", &no_questions(), cancel).await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(end.reason, EndReason::Cancelled);
    let r = last_results(&f);
    assert_eq!(r[0], ("start\ncancelled by the user".into(), true));
    assert_eq!(r[1], ("cancelled by the user".into(), true));
    assert_eq!(
        final_states(&events),
        [
            ("c1".into(), CallState::Cancelled),
            ("c2".into(), CallState::Cancelled)
        ]
    );
}

#[tokio::test]
async fn command_output_arrives_while_it_runs() {
    let mut f = Fixture::new(vec![
        calls(&[(
            "c1",
            "run_command",
            json!({"command": "echo one; sleep 0.3; echo two"}),
        )]),
        say("ok"),
    ]);
    let (_, events) = f.turn("run", &no_questions()).await;
    let output: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCall(c) => c.output.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(output.concat(), "one\ntwo\n");
    assert!(output.len() >= 2, "{output:?}");
}
