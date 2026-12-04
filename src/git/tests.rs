//! The git state against real repositories in temporary directories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;

struct TestRepo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

/// Runs `git` in `root`; `ok` says whether it must succeed.
fn git_in(root: &Path, args: &[&str], ok: bool) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_EDITOR", "true")
        .output()
        .unwrap();
    if ok {
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl TestRepo {
    fn new() -> TestRepo {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&root).unwrap();
        let repo = TestRepo { _tmp: tmp, root };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        git_in(&self.root, args, true);
    }

    /// A call that is expected to stop at a conflict.
    fn git_failing(&self, args: &[&str]) {
        git_in(&self.root, args, false);
    }

    fn commit(&self, file: &str, text: &str) {
        fs::write(self.root.join(file), text).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", text]);
    }

    async fn state(&self) -> std::result::Result<GitRead, NoState> {
        state(&self.root, &[]).await
    }

    /// Two branches whose last commits change the same line of `f`.
    fn conflict(&self) {
        self.commit("f", "base");
        self.git(&["switch", "-q", "-c", "other"]);
        self.commit("f", "other");
        self.git(&["switch", "-q", "main"]);
        self.commit("f", "main");
    }
}

fn info(branch: &str) -> GitInfo {
    GitInfo {
        branch: branch.to_owned(),
        detached: false,
        ahead: None,
        behind: None,
        operation: None,
    }
}

#[tokio::test]
async fn not_a_repository() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(state(tmp.path(), &[]).await, Err(NoState::NotRepository));
}

#[tokio::test]
async fn before_the_first_commit() {
    let repo = TestRepo::new();
    let read = repo.state().await.unwrap();
    assert_eq!(read.info, info("main"));
    assert_eq!(read.upstream, None);
}

#[tokio::test]
async fn branch_without_upstream() {
    let repo = TestRepo::new();
    repo.commit("a", "one");
    repo.git(&["switch", "-q", "-c", "feature/x"]);
    let read = repo.state().await.unwrap();
    assert_eq!(read.info, info("feature/x"));
    assert_eq!(read.upstream, None);
}

#[tokio::test]
async fn ahead_and_behind_a_local_upstream() {
    let repo = TestRepo::new();
    repo.commit("a", "one");
    repo.git(&["branch", "work"]);
    repo.commit("a", "two");
    repo.git(&["switch", "-q", "work"]);
    repo.git(&["branch", "-q", "--set-upstream-to=main"]);
    // In step: only the name.
    let read = repo.state().await.unwrap();
    assert_eq!(read.upstream.as_deref(), Some("main"));
    assert_eq!((read.info.ahead, read.info.behind), (None, Some(1)));
    repo.commit("b", "three");
    repo.commit("b", "four");
    let read = repo.state().await.unwrap();
    assert_eq!(
        read.info,
        GitInfo {
            ahead: Some(2),
            behind: Some(1),
            ..info("work")
        }
    );
}

#[tokio::test]
async fn in_step_with_its_upstream() {
    let repo = TestRepo::new();
    repo.commit("a", "one");
    repo.git(&["branch", "work"]);
    repo.git(&["switch", "-q", "work"]);
    repo.git(&["branch", "-q", "--set-upstream-to=main"]);
    let read = repo.state().await.unwrap();
    assert_eq!(read.info, info("work"));
    assert_eq!(read.upstream.as_deref(), Some("main"));
}

#[tokio::test]
async fn detached_head() {
    let repo = TestRepo::new();
    repo.commit("a", "one");
    repo.git(&["switch", "-q", "--detach"]);
    let read = repo.state().await.unwrap();
    assert!(read.info.detached);
    assert!(read.info.branch.len() >= 7, "{:?}", read.info.branch);
    assert!(read.info.branch.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(read.upstream, None);
}

#[tokio::test]
async fn merge_in_progress() {
    let repo = TestRepo::new();
    repo.conflict();
    repo.git_failing(&["merge", "-q", "other"]);
    let read = repo.state().await.unwrap();
    assert_eq!(read.info.operation, Some(GitOperation::Merge));
    assert_eq!(read.info.branch, "main");
}

#[tokio::test]
async fn rebase_in_progress() {
    let repo = TestRepo::new();
    repo.conflict();
    repo.git_failing(&["rebase", "-q", "other"]);
    let read = repo.state().await.unwrap();
    assert_eq!(read.info.operation, Some(GitOperation::Rebase));
}

#[tokio::test]
async fn cherry_pick_in_progress() {
    let repo = TestRepo::new();
    repo.conflict();
    repo.git_failing(&["cherry-pick", "other"]);
    let read = repo.state().await.unwrap();
    assert_eq!(read.info.operation, Some(GitOperation::CherryPick));
}

#[tokio::test]
async fn a_subdirectory_is_the_repository() {
    let repo = TestRepo::new();
    repo.commit("a", "one");
    let sub = repo.root.join("src/deep");
    fs::create_dir_all(&sub).unwrap();
    let read = state(&sub, &[]).await.unwrap();
    assert_eq!(read.info, info("main"));
    // An operation in progress is found from below the root too.
    let repo = TestRepo::new();
    repo.conflict();
    repo.git_failing(&["merge", "-q", "other"]);
    let sub = repo.root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let read = state(&sub, &[]).await.unwrap();
    assert_eq!(read.info.operation, Some(GitOperation::Merge));
}

#[cfg(unix)]
#[tokio::test]
async fn the_repository_config_runs_no_program_and_the_index_stays() {
    use std::os::unix::fs::PermissionsExt;

    let repo = TestRepo::new();
    repo.commit("a", "one");
    let marker = repo.root.join("../ran");
    let script = repo.root.join("../monitor.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    repo.git(&["config", "core.fsmonitor", script.to_str().unwrap()]);
    let index = repo.root.join(".git/index");
    let before = (
        fs::read(&index).unwrap(),
        fs::metadata(&index).unwrap().modified().unwrap(),
    );
    // A changed file: a call that refreshed the index would write it.
    fs::write(repo.root.join("a"), "changed").unwrap();
    repo.state().await.unwrap();
    assert!(!marker.exists(), "the fsmonitor script ran");
    let after = (
        fs::read(&index).unwrap(),
        fs::metadata(&index).unwrap().modified().unwrap(),
    );
    assert_eq!(before, after, "the index was written");
}

#[cfg(unix)]
#[tokio::test]
async fn a_slow_git_times_out() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let stub = tmp.path().join("git");
    fs::write(&stub, "#!/bin/sh\nsleep 5\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let started = std::time::Instant::now();
    let result = state_with(&stub, Duration::from_millis(200), tmp.path(), &[]).await;
    assert_eq!(result, Err(NoState::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[tokio::test]
async fn too_much_output_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let stub = tmp.path().join("git");
    fs::write(&stub, "#!/bin/sh\nhead -c 70000 /dev/zero\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    let result = state_with(&stub, TIME_LIMIT, tmp.path(), &[]).await;
    assert_eq!(
        result,
        Err(NoState::Failed("git: too much output".to_owned()))
    );
}

#[tokio::test]
async fn a_missing_git() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("no-git");
    let result = state_with(&missing, TIME_LIMIT, tmp.path(), &[]).await;
    assert_eq!(result, Err(NoState::NotFound));
    assert_eq!(NoState::NotFound.reason(), "git not found");
}

#[test]
fn names_are_cleaned() {
    assert_eq!(clean("main"), "main");
    assert_eq!(clean("a\x1b[31mred\x1b[0m\nb\tc"), "aredbc");
    assert_eq!(clean(&"x".repeat(1000)).len(), NAME_LIMIT);
}

#[test]
fn tracking_lines() {
    let line = "refs/heads/work\0origin/work\0ahead 2, behind 1";
    assert_eq!(
        tracking(line, "refs/heads/work"),
        Some((Some("origin/work".to_owned()), Some(2), Some(1)))
    );
    assert_eq!(
        tracking("refs/heads/work\0origin/work\0gone", "refs/heads/work"),
        Some((Some("origin/work".to_owned()), None, None))
    );
    assert_eq!(
        tracking("refs/heads/work\0\0", "refs/heads/work"),
        Some((None, None, None))
    );
    assert_eq!(
        tracking("refs/heads/work/sub\0x\0", "refs/heads/work"),
        None
    );
}
