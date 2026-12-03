//! Agents: named roles for a session, read from OpenCode's agent files
//! (see `spec/agents.md`, RFC 0036).
//!
//! [`find`] searches the configured directories, the user's and the
//! workspace's, in that order, with the built-in agents between the user's
//! and the workspace's, so that a repository can neither replace an agent
//! of the user nor a built-in one. An agent file in the workspace, or one
//! whose real path lies in it, may only make permissions stricter.

mod chosen;
mod parse;
mod permissions;

pub use chosen::{Applied, Chosen, SavedDefault, SavedRule};

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{
    Action, Agents, Config, Environment, ModelKind, ModelRef, Permissions, Rule,
    Source as RuleSource, Tool,
};
use crate::frontmatter;

/// Largest agent file; a larger file is skipped.
pub const MAX_FILE: usize = 64 * 1024;
/// Longest description, in characters.
pub const MAX_DESCRIPTION: usize = 1024;
/// Longest part of a name, in characters.
pub const MAX_PART: usize = 64;
/// How many directory levels below an agents directory are searched.
pub const MAX_DEPTH: usize = 4;

/// Where an agent comes from, highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// `agents.dirs` of the user file.
    Config,
    /// OpenCode's directories in the home directory.
    User,
    /// Shipped with `codeagent`.
    BuiltIn,
    /// The workspace's directories, or a file whose real path is in the
    /// workspace.
    Project,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Config => "config",
            Source::User => "user",
            Source::BuiltIn => "built-in",
            Source::Project => "project",
        }
    }

    /// Whether its agents may widen permissions: the user put the file
    /// there.
    pub fn trusted(self) -> bool {
        matches!(self, Source::Config | Source::User)
    }
}

/// `mode` of an agent file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Primary,
    /// Run by another agent; not supported yet, so it cannot be chosen.
    Subagent,
    All,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Primary => "primary",
            Mode::Subagent => "subagent",
            Mode::All => "all",
        }
    }
}

/// A directory searched for agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchDir {
    pub path: PathBuf,
    pub source: Source,
}

/// An agent: found on disk, or built in.
#[derive(Debug, Clone, PartialEq)]
pub struct Agent {
    /// The path below the agents directory without `.md`: `team/reviewer`.
    pub name: String,
    pub description: String,
    pub mode: Mode,
    pub source: Source,
    /// The file as found (links not resolved); `None` when built in.
    pub file: Option<PathBuf>,
    /// The instructions: the body of the file.
    pub text: String,
    /// The model the agent runs on; `None` keeps the session's.
    pub model: Option<ModelRef>,
    pub temperature: Option<f64>,
    /// Model requests per turn at most.
    pub steps: Option<u32>,
    /// Tools not offered to the model, by the names the model sees.
    pub tools_off: Vec<String>,
    /// Tool defaults while the agent runs.
    pub defaults: Vec<(Tool, Action)>,
    /// Rules while the agent runs, with the source `agent NAME`.
    pub rules: Vec<Rule>,
    /// Not listed and not part of the round of agents.
    pub hidden: bool,
    /// `#rrggbb`.
    pub color: Option<String>,
    /// A trusted agent with `allow` rules or a looser tool default.
    pub widens: bool,
    /// A file named like a built-in agent, which it replaces.
    pub replaces_builtin: bool,
    /// Where the agent of the same name that wins is: a path as the lists
    /// show it, or `built-in`.
    pub shadowed_by: Option<String>,
    /// Keys left out, one line each, naming the file and line.
    pub warnings: Vec<String>,
}

impl Agent {
    /// An agent with only a name, description, source and text.
    fn plain(name: &str, description: &str, source: Source, text: &str) -> Agent {
        Agent {
            name: name.to_owned(),
            description: description.to_owned(),
            mode: Mode::Primary,
            source,
            file: None,
            text: text.to_owned(),
            model: None,
            temperature: None,
            steps: None,
            tools_off: Vec::new(),
            defaults: Vec::new(),
            rules: Vec::new(),
            hidden: false,
            color: None,
            widens: false,
            replaces_builtin: false,
            shadowed_by: None,
            warnings: Vec::new(),
        }
    }

    /// Whether it can be set for a session: not shadowed, not a subagent.
    pub fn selectable(&self) -> bool {
        self.shadowed_by.is_none() && self.mode != Mode::Subagent
    }
}

/// The instructions of the built-in `plan` agent.
pub const PLAN_TEXT: &str = "Plan only: read, search and ask; do not change files. \
     End with a plan the user can hand to another agent.";

/// The built-in agents: `build` changes nothing, `plan` changes no files.
pub fn builtins() -> Vec<Agent> {
    let build = Agent::plain(
        "build",
        "The default: reads, edits and runs commands behind your permission rules.",
        Source::BuiltIn,
        "",
    );
    let mut plan = Agent::plain(
        "plan",
        "Reads and plans without changing files.",
        Source::BuiltIn,
        PLAN_TEXT,
    );
    plan.tools_off = [
        Tool::EditFile,
        Tool::WriteFile,
        Tool::MoveFile,
        Tool::DeleteFile,
        Tool::GenerateImage,
    ]
    .iter()
    .map(|t| t.name().to_owned())
    .collect();
    let source = || RuleSource::Agent {
        name: "plan".to_owned(),
        file: None,
        line: None,
    };
    // Redirections to files are checked as `write_file` calls; `ask` comes
    // before any `allow`, so every command asks.
    plan.rules = [(Action::Deny, "write_file"), (Action::Ask, "run_command")]
        .iter()
        .filter_map(|(action, tool)| Rule::from_text(*action, tool, None, source(), None).ok())
        .collect();
    vec![build, plan]
}

/// A chat model of the user file, as an agent's `model` may name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub provider: String,
    /// The name of its config table.
    pub name: String,
    /// The id sent to the API.
    pub id: String,
}

/// The chat models of `config`.
pub fn models(config: &Config) -> Vec<Model> {
    config
        .providers
        .iter()
        .flat_map(|(provider, p)| {
            p.models
                .iter()
                .filter(|(_, m)| m.kind == ModelKind::Chat)
                .map(move |(name, m)| Model {
                    provider: provider.clone(),
                    name: name.clone(),
                    id: m.id.clone(),
                })
        })
        .collect()
}

/// What [`find`] needs besides the files.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub config: &'a Agents,
    pub workspace: &'a Path,
    pub home: Option<&'a Path>,
    pub xdg_config_home: Option<&'a Path>,
    /// The models an agent may name.
    pub models: &'a [Model],
    /// The permissions of the config files, to tell whether an agent's
    /// tool default is looser.
    pub permissions: &'a Permissions,
}

/// What [`find`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The directories searched, in order of priority.
    pub dirs: Vec<SearchDir>,
    /// In order of priority, and by name within a directory; the built-in
    /// agents after the user's.
    pub agents: Vec<Agent>,
    /// Skipped files and directories that cannot be read.
    pub warnings: Vec<String>,
}

impl Found {
    /// The agent of that name that can be set: not shadowed, not a
    /// subagent. Hidden agents count.
    pub fn get(&self, name: &str) -> Option<&Agent> {
        self.agents
            .iter()
            .find(|a| a.name == name && a.selectable())
    }

    /// The names that can be set, hidden ones too.
    pub fn names(&self) -> Vec<&str> {
        self.agents
            .iter()
            .filter(|a| a.selectable())
            .map(|a| a.name.as_str())
            .collect()
    }

    /// The round of `Shift-Tab`: the built-in agents first, then the found
    /// ones, without hidden ones.
    pub fn round(&self) -> Vec<&str> {
        let listed = |a: &&Agent| a.selectable() && !a.hidden;
        let builtin = self
            .agents
            .iter()
            .filter(listed)
            .filter(|a| a.source == Source::BuiltIn);
        let others = self
            .agents
            .iter()
            .filter(listed)
            .filter(|a| a.source != Source::BuiltIn);
        builtin.chain(others).map(|a| a.name.as_str()).collect()
    }

    /// The error for a name that cannot be set, with the names that can.
    pub fn unknown(&self, name: &str) -> String {
        if let Some(a) = self.agents.iter().find(|a| a.name == name)
            && a.mode == Mode::Subagent
        {
            return format!("agent `{name}` is a subagent; subagents are not supported yet");
        }
        format!("unknown agent `{name}`; found: {}", self.names().join(", "))
    }

    /// The agent of a new session: `agents.default`, or `build` with a
    /// warning when that cannot be set.
    pub fn default_agent(&self, config: &Agents) -> (Option<&Agent>, Option<String>) {
        match self.get(&config.default) {
            Some(agent) => (Some(agent), None),
            None => (
                self.get(crate::config::DEFAULT_AGENT),
                Some(format!(
                    "agents.default: {}; {} is used",
                    self.unknown(&config.default),
                    crate::config::DEFAULT_AGENT
                )),
            ),
        }
    }

    /// The warnings of the files and of every agent.
    pub fn all_warnings(&self) -> Vec<String> {
        self.warnings
            .iter()
            .chain(self.agents.iter().flat_map(|a| a.warnings.iter()))
            .cloned()
            .collect()
    }
}

/// The notice of a change: `agent: analyst (was build)`.
pub fn change_text(from: &str, name: &str) -> String {
    format!("agent: {name} (was {from})")
}

/// Whether `name` is an agent name: parts of 1 to 64 lowercase letters,
/// digits, `-` and `_`, not starting or ending with `-`, joined by `/`.
pub fn valid_name(name: &str) -> bool {
    name.split('/').all(|part| {
        !part.is_empty()
            && part.chars().count() <= MAX_PART
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            && !part.starts_with('-')
            && !part.ends_with('-')
    })
}

/// The directories to search, highest priority first: configured, the
/// user's, then the workspace's. The built-in agents come between the
/// user's and the workspace's.
pub fn search_dirs(
    config: &Agents,
    workspace: &Path,
    home: Option<&Path>,
    xdg_config_home: Option<&Path>,
) -> Vec<SearchDir> {
    let mut dirs: Vec<SearchDir> = config
        .dirs
        .iter()
        .map(|path| SearchDir {
            path: path.clone(),
            source: Source::Config,
        })
        .collect();
    if !config.default_dirs {
        return dirs;
    }
    let config_home = xdg_config_home
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| home.map(|h| h.join(".config")));
    if let Some(base) = config_home {
        for sub in ["agents", "agent"] {
            dirs.push(SearchDir {
                path: base.join("opencode").join(sub),
                source: Source::User,
            });
        }
    }
    for sub in ["agents", "agent"] {
        dirs.push(SearchDir {
            path: workspace.join(".opencode").join(sub),
            source: Source::Project,
        });
    }
    dirs
}

/// Finds the agents for `workspace` with the configuration and environment
/// `codeagent` loaded.
pub fn find_for(config: &Config, workspace: &Path, env: &Environment) -> Found {
    let models = models(config);
    find(&Context {
        config: &config.agents,
        workspace,
        home: env.home.as_deref(),
        xdg_config_home: env.xdg_config_home.as_deref(),
        models: &models,
        permissions: &config.permissions,
    })
}

/// Finds the agents for a workspace.
pub fn find(ctx: &Context<'_>) -> Found {
    let dirs = search_dirs(ctx.config, ctx.workspace, ctx.home, ctx.xdg_config_home);
    let show = |path: &Path| crate::skills::display(path, ctx.workspace, ctx.home);
    let real_workspace = ctx
        .workspace
        .canonicalize()
        .unwrap_or_else(|_| ctx.workspace.to_path_buf());
    let mut agents: Vec<Agent> = Vec::new();
    let mut warnings = Vec::new();
    let mut builtins_added = false;
    for search in &dirs {
        if search.source == Source::Project && !builtins_added {
            add(&mut agents, builtins(), &show);
            builtins_added = true;
        }
        match fs::read_dir(&search.path) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if search.source == Source::Config {
                    warnings.push(format!("{}: not found", show(&search.path)));
                }
                continue;
            }
            Err(e) => {
                warnings.push(format!("{}: cannot read: {e}", show(&search.path)));
                continue;
            }
        }
        let mut files = Vec::new();
        let mut visited = HashSet::new();
        walk(
            &search.path,
            "",
            0,
            &mut visited,
            &mut files,
            &mut warnings,
            &show,
        );
        files.sort();
        let mut found = Vec::new();
        for (name, file) in files {
            if let Some(agent) = read(
                &name,
                &file,
                search.source,
                &real_workspace,
                ctx,
                &show,
                &mut warnings,
            ) {
                found.push(agent);
            }
        }
        add(&mut agents, found, &show);
    }
    if !builtins_added {
        add(&mut agents, builtins(), &show);
    }
    Found {
        dirs,
        agents,
        warnings,
    }
}

/// Adds agents of one place after those of higher priority, marking the
/// shadowed ones.
fn add(agents: &mut Vec<Agent>, new: Vec<Agent>, show: &dyn Fn(&Path) -> String) {
    for mut agent in new {
        if let Some(winner) = agents
            .iter_mut()
            .find(|a| a.name == agent.name && a.shadowed_by.is_none())
        {
            if agent.source == Source::BuiltIn {
                winner.replaces_builtin = true;
            }
            agent.shadowed_by = Some(match &winner.file {
                Some(file) => show(file),
                None => Source::BuiltIn.name().to_owned(),
            });
        }
        agents.push(agent);
    }
}

/// Reads one agent file; `None` when it is skipped (with a warning) or
/// disabled.
fn read(
    name: &str,
    file: &Path,
    source: Source,
    real_workspace: &Path,
    ctx: &Context<'_>,
    show: &dyn Fn(&Path) -> String,
    warnings: &mut Vec<String>,
) -> Option<Agent> {
    if !valid_name(name) {
        warnings.push(format!(
            "{}: name `{name}`: use lowercase letters, digits, - and _, not - at the start or end of a part",
            show(file)
        ));
        return None;
    }
    // A file of the repository: bounded, and only a regular file.
    let bytes = match crate::files::read_regular(file, MAX_FILE) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            warnings.push(format!("{}: cannot read: {e}", show(file)));
            return None;
        }
    };
    let front = match frontmatter::read(&bytes, MAX_FILE) {
        Ok(front) => front,
        Err(problem) => {
            let at = problem.line.map(|l| format!(":{l}")).unwrap_or_default();
            warnings.push(format!("{}{at}: {}", show(file), problem.message));
            return None;
        }
    };
    // Trust follows the real path: a link from a user directory into the
    // workspace makes the file a project one. A file of the workspace's
    // directories stays a project one wherever its link points.
    let source = match file.canonicalize() {
        Ok(real) if source.trusted() && real.starts_with(real_workspace) => Source::Project,
        Ok(_) => source,
        Err(e) => {
            warnings.push(format!("{}: cannot read: {e}", show(file)));
            return None;
        }
    };
    match parse::agent(name, file, source, &front, ctx, &show(file)) {
        Ok(agent) => agent,
        Err(problem) => {
            let at = problem.line.map(|l| format!(":{l}")).unwrap_or_default();
            warnings.push(format!("{}{at}: {}", show(file), problem.message));
            None
        }
    }
}

/// Adds the `.md` files below `dir` to `out` with their names. Hidden
/// entries are passed over, links are followed, and each directory is
/// visited once, so a link loop ends.
fn walk(
    dir: &Path,
    prefix: &str,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<(String, PathBuf)>,
    warnings: &mut Vec<String>,
    show: &dyn Fn(&Path) -> String,
) {
    if let Ok(real) = dir.canonicalize()
        && !visited.insert(real)
    {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            // The agents directory itself is reported by the caller.
            if depth > 0 {
                warnings.push(format!("{}: cannot read: {e}", show(dir)));
            }
            return;
        }
    };
    let mut entries: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| Some((entry.file_name().to_str()?.to_owned(), entry.path())))
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    entries.sort();
    for (name, path) in entries {
        // `metadata` follows links: a linked file or directory counts.
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if depth < MAX_DEPTH {
                let prefix = format!("{prefix}{name}/");
                walk(&path, &prefix, depth + 1, visited, out, warnings, show);
            }
        } else if let Some(stem) = name.strip_suffix(".md") {
            out.push((format!("{prefix}{stem}"), path));
        }
    }
}

#[cfg(test)]
mod tests;
