//! The task list above the activity line (RFC 0046).

#![allow(clippy::wildcard_imports)]

use super::activity::{state_event, thinking};
use super::*;
use crate::tools::todo::{Task, TaskState};

fn tasks(n: usize, active: usize) -> Vec<Task> {
    (0..n)
        .map(|i| Task {
            text: format!("Step {i}"),
            state: match i.cmp(&active) {
                std::cmp::Ordering::Less => TaskState::Done,
                std::cmp::Ordering::Equal => TaskState::Active,
                std::cmp::Ordering::Greater => TaskState::Pending,
            },
        })
        .collect()
}

fn listed(n: usize, active: usize) -> App {
    let mut app = thinking();
    app.update(live(SessionEvent::TodoChanged {
        items: tasks(n, active),
    }));
    app
}

#[test]
fn frame_tasks_running() {
    let mut app = listed(4, 1);
    insta::assert_snapshot!(screen(&mut app, 80, 24));
}

#[test]
fn frame_tasks_folded() {
    let mut app = listed(4, 1);
    app.update(state_event(State::Idle));
    insta::assert_snapshot!(screen(&mut app, 80, 24));
}

#[test]
fn a_long_list_keeps_the_active_item() {
    let mut app = listed(20, 15);
    let text = screen(&mut app, 80, 30);
    assert!(text.contains("▸ Step 15"), "{text}");
    assert!(text.contains("✓ Step 13"), "{text}");
    assert!(!text.contains("Step 12"), "{text}");
    assert!(text.contains("+13 more"), "{text}");
}

#[test]
fn the_folded_row_goes_when_all_are_done() {
    let mut app = listed(3, 3);
    app.update(state_event(State::Idle));
    assert!(!screen(&mut app, 80, 24).contains("Tasks"));
    // An empty list clears it while the turn runs.
    let mut app = listed(3, 1);
    app.update(live(SessionEvent::TodoChanged { items: Vec::new() }));
    assert!(!screen(&mut app, 80, 24).contains("Step"));
}

#[test]
fn the_list_comes_back_with_the_log() {
    let mut app = app_with(vec![SessionEvent::TodoChanged { items: tasks(2, 0) }]);
    assert!(screen(&mut app, 80, 24).contains("Tasks 0/2 done"));
}
