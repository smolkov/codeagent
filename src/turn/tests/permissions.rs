//! Denied and wrong calls, permission answers, "allow always", no one to
//! answer, questions as JSON.

use super::*;

#[tokio::test]
async fn denied_and_wrong_calls() {
    let mut f = Fixture::new(vec![
        calls(&[
            ("c1", "run_command", json!({"command": "rm -rf target"})),
            ("c2", "read_file", json!({})),
            ("c3", "read_file", Value::String("{\"path\": ".into())),
            ("c4", "fly", json!({})),
        ]),
        say("I could not."),
    ]);
    let (end, events) = f.turn("go", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(end.tool_calls, 4);
    let r = last_results(&f);
    assert!(r.iter().all(|(_, is_error)| *is_error));
    assert!(
        r[0].0
            .starts_with("denied by permission rule: deny run_command(rm)"),
        "{r:?}"
    );
    assert!(r[1].0.contains("invalid arguments for read_file"), "{r:?}");
    assert!(r[2].0.contains("not valid JSON"), "{r:?}");
    assert!(r[3].0.starts_with("unknown tool `fly`"), "{r:?}");
    let states: Vec<CallState> = final_states(&events).into_iter().map(|s| s.1).collect();
    assert_eq!(
        states,
        [
            CallState::Denied,
            CallState::Error,
            CallState::Error,
            CallState::Error
        ]
    );
}

#[tokio::test]
async fn permission_answers() {
    let mut f = Fixture::new(vec![
        calls(&[
            (
                "c1",
                "write_file",
                json!({"path": "a.txt", "content": "a\n"}),
            ),
            (
                "c2",
                "write_file",
                json!({"path": "b.txt", "content": "b\n"}),
            ),
            (
                "c3",
                "write_file",
                json!({"path": "c.txt", "content": "c\n"}),
            ),
        ]),
        say("done"),
    ]);
    let asker = TestAsker::answers(vec![
        Answer::Allow,
        Answer::Deny,
        Answer::DenyMessage {
            text: " write d.txt instead ".into(),
        },
    ]);
    let (end, events) = f.turn("write", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    let waiting: Vec<bool> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCall(c) if c.id == "c1" && c.state != CallState::Pending => {
                Some(c.details.is_some())
            }
            _ => None,
        })
        .collect();
    // `waiting` carries them; `running` after the answer does not again.
    assert_eq!(waiting, [true, false, false]);
    assert!(f.root.join("a.txt").exists());
    assert!(!f.root.join("b.txt").exists());
    assert!(!f.root.join("c.txt").exists());
    let r = last_results(&f);
    assert_eq!(r[0], ("created a.txt (1 line)".into(), false));
    assert_eq!(r[1], ("denied by the user".into(), true));
    assert_eq!(
        r[2],
        ("denied by the user: write d.txt instead".into(), true)
    );

    let asked = asker.asked();
    assert_eq!(
        asked.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(),
        ["q1", "q2", "q3"]
    );
    assert_eq!(asked[0].summary, "write_file: a.txt (1 line)");
    assert_eq!(asked[0].choices, PERMISSION_CHOICES);
    let QuestionKind::Permission(p) = &asked[0].kind else {
        panic!("not a permission question");
    };
    assert_eq!(p.reason_text, "default for write_file");
    assert_eq!(p.call.id, "c1");
    assert!(!p.proposals.is_empty());

    // Waiting while a question is open; closed with the answer.
    let waiting = events.iter().position(|e| {
        *e == SessionEvent::State {
            state: State::Waiting,
        }
    });
    let question = events
        .iter()
        .position(|e| matches!(e, SessionEvent::Question(_)));
    assert!(waiting < question);
    assert!(events.contains(&SessionEvent::QuestionClosed {
        id: "q2".into(),
        closed: Closed::Answered {
            answer: Answer::Deny,
            by: "test".into()
        }
    }));
}

#[tokio::test]
async fn allow_always_applies_to_later_calls() {
    let mut f = Fixture::new(vec![
        calls(&[
            ("c1", "run_command", json!({"command": "true"})),
            ("c2", "run_command", json!({"command": "true"})),
        ]),
        say("done"),
    ]);
    let asker = TestAsker::answers(vec![
        Answer::Continue,
        Answer::AllowAlways {
            rules: vec!["run_command(false)".into()],
        },
        Answer::DenyMessage { text: "  ".into() },
        Answer::AllowAlways {
            rules: vec!["run_command(true)".into()],
        },
    ]);
    let (end, events) = f.turn("run", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    // One question, asked four times: three answers were rejected.
    let asked = asker.asked();
    assert_eq!(asked.len(), 4);
    assert!(asked.iter().all(|q| q.id == "q1"));
    assert_eq!(
        asker.rejected(),
        [
            "`continue` is not an answer to this question",
            "the rules do not allow this call",
            "the message is empty",
        ]
    );
    let r = last_results(&f);
    assert_eq!(r[0], ("exit code 0".into(), false));
    assert_eq!(r[1], ("exit code 0".into(), false));
    assert_eq!(f.agent.env().session.rules().len(), 1);
    assert!(notices(&events).contains(&"rules added: allow run_command(true)".to_owned()));
}

#[tokio::test]
async fn no_one_can_answer() {
    let step = || calls(&[("c1", "write_file", json!({"path": "a.txt", "content": "a"}))]);
    let mut f = Fixture::new(vec![step(), say("no")]);
    let (_, events) = f.turn("write", &PolicyAsker::Deny).await;
    assert_eq!(
        last_results(&f)[0],
        (
            "denied: needs permission, and no one can answer".into(),
            true
        )
    );
    assert!(events.iter().any(|e| matches!(
        e,
        SessionEvent::QuestionClosed {
            closed: Closed::NoOne,
            ..
        }
    )));

    let mut f = Fixture::new(vec![step(), say("yes")]);
    f.turn("write", &PolicyAsker::Allow).await;
    assert!(f.root.join("a.txt").exists());
}

#[tokio::test]
async fn question_text_and_events_as_json() {
    let mut first = vec![text("I will write it.")];
    first.extend(call(
        "c1",
        "write_file",
        json!({"path": "a.txt", "content": "a"}),
    ));
    first.extend(done(StopReason::ToolUse));
    let mut f = Fixture::new(vec![Step::Events(first), say("ok")]);
    let asker = TestAsker::answers(vec![Answer::Allow]);
    let (_, events) = f.turn("write", &asker).await;
    let QuestionKind::Permission(p) = &asker.asked()[0].kind else {
        panic!("not a permission question");
    };
    assert_eq!(p.text.as_deref(), Some("I will write it."));

    let question = events
        .iter()
        .find(|e| matches!(e, SessionEvent::Question(_)))
        .unwrap();
    let value = serde_json::to_value(question).unwrap();
    assert_eq!(value["event"], "question");
    assert_eq!(value["kind"], "permission");
    assert_eq!(value["id"], "q1");
    assert_eq!(value["call"]["tool"], "write_file");
    assert_eq!(value["choices"][1], "allow_always");
    let closed = events
        .iter()
        .find(|e| matches!(e, SessionEvent::QuestionClosed { .. }))
        .unwrap();
    assert_eq!(
        serde_json::to_value(closed).unwrap(),
        json!({"event": "question_closed", "id": "q1", "closed": "answered",
               "answer": {"choice": "allow"}, "by": "test"})
    );
    let answer: Answer =
        serde_json::from_value(json!({"choice": "allow_always", "rules": ["edit(src/**)"]}))
            .unwrap();
    assert_eq!(
        answer,
        Answer::AllowAlways {
            rules: vec!["edit(src/**)".into()]
        }
    );
}
