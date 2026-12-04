//! The triggers, the gap, the time limit and the setting, with `git`
//! stubs that write down each call.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::*;

const WAIT: Duration = Duration::from_secs(10);

/// A directory with a stub `git` that appends its arguments to `calls`
/// and then runs `then`.
struct Stub {
    tmp: tempfile::TempDir,
}

impl Stub {
    fn new(then: &str) -> Stub {
        let tmp = tempfile::tempdir().unwrap();
        let calls = tmp.path().join("calls");
        let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\n{then}\n", calls.display());
        let path = tmp.path().join("git");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Stub { tmp }
    }

    /// Reads begun: each starts with `rev-parse --show-toplevel`.
    fn reads(&self) -> usize {
        fs::read_to_string(self.tmp.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("--show-toplevel"))
            .count()
    }

    fn watch(
        &self,
        enabled: bool,
        time_limit: Duration,
    ) -> (GitWatch, mpsc::UnboundedReceiver<Done>) {
        let settings: SettingsFn = Arc::new(move || {
            Some(GitSettings {
                enabled,
                remove_env: Vec::new(),
            })
        });
        let source = GitSource {
            dir: self.tmp.path().to_path_buf(),
            program: crate::git::Program {
                path: self.tmp.path().join("git"),
                time_limit,
            },
            settings,
        };
        let (mut watch, rx) = GitWatch::new(Some(source), "s");
        watch.gap = Duration::from_millis(200);
        (watch, rx)
    }
}

/// Waits for the running read and hands its result to the watch.
async fn finish(watch: &mut GitWatch, rx: &mut mpsc::UnboundedReceiver<Done>) {
    let done = tokio::time::timeout(WAIT, rx.recv())
        .await
        .unwrap()
        .unwrap();
    watch.done(done);
}

/// Waits for the deadline and lets the watch act on it.
async fn tick(watch: &mut GitWatch) {
    let deadline = watch.deadline(true).unwrap();
    tokio::time::sleep_until(deadline).await;
    watch.timer();
}

#[tokio::test]
async fn triggers_during_a_read_give_one_more_read() {
    let stub = Stub::new("sleep 0.2; exit 128");
    let (mut watch, mut rx) = stub.watch(true, Duration::from_secs(2));
    watch.trigger(true);
    watch.trigger(false);
    watch.trigger(false);
    watch.trigger(false);
    assert!(watch.running);
    finish(&mut watch, &mut rx).await;
    assert_eq!(stub.reads(), 1);
    assert_eq!(watch.reason.as_deref(), Some("not a repository"));
    // The three triggers waited for the first read (longer than the gap
    // here, so it starts at once): one read.
    assert!(watch.running);
    finish(&mut watch, &mut rx).await;
    assert_eq!(stub.reads(), 2);
    assert!(!watch.pending);
}

#[tokio::test]
async fn the_gap_holds_a_trigger_back() {
    let stub = Stub::new("exit 128");
    let (mut watch, mut rx) = stub.watch(true, Duration::from_secs(2));
    watch.trigger(true);
    finish(&mut watch, &mut rx).await;
    watch.trigger(false);
    assert!(!watch.running, "started within the gap");
    let deadline = watch.deadline(false).unwrap();
    assert!(deadline > Instant::now());
    tick(&mut watch).await;
    assert!(watch.running);
    finish(&mut watch, &mut rx).await;
    assert_eq!(stub.reads(), 2);
}

#[tokio::test]
async fn refreshed_only_while_a_client_is_attached() {
    let stub = Stub::new("exit 128");
    let (mut watch, mut rx) = stub.watch(true, Duration::from_secs(2));
    watch.trigger(true);
    finish(&mut watch, &mut rx).await;
    assert_eq!(watch.deadline(false), None);
    let refresh = watch.deadline(true).unwrap();
    assert!(refresh >= Instant::now() + REFRESH - Duration::from_secs(1));
}

#[tokio::test]
async fn timeouts_stop_reading_until_the_turn_ends() {
    let stub = Stub::new("sleep 5");
    let (mut watch, mut rx) = stub.watch(true, Duration::from_millis(100));
    watch.trigger(true);
    finish(&mut watch, &mut rx).await;
    assert_eq!(watch.reason.as_deref(), Some("timed out"));
    for _ in 1..TIMEOUTS {
        watch.trigger(false);
        tick(&mut watch).await;
        finish(&mut watch, &mut rx).await;
    }
    assert_eq!(stub.reads(), usize::from(TIMEOUTS));
    assert!(watch.paused);
    // Paused: neither a trigger nor the refresh reads.
    watch.trigger(false);
    assert!(!watch.running);
    assert_eq!(watch.deadline(true), None);
    // The end of the turn starts it again.
    tokio::time::sleep(watch.gap).await;
    watch.turn_ended();
    assert!(watch.running);
    finish(&mut watch, &mut rx).await;
    assert_eq!(stub.reads(), usize::from(TIMEOUTS) + 1);
}

#[tokio::test]
async fn turned_off_runs_no_git() {
    let stub = Stub::new("exit 128");
    let (mut watch, mut rx) = stub.watch(false, Duration::from_secs(2));
    watch.trigger(true);
    finish(&mut watch, &mut rx).await;
    assert_eq!(stub.reads(), 0);
    assert_eq!(watch.info(), None);
    assert_eq!(
        watch.status().unwrap().reason.as_deref(),
        Some("turned off")
    );
    // No refresh while turned off.
    assert_eq!(watch.deadline(true), None);
}

#[tokio::test]
async fn without_a_source_nothing_is_read() {
    let (mut watch, _rx) = GitWatch::new(None, "s");
    watch.trigger(true);
    watch.turn_ended();
    assert!(!watch.running);
    assert_eq!(watch.deadline(true), None);
    assert_eq!(watch.status(), None);
}

#[test]
fn which_calls_change_the_repository() {
    use crate::events::CallState;
    assert!(changes("run_command", CallState::Done));
    assert!(changes("edit_file", CallState::Error));
    assert!(changes("write_file", CallState::Cancelled));
    assert!(!changes("write_file", CallState::Denied));
    assert!(!changes("run_command", CallState::Running));
    assert!(!changes("read_file", CallState::Done));
}
