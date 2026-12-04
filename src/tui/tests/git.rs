//! The git part of the session row (RFC 0050): branch, ahead and behind,
//! an operation in progress, a detached head; ASCII; the order of leaving
//! parts out; colours; a branch name from the repository cleaned.

use super::*;
use crate::protocol::{GitInfo, GitOperation};

fn git(branch: &str) -> GitInfo {
    GitInfo {
        branch: branch.to_owned(),
        detached: false,
        ahead: None,
        behind: None,
        operation: None,
    }
}

/// An app whose session has `git`, as the last `list` says.
fn app_on(git: Option<GitInfo>, unicode: bool) -> App {
    let mut session = info();
    session.git = git;
    let attached = Attachment {
        session: session.clone(),
        sessions: vec![session],
        backlog: vec![replayed(usage(45_100, 3_200, 12_300))],
    };
    App::new(settings(unicode, true), attached, Instant::now())
}

fn row(app: &mut App, width: u16) -> String {
    let text = screen(app, width, 24);
    text.lines().last().unwrap().trim().to_owned()
}

fn ahead_behind() -> GitInfo {
    GitInfo {
        ahead: Some(2),
        behind: Some(1),
        ..git("main")
    }
}

#[test]
fn the_branch_follows_the_workspace() {
    let mut app = app_on(Some(ahead_behind()), true);
    assert_eq!(
        session_row(&mut app),
        "project · ~/ws/project · main ↑2 ↓1 · build · anthropic/sonnet · 1/1 · 12.3k/200k · in 45.1k out 3.2k"
    );
    let mut app = app_on(Some(git("main")), true);
    assert!(session_row(&mut app).starts_with("project · ~/ws/project · main · build"));
}

#[test]
fn an_operation_and_a_detached_head() {
    let rebase = GitInfo {
        operation: Some(GitOperation::Rebase),
        ..git("main")
    };
    let mut app = app_on(Some(rebase), true);
    assert!(
        session_row(&mut app).starts_with("project · ~/ws/project · main (rebase) · build"),
        "{}",
        session_row(&mut app)
    );
    let detached = GitInfo {
        detached: true,
        ..git("a1b2c3d")
    };
    let mut app = app_on(Some(detached), true);
    assert!(session_row(&mut app).starts_with("project · ~/ws/project · @a1b2c3d · build"));
}

#[test]
fn no_repository_no_part() {
    let mut app = app_on(None, true);
    assert_eq!(
        session_row(&mut app),
        "project · ~/ws/project · build · anthropic/sonnet · 1/1 · 12.3k/200k · in 45.1k out 3.2k"
    );
}

#[test]
fn ascii_symbols() {
    let mut app = app_on(Some(ahead_behind()), false);
    assert!(
        session_row(&mut app).starts_with("project - ~/ws/project - main ^2 v1 - build"),
        "{}",
        session_row(&mut app)
    );
}

#[test]
fn the_list_brings_a_new_branch() {
    let mut app = app_on(Some(git("main")), true);
    let mut session = info();
    session.git = Some(git("feature"));
    app.update(super::sessions::sessions_answer(vec![session]));
    assert!(session_row(&mut app).contains(" · feature · "));
}

#[test]
fn parts_are_left_out_in_order_on_a_narrow_terminal() {
    let mut app = app_on(Some(ahead_behind()), true);
    // The tokens first, then the workspace.
    assert_eq!(
        row(&mut app, 72),
        "project · main ↑2 ↓1 · build · anthropic/sonnet · 1/1 · 12.3k/200k"
    );
    // Then ahead and behind; the branch stays.
    assert_eq!(
        row(&mut app, 64),
        "project · main · build · anthropic/sonnet · 1/1 · 12.3k/200k"
    );
    // Then the agent, then the branch.
    assert_eq!(
        row(&mut app, 56),
        "project · main · anthropic/sonnet · 1/1 · 12.3k/200k"
    );
    assert_eq!(
        row(&mut app, 49),
        "project · anthropic/sonnet · 1/1 · 12.3k/200k"
    );
    // Then the rest is cut.
    assert_eq!(
        row(&mut app, 42),
        "project · anthropic/sonnet · 1/1 · 12.3…"
    );
}

#[test]
fn frame_session_row_with_git_120() {
    let rebase = GitInfo {
        operation: Some(GitOperation::Rebase),
        ..ahead_behind()
    };
    let mut app = app_on(Some(rebase), true);
    insta::assert_snapshot!(screen(&mut app, 120, 12));
}

#[test]
fn frame_session_row_with_git_60() {
    let mut app = app_on(Some(ahead_behind()), true);
    insta::assert_snapshot!(screen(&mut app, 60, 12));
}

#[test]
fn a_branch_name_with_an_escape_sequence_is_shown_without_it() {
    let mut app = app_on(Some(git("evil\x1b]0;title\x07\x1b[31mred")), true);
    let row = session_row(&mut app);
    assert!(row.contains(" · evilred · "), "{row}");
    assert!(!row.contains('\x1b'));
    let long = "a".repeat(50);
    let mut app = app_on(Some(git(&long)), true);
    let row = session_row(&mut app);
    assert!(row.contains(&format!(" · {}… · ", "a".repeat(31))), "{row}");
}

#[test]
fn the_branch_is_accent_and_an_operation_warning() {
    let rebase = GitInfo {
        operation: Some(GitOperation::Rebase),
        ..ahead_behind()
    };
    let app = app_on(Some(rebase), true);
    let line = crate::tui::view::info::line(&app, 200);
    let styles = &app.settings.look.styles;
    let style_of = |text: &str| {
        line.spans
            .iter()
            .find(|s| s.content == text)
            .map(|s| s.style)
            .unwrap()
    };
    assert_eq!(style_of("main"), styles.accent);
    assert_eq!(style_of("↑2 ↓1"), styles.dim);
    assert_eq!(style_of("(rebase)"), styles.warning);
    assert_eq!(style_of("~/ws/project"), styles.dim);
}

#[test]
fn the_status_box_has_a_git_section() {
    use super::status::{status_answer, status_of};

    let mut status = status_of(State::Idle);
    status.session.git = Some(GitInfo {
        operation: Some(GitOperation::Rebase),
        ..ahead_behind()
    });
    status.git = Some(crate::protocol::GitStatus {
        upstream: Some("origin/main".into()),
        read_at: Some(status.now - 4_000),
        reason: None,
    });
    let mut app = app_on(None, true);
    app.update(key(KeyCode::Char('/')));
    for c in "status".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    app.update(key(KeyCode::Enter));
    app.update(status_answer(status));
    insta::assert_snapshot!(screen(&mut app, 80, 30));
}
