//! Running `git` safely, for `codeagent commit` (`spec/commit.md`, "Git")
//! and for the git state of a session's workspace (RFC 0050): fixed
//! arguments, no shell, standard input closed, and options that keep the
//! repository's configuration from running programs.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::{Error, Result};
use crate::protocol::{GitInfo, GitOperation};

/// Options for every `git` call: no program from the repository's config
/// runs (`spec/commit.md`, "Git").
const SAFE: [&str; 6] = [
    "--no-pager",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.quotepath=false",
    "--literal-pathspecs",
];

/// The environment of every `git` call.
const ENV: [(&str, &str); 4] = [
    ("GIT_PAGER", "cat"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("LC_ALL", "C"),
];

/// What one call gave.
pub struct Out {
    pub ok: bool,
    pub text: String,
    pub error: String,
}

/// Runs `git -C dir ARGS` with the safe options, without a shell.
pub fn run(dir: &Path, args: &[&str]) -> Result<Out> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(SAFE)
        .args(args)
        .envs(ENV)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Error::Failed("git not found".into()),
            _ => Error::Failed(format!("git: {e}")),
        })?;
    Ok(Out {
        ok: output.status.success(),
        text: String::from_utf8_lossy(&output.stdout).into_owned(),
        error: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// The time limit of one read of the state.
pub const TIME_LIMIT: Duration = Duration::from_secs(2);

/// The most output one read of the state takes, over all its calls.
pub const OUTPUT_LIMIT: usize = 64 * 1024;

/// The `git` program a server runs for the state, and the time limit of
/// one read; another program in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub path: std::path::PathBuf,
    pub time_limit: Duration,
}

impl Default for Program {
    fn default() -> Self {
        Program {
            path: "git".into(),
            time_limit: TIME_LIMIT,
        }
    }
}

/// The longest branch name kept, in characters; the clients cut it to
/// their width.
const NAME_LIMIT: usize = 256;

/// Files whose presence names an operation in progress, checked in this
/// order.
const IN_PROGRESS: [(&str, GitOperation); 6] = [
    ("rebase-merge", GitOperation::Rebase),
    ("rebase-apply", GitOperation::Rebase),
    ("MERGE_HEAD", GitOperation::Merge),
    ("CHERRY_PICK_HEAD", GitOperation::CherryPick),
    ("REVERT_HEAD", GitOperation::Revert),
    ("BISECT_LOG", GitOperation::Bisect),
];

/// The git state of a workspace, with what only the status box shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRead {
    pub info: GitInfo,
    /// The upstream's short name: `origin/main`.
    pub upstream: Option<String>,
}

/// Why there is no git state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoState {
    NotRepository,
    NotFound,
    TimedOut,
    Failed(String),
}

impl NoState {
    /// As the status box shows it.
    pub fn reason(&self) -> String {
        match self {
            NoState::NotRepository => "not a repository".to_owned(),
            NoState::NotFound => "git not found".to_owned(),
            NoState::TimedOut => "timed out".to_owned(),
            NoState::Failed(why) => why.clone(),
        }
    }
}

/// Reads the git state of the repository that holds `dir`, without
/// looking at the work tree or the index, and without writing. `remove_env`
/// are the variables the session's children do not get (the provider
/// keys). At most [`TIME_LIMIT`] and [`OUTPUT_LIMIT`].
pub async fn state(dir: &Path, remove_env: &[String]) -> std::result::Result<GitRead, NoState> {
    state_with(Path::new("git"), TIME_LIMIT, dir, remove_env).await
}

/// [`state`] with another `git` program and time limit, for tests.
pub async fn state_with(
    program: &Path,
    time_limit: Duration,
    dir: &Path,
    remove_env: &[String],
) -> std::result::Result<GitRead, NoState> {
    let mut git = Git {
        program,
        dir,
        remove_env,
        budget: OUTPUT_LIMIT,
    };
    match tokio::time::timeout(time_limit, read(&mut git)).await {
        Ok(result) => result,
        Err(_) => Err(NoState::TimedOut),
    }
}

/// The calls of one read, and what is left of its output budget.
struct Git<'a> {
    program: &'a Path,
    dir: &'a Path,
    remove_env: &'a [String],
    budget: usize,
}

async fn read(git: &mut Git<'_>) -> std::result::Result<GitRead, NoState> {
    let dir = git.dir;
    // Whether this is a repository with a work tree, and the paths that
    // name an operation in progress.
    let mut args = vec!["rev-parse", "--show-toplevel"];
    for (name, _) in IN_PROGRESS {
        args.extend(["--git-path", name]);
    }
    let out = git.call(&args).await?;
    if !out.ok {
        return Err(NoState::NotRepository);
    }
    let mut lines = out.text.lines();
    if lines.next().is_none_or(str::is_empty) {
        return Err(NoState::NotRepository);
    }
    // The paths are relative to `dir` or absolute.
    let operation = lines
        .zip(IN_PROGRESS)
        .find(|(path, _)| dir.join(path).exists())
        .map(|(_, (_, operation))| operation);

    let head = git.call(&["symbolic-ref", "--quiet", "HEAD"]).await?;
    let branch_ref = head.ok.then(|| head.text.trim_end().to_owned());
    let Some(branch_ref) = branch_ref else {
        // A detached head: the short commit.
        let out = git.call(&["rev-parse", "--short", "HEAD"]).await?;
        if !out.ok {
            return Err(NoState::Failed(failed("rev-parse", &out)));
        }
        return Ok(GitRead {
            info: GitInfo {
                branch: clean(out.text.trim()),
                detached: true,
                ahead: None,
                behind: None,
                operation,
            },
            upstream: None,
        });
    };
    let branch = clean(
        branch_ref
            .strip_prefix("refs/heads/")
            .unwrap_or(branch_ref.as_str()),
    );
    // The upstream and how far the branch is from it, as last fetched;
    // nothing without one, and before the first commit.
    let format = "--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)";
    let out = git.call(&["for-each-ref", format, &branch_ref]).await?;
    if !out.ok {
        return Err(NoState::Failed(failed("for-each-ref", &out)));
    }
    let (upstream, ahead, behind) = out
        .text
        .lines()
        .find_map(|line| tracking(line, &branch_ref))
        .unwrap_or_default();
    Ok(GitRead {
        info: GitInfo {
            branch,
            detached: false,
            ahead,
            behind,
            operation,
        },
        upstream,
    })
}

impl Git<'_> {
    /// One call, within what is left of the output budget.
    async fn call(&mut self, args: &[&str]) -> std::result::Result<Out, NoState> {
        let mut command = tokio::process::Command::new(self.program);
        command
            .arg("-C")
            .arg(self.dir)
            .args(SAFE)
            .args(args)
            .envs(ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for name in self.remove_env {
            command.env_remove(name);
        }
        let mut child = command.spawn().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => NoState::NotFound,
            _ => NoState::Failed(format!("git: {e}")),
        })?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(NoState::Failed("git: no output".to_owned()));
        };
        let limit = self.budget;
        let (text, error) = tokio::join!(take(stdout, limit), take(stderr, limit));
        let (text, error) = (text?, error?);
        let used = text.len() + error.len();
        if used > limit {
            return Err(NoState::Failed("git: too much output".to_owned()));
        }
        self.budget = limit - used;
        let status = child
            .wait()
            .await
            .map_err(|e| NoState::Failed(format!("git: {e}")))?;
        Ok(Out {
            ok: status.success(),
            text: String::from_utf8_lossy(&text).into_owned(),
            error: String::from_utf8_lossy(&error).into_owned(),
        })
    }
}

/// Up to `limit + 1` bytes of `reader`: one more than allowed says it was
/// too much.
async fn take(
    reader: impl AsyncRead + Unpin,
    limit: usize,
) -> std::result::Result<Vec<u8>, NoState> {
    let mut bytes = Vec::new();
    let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    reader
        .take(most)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| NoState::Failed(format!("git: {e}")))?;
    Ok(bytes)
}

fn failed(what: &str, out: &Out) -> String {
    let error = out.error.lines().next().unwrap_or("").trim();
    if error.is_empty() {
        format!("git {what} failed")
    } else {
        format!("git {what}: {}", clean(error))
    }
}

/// A line of `for-each-ref`: the ref, its upstream's short name and
/// `ahead 2, behind 1`; `None` for another ref.
fn tracking(line: &str, branch_ref: &str) -> Option<(Option<String>, Option<u32>, Option<u32>)> {
    let mut fields = line.split('\0');
    if fields.next()? != branch_ref {
        return None;
    }
    let upstream = fields.next().unwrap_or("");
    if upstream.is_empty() {
        return Some((None, None, None));
    }
    let mut ahead = None;
    let mut behind = None;
    for part in fields.next().unwrap_or("").split(',') {
        let mut words = part.split_whitespace();
        let (Some(word), Some(count)) = (words.next(), words.next()) else {
            continue;
        };
        let count = count.parse().ok();
        match word {
            "ahead" => ahead = count,
            "behind" => behind = count,
            _ => {}
        }
    }
    Some((Some(clean(upstream)), ahead, behind))
}

/// A name from the repository, safe for a terminal: without escape
/// sequences and control characters (newlines and tabs too), and at most
/// [`NAME_LIMIT`] characters.
pub fn clean(name: &str) -> String {
    crate::text::safe::terminal(name)
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_LIMIT)
        .collect()
}

#[cfg(test)]
mod tests;
