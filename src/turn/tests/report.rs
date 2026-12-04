//! The `report` tool ends the work (`codeagent run --report`).

use super::*;

fn report() -> Value {
    json!({"status": "solved", "summary": "Read it."})
}

#[tokio::test]
async fn a_valid_report_ends_the_turn_without_another_request() {
    let mut f = Fixture::new(vec![
        read_call("c1"),
        calls(&[
            ("c2", "read_file", json!({"path": "a.txt"})),
            ("c3", "report", report()),
        ]),
        say("never asked for"),
    ]);
    f.agent.offer_report();
    let (end, events) = f.turn("go", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(end.requests, 2);
    assert_eq!(f.requests().len(), 2);
    // The calls before it in the same answer ran.
    let states: Vec<CallState> = final_states(&events).into_iter().map(|(_, s)| s).collect();
    assert_eq!(states.last(), Some(&CallState::Done));
    assert_eq!(states.len(), 3);
    assert_eq!(last_results(&f).last().unwrap().0, "saved: no findings");
    assert!(f.agent.report().is_some());
}

#[tokio::test]
async fn a_wrong_report_lets_the_model_go_on() {
    let mut f = Fixture::new(vec![
        calls(&[("c1", "report", json!({"status": "maybe", "summary": "x"}))]),
        calls(&[("c2", "report", report())]),
        say("never asked for"),
    ]);
    f.agent.offer_report();
    let (end, _) = f.turn("go", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(f.requests().len(), 2);
}

#[tokio::test]
async fn a_report_where_none_is_offered_ends_nothing() {
    let mut f = Fixture::new(vec![calls(&[("c1", "report", report())]), say("ok")]);
    let (end, _) = f.turn("go", &no_questions()).await;
    assert_eq!(end.reason, EndReason::Done);
    assert_eq!(f.requests().len(), 2);
    assert!(f.agent.report().is_none());
}
