//! The `todo` tool (RFC 0046).

use super::*;
use crate::tools::todo::{Task, TaskState};

fn list() -> Value {
    json!({"items": [
        {"text": "Read the parser", "state": "done"},
        {"text": "Fix the bug", "state": "active"},
        {"text": "Run the tests", "state": "pending"}
    ]})
}

#[tokio::test]
async fn todo_sends_the_list_and_gives_the_counts() {
    let mut f = Fixture::new(vec![
        calls(&[("c1", "todo", list())]),
        calls(&[(
            "c2",
            "todo",
            json!({"items": [{"text": "a", "state": "active"}, {"text": "b", "state": "active"}]}),
        )]),
        say("done"),
    ]);
    let (_, events) = f.turn("go", &no_questions()).await;
    let lists: Vec<&Vec<Task>> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::TodoChanged { items } => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(lists.len(), 1, "a wrong list sends nothing");
    assert_eq!(lists[0].len(), 3);
    assert_eq!(lists[0][1].state, TaskState::Active);
    assert_eq!(crate::events::last_tasks(&events), *lists[0]);
    assert_eq!(
        final_states(&events),
        [
            ("c1".into(), CallState::Done),
            ("c2".into(), CallState::Error)
        ]
    );
    let messages = f.messages();
    let first = messages
        .iter()
        .find(|m| m.role == Role::User && !results(m).is_empty())
        .unwrap();
    assert_eq!(
        results(first),
        [("ok: 1 done, 1 active, 1 pending".to_owned(), false)]
    );
    assert_eq!(
        last_results(&f),
        [(
            "item 2: only one item may be active; mark the others pending or done".to_owned(),
            true
        )]
    );
}

#[tokio::test]
async fn todo_deny_leaves_the_tool_out() {
    let mut f = Fixture::new(vec![calls(&[("c1", "todo", list())]), say("ok")]);
    f.agent.env.permissions = Arc::new(parse_for_test("[permissions]\ntodo = \"deny\"\n", None));
    let (_, events) = f.turn("go", &no_questions()).await;
    assert!(f.requests()[0].tools.iter().all(|t| t.name != "todo"));
    assert_eq!(final_states(&events), [("c1".into(), CallState::Denied)]);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::TodoChanged { .. }))
    );
}
