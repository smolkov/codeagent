//! Messages between clients and the server (see `spec/architecture.md`,
//! "Protocol"): one JSON object per line over the Unix socket. The first
//! message in each direction is `hello` with the protocol version.

mod stats;
#[cfg(test)]
mod tests;

pub use stats::{
    AnswerCounts, ClientInfo, DayTokens, DirInfo, GitStatus, GlobalStats, GlobalTotals, LimitsInfo,
    ModelStatus, ModelTotals, Range, RunningTurn, SessionCounts, SessionStatus, Stats, ToolCounts,
    TurnCounts,
};

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::events::{Answer, Question, SessionEvent, State};

/// The protocol version; a new message or event kind needs a new one.
pub const VERSION: u32 = 17;

/// The longest message accepted, in bytes.
pub const MAX_LINE: usize = 16 << 20;

/// What kind of program a client is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Tui,
    Chat,
    Cli,
    Bridge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHello {
    pub version: u32,
    pub kind: ClientKind,
    /// Shown as who answered a question: `tui pts/3`, `codeagent chat`.
    pub name: String,
    /// Whether it answers questions; clients that only watch get no
    /// choices.
    pub answers: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerHello {
    pub version: u32,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello(ClientHello),
    /// Gets exactly one `response` with the same id.
    Request {
        id: u64,
        request: Request,
    },
}

/// An image sent with a message: the number of its placeholder and the
/// bytes in base64. The server checks the type and size itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    pub number: u32,
    pub data: String,
}

impl Upload {
    pub fn of(numbered: &crate::image::Numbered) -> Upload {
        Upload {
            number: numbered.number,
            data: numbered.image.base64(),
        }
    }

    /// The image, checked; the error is for the user.
    pub fn image(&self) -> Result<crate::image::Numbered, String> {
        let bytes = crate::image::base64_decode(&self.data)
            .ok_or_else(|| format!("image #{}: not base64", self.number))?;
        let image = crate::image::Image::from_bytes(bytes)
            .map_err(|e| format!("image #{}: {e}", self.number))?;
        Ok(crate::image::Numbered {
            number: self.number,
            image,
        })
    }
}

/// Session commands. Sessions are named by their current name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    New {
        /// Absolute path of the workspace.
        workspace: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// `provider/model` or the short form; `None` for `default_model`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Skills to turn on (RFC 0023).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<String>,
        /// The agent (RFC 0036); `None` for `agents.default`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    List,
    Kill {
        session: String,
    },
    Rename {
        session: String,
        name: String,
    },
    /// Answered with the session's info, then its event log and live
    /// events.
    Attach {
        session: String,
    },
    Detach {
        session: String,
    },
    Send {
        session: String,
        text: String,
        /// Images of the message, for its `[Image #N]` placeholders
        /// (RFC 0034).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<Upload>,
    },
    SetModel {
        session: String,
        model: String,
    },
    Cancel {
        session: String,
    },
    /// The skills found for a workspace, and with `session` its active
    /// ones (RFC 0023).
    Skills {
        workspace: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    /// Sets a session's active skills: `names` is the whole list. Answered
    /// like `skills`.
    SetSkills {
        session: String,
        names: Vec<String>,
    },
    /// The agents found for a workspace, and with `session` its agent
    /// (RFC 0036).
    Agents {
        workspace: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    /// Sets a session's agent; a saved session is resumed. Answered like
    /// `agents`.
    SetAgent {
        session: String,
        name: String,
    },
    /// Makes an image with the session's image model and writes it to
    /// `path` in its workspace (`/image-gen`, RFC 0047): the user asked,
    /// so there is no question; the workspace boundary and the deny rules
    /// hold. Answered with `done`; the log gets a notice.
    GenerateImage {
        session: String,
        path: String,
        prompt: String,
    },
    /// Answers the open question; the response says whether it counted.
    Answer {
        session: String,
        question: String,
        answer: Answer,
    },
    /// Writes a session, running or saved, to one file.
    Export {
        session: String,
        /// Absolute path of the file.
        path: PathBuf,
    },
    /// Adds a saved session from a file written by `export`.
    Import {
        /// Absolute path of the file.
        path: PathBuf,
        /// Default: the name in the file, made unique.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Status,
    /// The full status of a session, running or saved, with its statistics;
    /// a saved session is not resumed.
    SessionStatus {
        session: String,
    },
    /// Statistics over the logs of all saved sessions.
    GlobalStats {
        range: Range,
        /// The client's time zone, in seconds east of UTC: it sets the days.
        #[serde(default)]
        offset: i64,
    },
    /// The models of the server's configuration. With `workspace`, the
    /// default is the one new sessions there get: its project file counts.
    Models {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace: Option<PathBuf>,
    },
    /// The language servers the server runs (RFC 0019).
    LspStatus,
    /// Stops a language server and starts it again; it forgets its crashes.
    LspRestart {
        name: String,
        /// Absolute path of its project root.
        root: PathBuf,
    },
    /// Stops a language server; it starts again when the model uses it.
    LspStop {
        name: String,
        root: PathBuf,
    },
    /// Stops a background command of a running session (RFC 0046).
    StopCommand {
        session: String,
        id: String,
    },
    /// Stops the server; running sessions stop and stay saved.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Hello(ServerHello),
    Response {
        id: u64,
        result: Outcome,
    },
    /// An event of an attached session.
    Event {
        /// The session's id (names can change).
        session: u64,
        /// Part of the log sent on attach, not a live event.
        #[serde(default, skip_serializing_if = "is_false")]
        replay: bool,
        event: SessionEvent,
    },
    Notice {
        notice: Notice,
    },
    /// The connection cannot go on, e.g. a version mismatch.
    Error {
        message: String,
    },
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(Payload),
    Error(ErrorReply),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorReply {
    pub message: String,
    /// The request itself was wrong (unknown model, bad name): exit `2`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub usage: bool,
}

impl ErrorReply {
    pub fn failed(message: impl Into<String>) -> ErrorReply {
        ErrorReply {
            message: message.into(),
            usage: false,
        }
    }

    pub fn usage(message: impl Into<String>) -> ErrorReply {
        ErrorReply {
            message: message.into(),
            usage: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Payload {
    Done,
    Session {
        session: Box<SessionInfo>,
    },
    Sessions {
        sessions: Vec<SessionInfo>,
    },
    /// After `import`: the session, and what of the file was left out: its
    /// session rules (RFC 0035), the names of its active skills and the
    /// number of its queued messages (RFC 0048).
    Imported {
        session: Box<SessionInfo>,
        dropped_rules: Vec<String>,
        #[serde(default)]
        dropped_skills: Vec<String>,
        #[serde(default)]
        dropped_queued: usize,
        /// `allow` rules and tool defaults of its agent left out (RFC 0036).
        #[serde(default)]
        dropped_agent_rules: usize,
    },
    Status(Status),
    SessionStatus {
        status: Box<SessionStatus>,
    },
    GlobalStats {
        stats: Box<GlobalStats>,
    },
    /// The language servers, after `lsp_status`, `lsp_restart`, `lsp_stop`.
    Lsp {
        servers: Vec<LspServerInfo>,
    },
    /// After `skills` and `set_skills`.
    Skills(Box<SkillsInfo>),
    /// After `agents` and `set_agent` (RFC 0036).
    Agents(Box<AgentsInfo>),
    Models {
        models: Vec<ModelInfo>,
        /// The user config file the server reads.
        config: PathBuf,
        /// What sets the default: the user file, the project file of the
        /// workspace asked about, or `CODEAGENT_MODEL`.
        #[serde(default)]
        default_from: DefaultFrom,
    },
}

/// Where the default model comes from; see `config::DefaultFrom`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultFrom {
    #[default]
    User,
    Project,
    Env,
}

impl From<crate::config::DefaultFrom> for DefaultFrom {
    fn from(from: crate::config::DefaultFrom) -> DefaultFrom {
        match from {
            crate::config::DefaultFrom::User => DefaultFrom::User,
            crate::config::DefaultFrom::Project => DefaultFrom::Project,
            crate::config::DefaultFrom::Env => DefaultFrom::Env,
        }
    }
}

/// A language server as `/lsp` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerInfo {
    pub name: String,
    /// Absolute.
    pub root: PathBuf,
    /// `starting`, `indexing`, `ready`, `stopped`, `failed`.
    pub state: String,
    /// While indexing, the last percentage the server gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u32>,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The sessions that used it, by name.
    pub sessions: Vec<String>,
    /// The last lines of its standard error, oldest first.
    pub stderr: Vec<String>,
}

impl LspServerInfo {
    /// `ready`, `indexing 42 %`, `failed: no Cargo.toml`.
    pub fn state_text(&self) -> String {
        match (self.state.as_str(), self.percent, &self.reason) {
            ("indexing", Some(p), _) => format!("indexing {p} %"),
            ("failed", _, Some(reason)) => format!("failed: {reason}"),
            (state, ..) => state.to_owned(),
        }
    }
}

/// The skills of a workspace, and of a session (RFC 0023).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillsInfo {
    /// In order of priority.
    pub skills: Vec<SkillInfo>,
    /// The directories searched, in order of priority.
    pub dirs: Vec<PathBuf>,
    /// Skipped files, directories that cannot be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The session's active skills, in the order turned on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<ActiveSkill>,
    /// The server's home directory, to show paths as `~/…`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
}

/// The agents found for a workspace (RFC 0036).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentsInfo {
    /// In order of priority, the shadowed ones too.
    pub agents: Vec<AgentInfo>,
    /// The directories searched, in order of priority.
    pub dirs: Vec<PathBuf>,
    /// Skipped files and keys left out, one line each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The session's agent, when a session was named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<CurrentAgent>,
    /// The server's home directory, to show paths as `~/…`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
}

/// An agent found, or built in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub name: String,
    pub description: String,
    pub mode: crate::agents::Mode,
    pub source: crate::agents::Source,
    /// `None` when built in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// `provider/model`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Tools not offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// Tool defaults and rules as text: `run_command = ask`,
    /// `deny edit(**)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub widens: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub replaces_builtin: bool,
    /// Where the agent of the same name that wins is, or `built-in`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadowed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The agent of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentAgent {
    pub name: String,
    pub source: crate::agents::Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// Its file has other instructions or rules now than the session uses.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_on_disk: bool,
    /// Not found any more under its name where it was.
    #[serde(default, skip_serializing_if = "is_false")]
    pub missing: bool,
}

impl AgentsInfo {
    /// The round of `Shift-Tab`, as `Found::round` makes it: the built-in
    /// agents first, then the found ones; not shadowed, not subagents, not
    /// hidden.
    pub fn round(&self) -> Vec<&str> {
        let listed = |a: &&AgentInfo| {
            a.shadowed_by.is_none() && a.mode != crate::agents::Mode::Subagent && !a.hidden
        };
        let builtin = |a: &&AgentInfo| a.source == crate::agents::Source::BuiltIn;
        let first = self.agents.iter().filter(listed).filter(builtin);
        let rest = self.agents.iter().filter(listed).filter(|a| !builtin(a));
        first.chain(rest).map(|a| a.name.as_str()).collect()
    }

    /// The agent after `current` in [`AgentsInfo::round`], round the end;
    /// the first one when `current` is not in it. `None` without agents.
    pub fn next_after(&self, current: &str) -> Option<&str> {
        let round = self.round();
        let next = match round.iter().position(|n| *n == current) {
            Some(at) => round.get(at + 1).or(round.first()),
            None => round.first(),
        };
        next.copied()
    }

    /// The agent of that name that can be set: not shadowed, not a
    /// subagent. Hidden ones count.
    pub fn get(&self, name: &str) -> Option<&AgentInfo> {
        self.agents.iter().find(|a| {
            a.name == name && a.shadowed_by.is_none() && a.mode != crate::agents::Mode::Subagent
        })
    }

    /// The answer for `found`, with the session's agent when there is one
    /// (`None` in `current`: no session named; `Some(None)`: `build`).
    pub fn new(
        found: &crate::agents::Found,
        current: Option<Option<&crate::agents::Chosen>>,
        home: Option<&std::path::Path>,
    ) -> AgentsInfo {
        let agents = found
            .agents
            .iter()
            .map(|a| {
                let defaults = a
                    .defaults
                    .iter()
                    .map(|(tool, action)| format!("{} = {action}", tool.name()));
                AgentInfo {
                    name: a.name.clone(),
                    description: a.description.clone(),
                    mode: a.mode,
                    source: a.source,
                    file: a.file.clone(),
                    model: a.model.as_ref().map(ToString::to_string),
                    tools: a.tools_off.clone(),
                    rules: defaults
                        .chain(a.rules.iter().map(ToString::to_string))
                        .collect(),
                    hidden: a.hidden,
                    widens: a.widens,
                    replaces_builtin: a.replaces_builtin,
                    shadowed_by: a.shadowed_by.clone(),
                    color: a.color.clone(),
                }
            })
            .collect();
        let current = current.map(|chosen| {
            let build = crate::agents::Chosen::build();
            let chosen = chosen.unwrap_or(&build);
            let now = found.get(&chosen.name);
            let same_place = now.is_some_and(|a| a.file == chosen.file);
            CurrentAgent {
                name: chosen.name.clone(),
                source: chosen.source,
                file: chosen.file.clone(),
                changed_on_disk: same_place
                    && now.is_some_and(|a| {
                        let mut fresh = a.chosen();
                        fresh.imported = chosen.imported;
                        &fresh != chosen
                    }),
                missing: !same_place,
            }
        });
        AgentsInfo {
            agents,
            dirs: found.dirs.iter().map(|d| d.path.clone()).collect(),
            warnings: found.all_warnings(),
            current,
            home: home.map(std::path::Path::to_path_buf),
        }
    }
}

/// A skill found on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub dir: PathBuf,
    pub source: crate::skills::Source,
    /// The directory of the skill of the same name that wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadowed_by: Option<PathBuf>,
}

/// An active skill of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveSkill {
    pub name: String,
    pub dir: PathBuf,
    /// Estimated tokens of its text.
    pub tokens: u64,
    /// Its `SKILL.md` has other instructions now than the session uses.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_on_disk: bool,
    /// Not found any more where it was.
    #[serde(default, skip_serializing_if = "is_false")]
    pub missing: bool,
}

impl SkillsInfo {
    /// The answer for `found` and a session's active skills.
    pub fn new(
        found: &crate::skills::Found,
        active: &[crate::skills::Active],
        home: Option<&std::path::Path>,
    ) -> SkillsInfo {
        SkillsInfo {
            home: home.map(std::path::Path::to_path_buf),
            skills: found
                .skills
                .iter()
                .map(|s| SkillInfo {
                    name: s.name.clone(),
                    description: s.description.clone(),
                    dir: s.dir.clone(),
                    source: s.source,
                    shadowed_by: s.shadowed_by.clone(),
                })
                .collect(),
            dirs: found.dirs.iter().map(|d| d.path.clone()).collect(),
            warnings: found.warnings.clone(),
            active: active
                .iter()
                .map(|a| ActiveSkill {
                    name: a.name.clone(),
                    dir: a.dir.clone(),
                    tokens: a.tokens(),
                    changed_on_disk: found.changed_on_disk(a),
                    missing: found.missing(a),
                })
                .collect(),
        }
    }

    /// The names that can be turned on: found and not shadowed.
    pub fn names(&self) -> Vec<&str> {
        self.skills
            .iter()
            .filter(|s| s.shadowed_by.is_none())
            .map(|s| s.name.as_str())
            .collect()
    }
}

/// A configured model, in config order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// `provider/model`.
    pub model: String,
    pub provider: String,
    pub name: String,
    pub id: String,
    pub context_window: u64,
    pub default: bool,
    /// The key's status as in `codeagent models --json`; `api_key_cmd` is not run.
    pub key: String,
}

/// Tokens a session has used, summed over its requests from `usage` events
/// (see `spec/sessions.md`, "Persistence"). Input counts the history again with
/// each request, so this is neither the context size nor a bill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// The part of the input read from the prompt cache.
    #[serde(default)]
    pub cache_read_tokens: u64,
}

impl TokenTotals {
    /// Adds a `usage` event; other events change nothing.
    pub fn count(&mut self, event: &SessionEvent) {
        if let SessionEvent::Usage {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            ..
        } = event
        {
            self.input_tokens = self.input_tokens.saturating_add(*input_tokens);
            self.output_tokens = self.output_tokens.saturating_add(*output_tokens);
            self.cache_read_tokens = self.cache_read_tokens.saturating_add(*cache_read_tokens);
        }
    }

    /// The sum over a session's log.
    pub fn of_log(log: &[SessionEvent]) -> TokenTotals {
        let mut totals = TokenTotals::default();
        for event in log {
            totals.count(event);
        }
        totals
    }
}

/// A session as `codeagent ls` and the session list show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: u64,
    pub name: String,
    /// As shown: `~/ws/rust/codeagent`.
    pub workspace: String,
    pub path: PathBuf,
    /// `provider/model`.
    pub model: String,
    pub state: State,
    /// Seconds since 1970.
    pub created: u64,
    /// Seconds since 1970 at the last change; `0` from an older server.
    #[serde(default)]
    pub updated: u64,
    /// Turns started so far.
    #[serde(default)]
    pub turns: u64,
    /// Messages waiting for the running turn to end.
    pub queued: usize,
    /// The open question, if the session waits.
    pub question: Option<Question>,
    pub usage: TokenTotals,
    /// The scratch directory (RFC 0029), when it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmp: Option<PathBuf>,
    /// The session's agent (RFC 0036); empty from an older server.
    #[serde(default)]
    pub agent: String,
    /// What a session in a turn does now (RFC 0036); `None` when idle or
    /// saved, and from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<RunningInfo>,
    /// The git state of the workspace (RFC 0050); `None` for a saved
    /// session, outside a repository, with `[tui] git = false`, and from an
    /// older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitInfo>,
}

/// The git state of a session's workspace (RFC 0050).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInfo {
    /// The branch, or the short commit when `detached`; cleaned of control
    /// characters, not cut.
    pub branch: String,
    #[serde(default)]
    pub detached: bool,
    /// Commits ahead of and behind the upstream, as last fetched; `None`
    /// without an upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahead: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitOperation>,
}

/// An operation in progress in the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GitOperation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
}

impl GitOperation {
    pub fn name(self) -> &'static str {
        match self {
            GitOperation::Merge => "merge",
            GitOperation::Rebase => "rebase",
            GitOperation::CherryPick => "cherry-pick",
            GitOperation::Revert => "revert",
            GitOperation::Bisect => "bisect",
        }
    }
}

/// What a session in a turn does now, for the Running tab of the agent
/// box (RFC 0036).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningInfo {
    /// When the turn started, in milliseconds since 1970; `None` when the
    /// log has no time for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started: Option<u64>,
    /// `thinking`, `writing`, `retrying (2/3)` or the running tool with its
    /// summary: `read_file src/io.c`. An open question is in `question`.
    pub activity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub pid: u32,
    /// Running and saved.
    pub sessions: usize,
    /// Loaded in the server.
    pub running: usize,
    /// Working or waiting for an answer.
    pub busy: usize,
    pub clients: usize,
    /// Version of the server binary.
    pub version: String,
}

/// Server-wide news for every client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Notice {
    /// The user config file changed and was loaded.
    ConfigReloaded,
    /// The user config file changed but is invalid; the previous one stays.
    ConfigRejected {
        errors: Vec<String>,
    },
    SessionCreated {
        session: Box<SessionInfo>,
    },
    Stopping,
}

/// Why reading a message failed.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("message longer than {} MiB", MAX_LINE >> 20)]
    TooLong,
    #[error("invalid message: {0}")]
    Json(#[from] serde_json::Error),
}

/// Reads the next message; `None` at the end of the stream. Empty lines are
/// skipped.
pub async fn read<T, R>(reader: &mut R) -> Result<Option<T>, ReadError>
where
    T: DeserializeOwned,
    R: AsyncBufRead + Unpin,
{
    let mut line = Vec::new();
    loop {
        line.clear();
        let limit = u64::try_from(MAX_LINE).unwrap_or(u64::MAX) + 1;
        let n = (&mut *reader)
            .take(limit)
            .read_until(b'\n', &mut line)
            .await?;
        if n == 0 {
            return Ok(None);
        }
        if line.last() != Some(&b'\n') && line.len() > MAX_LINE {
            return Err(ReadError::TooLong);
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        return Ok(Some(serde_json::from_slice(&line)?));
    }
}

/// Writes one message and its newline.
pub async fn write<T, W>(writer: &mut W, message: &T) -> std::io::Result<()>
where
    T: Serialize,
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_vec(message).map_err(std::io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}
