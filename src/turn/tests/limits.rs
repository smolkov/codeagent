//! The request and tool-call limits, the budget of a new turn.

use super::*;

#[tokio::test]
async fn request_limit_continue() {
    let limits = Limits {
        max_requests: 2,
        max_tool_calls: 100,
    };
    let steps = vec![
        read_call("c1"),
        read_call("c2"),
        read_call("c3"),
        say("done"),
    ];
    let mut f = Fixture::with_limits(steps, limits);
    let asker = TestAsker::answers(vec![Answer::Continue]);
    let (end, _) = f.turn("go", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!((end.requests, end.tool_calls), (4, 3));
    let asked = asker.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].summary,
        "turn limit reached (2 requests, 2 tool calls)"
    );
    assert_eq!(asked[0].choices, LIMIT_CHOICES);
    assert_eq!(
        asked[0].kind,
        QuestionKind::Limit(Limit {
            max_requests: 2,
            max_tool_calls: 100,
            requests: 2,
            tool_calls: 2
        })
    );
}

#[tokio::test]
async fn request_limit_stop() {
    let limits = Limits {
        max_requests: 2,
        max_tool_calls: 100,
    };
    for act in [Act::Answer(Answer::Stop), Act::NoOne] {
        let steps = vec![read_call("c1"), read_call("c2"), say("never")];
        let mut f = Fixture::with_limits(steps, limits);
        let (end, events) = f.turn("go", &TestAsker::new(vec![act])).await;
        assert_eq!(end.reason, EndReason::Limit);
        assert_eq!(end.requests, 2);
        assert_eq!(notices(&events), ["limit reached"]);
        assert_eq!(f.messages().len(), 5);
    }
}

#[tokio::test]
async fn tool_call_limit() {
    let limits = Limits {
        max_requests: 100,
        max_tool_calls: 2,
    };
    let three = || {
        calls(&[
            ("c1", "list_files", json!({})),
            ("c2", "list_files", json!({})),
            ("c3", "list_files", json!({})),
        ])
    };

    let mut f = Fixture::with_limits(vec![three(), say("never")], limits);
    let asker = TestAsker::answers(vec![Answer::Stop]);
    let (end, events) = f.turn("go", &asker).await;
    assert_eq!(end.reason, EndReason::Limit);
    assert_eq!((end.requests, end.tool_calls), (1, 2));
    let r = last_results(&f);
    assert!(!r[0].1 && !r[1].1);
    assert_eq!(
        r[2],
        ("not run: the turn was stopped at its limit".into(), true)
    );
    assert_eq!(final_states(&events)[2].1, CallState::Cancelled);

    let mut f = Fixture::with_limits(vec![three(), say("done")], limits);
    let asker = TestAsker::answers(vec![Answer::Continue]);
    let (end, _) = f.turn("go", &asker).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(end.tool_calls, 3);
    assert!(!last_results(&f)[2].1);
}

#[tokio::test]
async fn a_new_turn_has_a_full_budget() {
    let limits = Limits {
        max_requests: 1,
        max_tool_calls: 100,
    };
    let mut f = Fixture::with_limits(vec![say("one"), say("two")], limits);
    let (end, _) = f.turn("1", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    let (end, _) = f.turn("2", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
}
