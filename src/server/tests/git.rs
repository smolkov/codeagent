//! The git state of a session's workspace (RFC 0050): read after start and
//! after a command, turned off by the setting.

use std::process::Command;

use super::*;
use crate::protocol::GitInfo;

/// Runs `git` in `dir`, which must succeed.
fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository on `main` with one commit in `dir`.
fn repository(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
    fs::write(dir.join("a"), "a\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "one"]);
}

fn command_call(id: &str, command: &str) -> Step {
    Step::Events(vec![
        Ok(Event::ToolCallStart {
            id: id.into(),
            name: "run_command".into(),
        }),
        Ok(Event::ToolCallEnd {
            id: id.into(),
            arguments: json!({"command": command}),
            signature: None,
        }),
        Ok(Event::Done {
            stop_reason: StopReason::ToolUse,
        }),
    ])
}

/// The status of session `s` once `done` says it is there.
async fn status_until(
    client: &mut Client,
    done: impl Fn(&crate::protocol::SessionStatus) -> bool,
) -> crate::protocol::SessionStatus {
    let deadline = Instant::now() + WAIT;
    loop {
        let status = session_status(client, "s").await;
        if done(&status) {
            return status;
        }
        assert!(Instant::now() < deadline, "timed out; last {status:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn branch(status: &crate::protocol::SessionStatus) -> Option<&str> {
    status.session.git.as_ref().map(|g| g.branch.as_str())
}

#[tokio::test]
async fn the_state_after_start_and_after_a_command() {
    let script = Script::new(vec![
        command_call("c1", "git switch -q -c feature"),
        say("switched"),
    ]);
    let fx = Fixture::start(vec![script]).await;
    repository(&fx.ws);
    let mut c = fx.client("tui", true).await;
    let mut poll = fx.client("poll", false).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    attach(&mut c, "s").await;

    let status = status_until(&mut poll, |s| branch(s).is_some()).await;
    assert_eq!(
        status.session.git,
        Some(GitInfo {
            branch: "main".into(),
            detached: false,
            ahead: None,
            behind: None,
            operation: None,
        })
    );
    let git = status.git.unwrap();
    assert_eq!(git.upstream, None);
    assert_eq!(git.reason, None);
    assert!(git.read_at.is_some());

    // The model switches the branch; the state follows the command.
    send(&mut c, "s", "make a branch").await;
    let q = question(&mut c).await;
    answer(&mut c, "s", &q.id, Answer::Allow).await.unwrap();
    assert_eq!(turn_end(&mut c).await, EndReason::Done);
    status_until(&mut poll, |s| branch(s) == Some("feature")).await;

    // The list has it too.
    let list = match poll.request(Request::List).await.unwrap() {
        Payload::Sessions { sessions } => sessions,
        other => panic!("{other:?}"),
    };
    assert_eq!(list[0].git.as_ref().unwrap().branch, "feature");
    fx.stop().await;
}

#[tokio::test]
async fn outside_a_repository_there_is_no_state() {
    let fx = Fixture::start(Vec::new()).await;
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    let status = status_until(&mut c, |s| {
        s.git.as_ref().is_some_and(|g| g.reason.is_some())
    })
    .await;
    assert_eq!(status.session.git, None);
    assert_eq!(
        status.git.unwrap().reason.as_deref(),
        Some("not a repository")
    );
    fx.stop().await;
}

#[tokio::test]
async fn a_project_file_turns_it_off() {
    let fx = Fixture::start(Vec::new()).await;
    repository(&fx.ws);
    fs::create_dir_all(fx.ws.join(".codeagent")).unwrap();
    fs::write(fx.ws.join(".codeagent/config.toml"), "[tui]\ngit = false\n").unwrap();
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    let status = status_until(&mut c, |s| {
        s.git.as_ref().is_some_and(|g| g.reason.is_some())
    })
    .await;
    assert_eq!(status.session.git, None);
    assert_eq!(status.git.unwrap().reason.as_deref(), Some("turned off"));
    fx.stop().await;
}

#[tokio::test]
async fn a_saved_session_has_none() {
    let fx = Fixture::start(Vec::new()).await;
    repository(&fx.ws);
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    status_until(&mut c, |s| branch(s).is_some()).await;
    let mut fx = fx;
    fx.restart().await;
    let mut c = fx.client("tui", true).await;
    let status = session_status(&mut c, "s").await;
    assert_eq!(status.session.state, crate::events::State::Saved);
    assert_eq!(status.session.git, None);
    assert_eq!(status.git, None);
    fx.stop().await;
}
