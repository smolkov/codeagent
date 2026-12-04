//! The git state of a session's workspace (RFC 0050): read on a task of
//! its own, never in the actor, after the triggers of the RFC; at most one
//! read at a time and one every [`MIN_GAP`], and none after
//! [`TIMEOUTS`] timeouts in a row until the next turn ends.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::git::{GitRead, NoState};
use crate::protocol::{GitInfo, GitStatus};

/// The shortest time between the starts of two reads.
pub const MIN_GAP: Duration = Duration::from_secs(2);

/// How often the state is read while a client is attached.
pub const REFRESH: Duration = Duration::from_secs(10);

/// Timeouts in a row after which reading stops until the turn ends.
const TIMEOUTS: u8 = 3;

/// The tools after which the state is read again: they may change files,
/// a command may also commit or switch branches.
const CHANGING: [&str; 6] = [
    "edit_file",
    "write_file",
    "move_file",
    "delete_file",
    "generate_image",
    "run_command",
];

/// What the setting of the workspace says, read when the session starts
/// and when a turn ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSettings {
    /// `[tui] git`.
    pub enabled: bool,
    /// The variables the session's children do not get.
    pub remove_env: Vec<String>,
}

/// Gives the settings now; `None` when the configuration cannot be read.
pub type SettingsFn = Arc<dyn Fn() -> Option<GitSettings> + Send + Sync>;

/// Where and with what the state is read.
#[derive(Clone)]
pub struct GitSource {
    /// The workspace.
    pub dir: PathBuf,
    /// The `git` program and the time limit of a read.
    pub program: crate::git::Program,
    pub settings: SettingsFn,
}

/// The result of one read.
pub struct Done {
    /// The settings, when they were read again.
    settings: Option<GitSettings>,
    /// `None` when reading is turned off or the settings are unknown.
    result: Option<Result<GitRead, NoState>>,
}

/// Whether a final tool call may have changed the repository.
pub fn changes(name: &str, state: crate::events::CallState) -> bool {
    use crate::events::CallState;
    matches!(
        state,
        CallState::Done | CallState::Error | CallState::Cancelled
    ) && CHANGING.contains(&name)
}

/// The git state of one session and when to read it again.
pub struct GitWatch {
    source: Option<Arc<GitSource>>,
    name: String,
    tx: mpsc::UnboundedSender<Done>,
    /// `None` until first read.
    settings: Option<GitSettings>,
    read: Option<GitRead>,
    /// Why there is no state.
    reason: Option<String>,
    /// When it was last read, in milliseconds since 1970.
    read_at: Option<u64>,
    running: bool,
    /// A trigger is waiting for the running read or the gap.
    pending: bool,
    /// The waiting trigger reads the settings again.
    recheck: bool,
    started: Option<Instant>,
    finished: Option<Instant>,
    timeouts: u8,
    /// Stopped after timeouts, until the turn ends.
    paused: bool,
    /// The reason last written to the server's log.
    logged: Option<String>,
    /// [`MIN_GAP`]; shorter in tests.
    gap: Duration,
}

impl GitWatch {
    /// A watch for `source`; `None` never reads. The results come on the
    /// receiver and go to [`GitWatch::done`].
    pub fn new(source: Option<GitSource>, name: &str) -> (GitWatch, mpsc::UnboundedReceiver<Done>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let watch = GitWatch {
            source: source.map(Arc::new),
            name: name.to_owned(),
            tx,
            settings: None,
            read: None,
            reason: None,
            read_at: None,
            running: false,
            pending: false,
            recheck: false,
            started: None,
            finished: None,
            timeouts: 0,
            paused: false,
            logged: None,
            gap: MIN_GAP,
        };
        (watch, rx)
    }

    /// The state for `SessionInfo`.
    pub fn info(&self) -> Option<GitInfo> {
        self.read.as_ref().map(|read| read.info.clone())
    }

    /// The state for the status box.
    pub fn status(&self) -> Option<GitStatus> {
        self.source.as_ref()?;
        Some(GitStatus {
            upstream: self.read.as_ref().and_then(|r| r.upstream.clone()),
            read_at: self.read_at,
            reason: self.reason.clone(),
        })
    }

    /// Asks for a read; `recheck` reads the settings again first.
    pub fn trigger(&mut self, recheck: bool) {
        if self.source.is_none() || self.paused {
            return;
        }
        self.pending = true;
        self.recheck |= recheck;
        self.start();
    }

    /// The end of a turn: reading starts again after timeouts, with the
    /// settings read again.
    pub fn turn_ended(&mut self) {
        self.paused = false;
        self.timeouts = 0;
        self.trigger(true);
    }

    /// When [`GitWatch::timer`] has something to do; `None` for never.
    /// `attached` says whether a client is attached.
    pub fn deadline(&self, attached: bool) -> Option<Instant> {
        if self.source.is_none() || self.running || self.paused {
            return None;
        }
        if self.pending {
            return Some(self.started.map_or_else(Instant::now, |s| s + self.gap));
        }
        let enabled = self.settings.as_ref().is_some_and(|s| s.enabled);
        if attached && enabled {
            return Some(self.finished.map_or_else(Instant::now, |f| f + REFRESH));
        }
        None
    }

    /// The deadline came: a waiting read starts, or the refresh.
    pub fn timer(&mut self) {
        if self.pending {
            self.start();
        } else {
            self.trigger(false);
        }
    }

    /// Starts the waiting read, unless one runs or the gap is not over.
    fn start(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        if !self.pending || self.running {
            return;
        }
        if let Some(started) = self.started
            && started.elapsed() < self.gap
        {
            return;
        }
        let recheck = self.recheck || self.settings.is_none();
        let settings = self.settings.clone();
        self.pending = false;
        self.recheck = false;
        self.running = true;
        self.started = Some(Instant::now());
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let fresh = if recheck {
                let read = source.settings.clone();
                tokio::task::spawn_blocking(move || read())
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            let result = match fresh.as_ref().or(settings.as_ref()) {
                Some(s) if s.enabled => Some(
                    crate::git::state_with(
                        &source.program.path,
                        source.program.time_limit,
                        &source.dir,
                        &s.remove_env,
                    )
                    .await,
                ),
                _ => None,
            };
            let _ = tx.send(Done {
                settings: fresh,
                result,
            });
        });
    }

    /// A read ended.
    pub fn done(&mut self, done: Done) {
        self.running = false;
        self.finished = Some(Instant::now());
        self.read_at = Some(crate::clock::now_ms());
        if let Some(settings) = done.settings {
            self.settings = Some(settings);
        }
        match done.result {
            Some(Ok(read)) => {
                self.timeouts = 0;
                self.read = Some(read);
                self.reason = None;
            }
            Some(Err(no)) => {
                self.read = None;
                if no == NoState::TimedOut {
                    self.timeouts = self.timeouts.saturating_add(1);
                    if self.timeouts >= TIMEOUTS {
                        self.paused = true;
                        self.pending = false;
                        tracing::warn!(
                            session = %self.name,
                            "git: {TIMEOUTS} timeouts in a row; not read again until the turn ends"
                        );
                    }
                } else {
                    self.timeouts = 0;
                }
                self.set_reason(no.reason());
            }
            None => {
                self.read = None;
                let reason = match &self.settings {
                    Some(s) if !s.enabled => "turned off",
                    _ => "the configuration cannot be read",
                };
                self.set_reason(reason.to_owned());
            }
        }
        self.start();
    }

    /// Sets why there is no state; the server's log says it once, and again
    /// when it changes.
    fn set_reason(&mut self, reason: String) {
        if self.logged.as_ref() != Some(&reason) {
            tracing::info!(session = %self.name, "no git state: {reason}");
            self.logged = Some(reason.clone());
        }
        self.reason = Some(reason);
    }
}

/// Waits until `deadline`; never without one.
pub async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests;
