//! Background commands of a session (see `spec/tools-run.md`, "Background
//! commands" and "command_output"; RFC 0046): `run_command` with
//! `background`, read and stopped with `command_output`.
//!
//! The registry belongs to the session: it lives in [`Env`](super::Env)
//! and ends its commands when the session ends ([`Jobs::stop_all`]), or,
//! if it is only dropped, with `SIGKILL`.

use std::collections::VecDeque;
use std::os::unix::process::ExitStatusExt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nix::sys::signal::Signal;
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::sync::Notify;
use tokio::time::{Instant, sleep_until, timeout_at};
use tokio_util::sync::CancellationToken;

use super::clean;
use super::output::{ToolOutput, cut_for_model, group};
use super::run_command::{AFTER_EXIT, KILL_AFTER, Started, signal, stop};

/// Commands running at once in one session.
pub const MAX_RUNNING: usize = 4;
/// Commands kept, running or ended; the oldest ended one goes first.
const MAX_KEPT: usize = 16;
/// Output kept of each command, from its end.
const KEPT_BYTES: usize = 1 << 20;
/// What `run_command` waits for before it returns.
const FIRST_WAIT: Duration = Duration::from_secs(2);
/// After new output, a little more is waited for, so a read does not
/// return one piece of a line.
const SETTLE: Duration = Duration::from_millis(200);
pub const MAX_WAIT_S: u64 = 60;

/// How a background command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "end", content = "value")]
pub enum End {
    Exit(i32),
    Signal(i32),
    /// Without an exit code or signal.
    Unknown,
}

impl End {
    fn text(self) -> String {
        match self {
            End::Exit(code) => format!("exit code {code}"),
            End::Signal(sig) => format!("killed by signal {sig}"),
            End::Unknown => "ended without an exit code".to_owned(),
        }
    }

    fn failed(self) -> bool {
        self != End::Exit(0)
    }
}

/// One background command, as `session_status` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobInfo {
    pub id: String,
    pub command: String,
    /// Milliseconds since 1970.
    pub started: u64,
    /// `None` while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<End>,
    /// Bytes of output so far.
    pub bytes: u64,
}

struct Job {
    id: String,
    command: String,
    started: u64,
    group_id: Option<Pid>,
    state: Mutex<State>,
    /// Woken on new output and at the end.
    changed: Notify,
    /// Asks the job's task to stop the command.
    stop: CancellationToken,
}

#[derive(Default)]
struct State {
    /// The last [`KEPT_BYTES`] of the output.
    kept: VecDeque<u8>,
    /// Bytes written in all.
    total: u64,
    /// Bytes up to which the model has read.
    read: u64,
    end: Option<End>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while the lock was held leaves the data as it was; it is
    // still the best there is.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Job {
    fn info(&self) -> JobInfo {
        let state = lock(&self.state);
        JobInfo {
            id: self.id.clone(),
            command: self.command.clone(),
            started: self.started,
            end: state.end,
            bytes: state.total,
        }
    }

    fn ended(&self) -> Option<End> {
        lock(&self.state).end
    }

    fn has_new(&self) -> bool {
        let state = lock(&self.state);
        state.total > state.read || state.end.is_some()
    }

    /// The output the model has not read yet, and how many bytes of it
    /// were dropped from the ring.
    fn take_new(&self) -> (Vec<u8>, u64) {
        let mut state = lock(&self.state);
        let oldest = state.total - state.kept.len() as u64;
        let from = state.read.max(oldest);
        let dropped = from - state.read;
        let skip = usize::try_from(from - oldest).unwrap_or(usize::MAX);
        let bytes: Vec<u8> = state.kept.iter().skip(skip).copied().collect();
        state.read = state.total;
        (bytes, dropped)
    }

    fn push(&self, bytes: &[u8]) {
        let mut state = lock(&self.state);
        state.total += bytes.len() as u64;
        state.kept.extend(bytes);
        let extra = state.kept.len().saturating_sub(KEPT_BYTES);
        state.kept.drain(..extra);
        drop(state);
        self.changed.notify_waiters();
    }

    fn finish(&self, end: End) {
        lock(&self.state).end = Some(end);
        self.changed.notify_waiters();
    }

    /// Waits until there is something new to read or `until`.
    async fn wait_new(&self, until: Instant, cancel: &CancellationToken) {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.has_new() {
                // A little more, so a line is not cut in two.
                if self.ended().is_none() {
                    let settle = (Instant::now() + SETTLE).min(until);
                    tokio::select! {
                        () = sleep_until(settle) => {}
                        () = cancel.cancelled() => {}
                    }
                }
                return;
            }
            tokio::select! {
                () = notified => {}
                () = sleep_until(until) => return,
                () = cancel.cancelled() => return,
            }
        }
    }

    /// Waits for the end, at most `until`.
    async fn wait_end(&self, until: Instant) {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.ended().is_some() {
                return;
            }
            tokio::select! {
                () = notified => {}
                () = sleep_until(until) => return,
            }
        }
    }
}

/// The background commands of one session.
#[derive(Default)]
pub struct Jobs {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// The number of the last command started.
    last: u32,
    jobs: Vec<Arc<Job>>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Jobs")
    }
}

impl Jobs {
    /// Numbers go on after the highest `bgN` a resumed session's log
    /// started, so an id in the history never names a newer command.
    pub fn continue_after(&self, last: u32) {
        let mut inner = lock(&self.inner);
        inner.last = inner.last.max(last);
    }

    pub fn infos(&self) -> Vec<JobInfo> {
        lock(&self.inner).jobs.iter().map(|j| j.info()).collect()
    }

    fn get(&self, id: &str) -> Option<Arc<Job>> {
        lock(&self.inner).jobs.iter().find(|j| j.id == id).cloned()
    }

    fn known(&self) -> String {
        let ids: Vec<String> = lock(&self.inner)
            .jobs
            .iter()
            .map(|j| j.id.clone())
            .collect();
        if ids.is_empty() {
            "none were started in this session".to_owned()
        } else {
            format!("this session has {}", ids.join(", "))
        }
    }

    /// An error when [`MAX_RUNNING`] commands run already; checked before
    /// a command is started.
    pub fn room(&self) -> Result<(), String> {
        let running: Vec<String> = lock(&self.inner)
            .jobs
            .iter()
            .filter(|j| j.ended().is_none())
            .map(|j| format!("{} ({})", j.id, j.command))
            .collect();
        if running.len() >= MAX_RUNNING {
            Err(format!(
                "{MAX_RUNNING} background commands run already: {}; stop one with command_output and stop = true",
                running.join(", ")
            ))
        } else {
            Ok(())
        }
    }

    /// Registers a started command and waits up to 2 s; cancelling the
    /// turn in that time stops it again.
    pub(super) async fn start(
        &self,
        command: &str,
        started: Started,
        cancel: CancellationToken,
    ) -> ToolOutput {
        let job = {
            let mut inner = lock(&self.inner);
            let running: Vec<String> = inner
                .jobs
                .iter()
                .filter(|j| j.ended().is_none())
                .map(|j| format!("{} ({})", j.id, j.command))
                .collect();
            if running.len() >= MAX_RUNNING {
                drop(inner);
                let mut started = started;
                signal(started.group_id, Signal::SIGKILL);
                let _ = started.child.start_kill();
                return ToolOutput::error(format!(
                    "{MAX_RUNNING} background commands run already: {}; stop one with command_output and stop = true",
                    running.join(", ")
                ));
            }
            inner.last += 1;
            let job = Arc::new(Job {
                id: format!("bg{}", inner.last),
                command: command.to_owned(),
                started: now_ms(),
                group_id: started.group_id,
                state: Mutex::new(State::default()),
                changed: Notify::new(),
                stop: CancellationToken::new(),
            });
            inner.jobs.push(job.clone());
            // Keep the newest; drop ended ones from the front.
            while inner.jobs.len() > MAX_KEPT {
                let Some(at) = inner.jobs.iter().position(|j| j.ended().is_some()) else {
                    break;
                };
                inner.jobs.remove(at);
            }
            job
        };
        tokio::spawn(watch(job.clone(), started));
        job.wait_end(Instant::now() + FIRST_WAIT).await;
        if cancel.is_cancelled() {
            job.stop.cancel();
            job.wait_end(Instant::now() + KILL_AFTER * 2).await;
        }
        let (bytes, _) = job.take_new();
        let text = clean_text(&bytes);
        let head = format!("started {}: {}", job.id, job.command);
        match job.ended() {
            Some(end) => {
                let out = join(&[&head, &text, &end.text()]);
                if end.failed() {
                    ToolOutput::error(out)
                } else {
                    ToolOutput::ok(out)
                }
            }
            None => ToolOutput::ok(join(&[
                &head,
                &text,
                &format!("running; read it with command_output id = {}", job.id),
            ])),
        }
    }

    /// `command_output`: the output since the last read and the state;
    /// with `stop`, the command is stopped first.
    pub async fn output(
        &self,
        id: &str,
        stop_it: bool,
        wait_s: u64,
        cancel: &CancellationToken,
    ) -> ToolOutput {
        let Some(job) = self.get(id) else {
            return ToolOutput::error(format!("no background command {id}: {}", self.known()));
        };
        if stop_it && job.ended().is_none() {
            job.stop.cancel();
            job.wait_end(Instant::now() + KILL_AFTER * 2).await;
        } else if wait_s > 0 {
            job.wait_new(Instant::now() + Duration::from_secs(wait_s), cancel)
                .await;
        }
        let (bytes, dropped) = job.take_new();
        let mut parts: Vec<String> = Vec::new();
        if dropped > 0 {
            parts.push(format!(
                "… {} bytes left out since the last read; only the last 1 MiB is kept",
                group(usize::try_from(dropped).unwrap_or(usize::MAX))
            ));
        }
        let text = clean_text(&bytes);
        parts.push(if text.is_empty() {
            "(no new output)".to_owned()
        } else {
            text
        });
        match job.ended() {
            Some(end) => {
                let state = if stop_it {
                    format!("stopped: {}", end.text())
                } else {
                    end.text()
                };
                parts.push(state);
                let out = parts.join("\n");
                if end.failed() && !stop_it {
                    ToolOutput::error(out)
                } else {
                    ToolOutput::ok(out)
                }
            }
            None => {
                parts.push("running".to_owned());
                ToolOutput::ok(parts.join("\n"))
            }
        }
    }

    /// Stops one command for the user (the status box); `false` when no
    /// running command has the id.
    pub async fn stop_one(&self, id: &str) -> bool {
        let Some(job) = self.get(id) else {
            return false;
        };
        if job.ended().is_some() {
            return false;
        }
        job.stop.cancel();
        job.wait_end(Instant::now() + KILL_AFTER * 2).await;
        true
    }

    /// Stops every running command (`SIGTERM`, then `SIGKILL`) and waits
    /// for them: when the session ends.
    pub async fn stop_all(&self) {
        let jobs: Vec<Arc<Job>> = lock(&self.inner).jobs.clone();
        for job in &jobs {
            job.stop.cancel();
        }
        let until = Instant::now() + KILL_AFTER * 2;
        for job in &jobs {
            job.wait_end(until).await;
        }
    }
}

impl Drop for Jobs {
    /// The session went without [`Jobs::stop_all`]: no command outlives
    /// it.
    fn drop(&mut self) {
        let inner = lock(&self.inner);
        for job in &inner.jobs {
            if job.ended().is_none() {
                signal(job.group_id, Signal::SIGKILL);
            }
            job.stop.cancel();
        }
    }
}

/// The task of one job: reads its output, waits for the shell, stops the
/// group when asked or when the shell has gone.
async fn watch(job: Arc<Job>, started: Started) {
    let Started {
        mut child,
        group_id,
        mut output,
    } = started;
    let mut buf = vec![0u8; 16 << 10];
    let mut eof = false;
    let mut status = None;
    let mut after_exit = Instant::now();
    let end = loop {
        if let (Some(s), true) = (status, eof) {
            break s;
        }
        tokio::select! {
            biased;
            () = job.stop.cancelled(), if status.is_none() => {
                stop(group_id, &mut child).await;
                break child.try_wait().ok().flatten().unwrap_or_default();
            }
            read = output.read(&mut buf), if !eof => match read {
                Ok(0) | Err(_) => eof = true,
                Ok(n) => job.push(buf.get(..n).unwrap_or(&[])),
            },
            waited = child.wait(), if status.is_none() => match waited {
                Ok(s) => {
                    status = Some(s);
                    after_exit = Instant::now() + AFTER_EXIT;
                }
                Err(_) => break std::process::ExitStatus::default(),
            },
            () = sleep_until(after_exit), if status.is_some() && !eof => {
                // Processes the shell left in its group: stopped, as after
                // a foreground command.
                signal(group_id, Signal::SIGKILL);
                break status.unwrap_or_default();
            }
        }
    };
    signal(group_id, Signal::SIGKILL);
    // What is left in the pipe, for a short time.
    let until = Instant::now() + Duration::from_millis(200);
    while let Ok(Ok(n)) = timeout_at(until, output.read(&mut buf)).await {
        if n == 0 {
            break;
        }
        job.push(buf.get(..n).unwrap_or(&[]));
    }
    let end = match (end.code(), end.signal()) {
        (Some(code), _) => End::Exit(code),
        (None, Some(sig)) => End::Signal(sig),
        (None, None) => End::Unknown,
    };
    job.finish(end);
}

/// Output as the model gets it (RFC 0028), without a trailing newline.
fn clean_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    cut_for_model(&clean::clean(&text))
        .trim_end_matches('\n')
        .to_owned()
}

fn join(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The highest `bgN` that a `run_command` result in `log` started.
pub fn last_started(log: &[crate::events::SessionEvent]) -> u32 {
    log.iter()
        .filter_map(|event| match event {
            crate::events::SessionEvent::ToolCall(call) if call.name == "run_command" => {
                call.result.as_ref()
            }
            _ => None,
        })
        .filter_map(|result| {
            let rest = result.text.strip_prefix("started bg")?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u32>().ok()
        })
        .max()
        .unwrap_or(0)
}

/// The tool that reads and stops background commands.
pub const OUTPUT_NAME: &str = "command_output";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputArgs {
    id: String,
    stop: Option<bool>,
    wait_s: Option<u64>,
}

/// The arguments of a `command_output` call: id, stop, seconds to wait.
pub fn output_args(arguments: &serde_json::Value) -> Result<(String, bool, u64), String> {
    let args: OutputArgs = serde_json::from_value(arguments.clone())
        .map_err(|e| format!("invalid arguments for {OUTPUT_NAME}: {e}"))?;
    let wait_s = args.wait_s.unwrap_or(0);
    if wait_s > MAX_WAIT_S {
        return Err(format!("wait_s must be 0–{MAX_WAIT_S}, not {wait_s}"));
    }
    Ok((
        args.id.trim().to_owned(),
        args.stop.unwrap_or(false),
        wait_s,
    ))
}

pub fn output_spec() -> crate::provider::ToolSpec {
    crate::provider::ToolSpec {
        name: OUTPUT_NAME.into(),
        description:
            "Read the output of a background command (run_command with background = true) \
                      since your last read, and whether it still runs; or stop it. With wait_s, \
                      wait up to that many seconds for new output or its end."
                .into(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "description": "The id run_command gave, e.g. bg1."},
                "stop": {"type": "boolean", "description": "Stop the command (SIGTERM, then SIGKILL after 2 s). Default false."},
                "wait_s": {"type": "integer", "minimum": 0, "maximum": MAX_WAIT_S, "description": "Seconds to wait for new output or the end. Default 0: return at once."}
            },
            "required": ["id"],
            "additionalProperties": false
        }),
    }
}
