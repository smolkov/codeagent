//! The permissions of an agent file: OpenCode's `tools`, `permission` and
//! `permissions` keys, and `codeagent.permissions` in the syntax of the
//! config file (see `spec/agents.md`, "Permissions").
//!
//! Every rule is checked as the config file's are. A key that cannot be
//! read is left out with a warning; the agent still loads. An agent that
//! is not trusted (`project`, `built-in`) may only make permissions
//! stricter: its `allow` rules and `allow` tool defaults are left out.

use std::path::Path;

use super::{Context, Source};
use crate::config::{Action, Rule, Source as RuleSource, Tool, tools_named};
use crate::frontmatter::{Entry, Value};

/// What the permission keys of a file give.
#[derive(Debug, Default)]
pub(super) struct Read {
    pub tools_off: Vec<String>,
    pub defaults: Vec<(Tool, Action)>,
    pub rules: Vec<Rule>,
    pub widens: bool,
    pub warnings: Vec<String>,
}

/// The warning for an `allow` of an agent that is not trusted.
pub const ALLOW_NOT_USED: &str =
    "allow rules of project agents are not used; add them to your config file";

/// Keys of `[permissions]` that belong to the config file only.
const CONFIG_ONLY: [&str; 6] = [
    "ask_user",
    "todo",
    "extra_dirs",
    "builtin_except",
    "lsp",
    "rules",
];

/// One rule as written, before it is checked.
struct Wanted<'a> {
    action: Action,
    /// A tool or group of `codeagent`.
    tool: &'a str,
    /// `None`: every call.
    pattern: Option<String>,
    line: usize,
}

struct Reader<'a> {
    name: &'a str,
    file: &'a Path,
    source: Source,
    shown: &'a str,
    home: Option<&'a Path>,
    out: Read,
}

impl Reader<'_> {
    fn warn(&mut self, line: usize, message: impl AsRef<str>) {
        self.out
            .warnings
            .push(format!("{}:{line}: {}", self.shown, message.as_ref()));
    }

    fn rule(&mut self, wanted: Wanted<'_>) {
        if wanted.action == Action::Allow && !self.source.trusted() {
            self.warn(wanted.line, ALLOW_NOT_USED);
            return;
        }
        let source = RuleSource::Agent {
            name: self.name.to_owned(),
            file: Some(self.file.to_path_buf()),
            line: Some(wanted.line),
        };
        match Rule::from_text(
            wanted.action,
            wanted.tool,
            wanted.pattern.as_deref(),
            source,
            self.home,
        ) {
            Ok(rule) => self.out.rules.push(rule),
            Err(message) => self.warn(wanted.line, format!("{}: {message}", wanted.tool)),
        }
    }

    fn default(&mut self, tool: Tool, action: Action, line: usize) {
        if action == Action::Allow && !self.source.trusted() {
            self.warn(line, format!("{}: {ALLOW_NOT_USED}", tool.name()));
            return;
        }
        self.out.defaults.retain(|(t, _)| *t != tool);
        self.out.defaults.push((tool, action));
    }

    fn tool_off(&mut self, name: &str) {
        if !self.out.tools_off.iter().any(|t| t == name) {
            self.out.tools_off.push(name.to_owned());
        }
    }
}

/// Reads the permission keys of `entries`.
pub(super) fn read(
    entries: &[Entry],
    name: &str,
    file: &Path,
    source: Source,
    ctx: &Context<'_>,
    shown: &str,
) -> Read {
    let mut r = Reader {
        name,
        file,
        source,
        shown,
        home: ctx.home,
        out: Read::default(),
    };
    for entry in entries {
        match entry.key.as_str() {
            "tools" => tools(&mut r, entry),
            "permission" => permission(&mut r, entry),
            "permissions" => permissions_list(&mut r, entry),
            "codeagent" => codeagent(&mut r, entry),
            _ => {}
        }
    }
    never_applies(&mut r);
    let looser = r
        .out
        .defaults
        .iter()
        .any(|(tool, action)| *action < ctx.permissions.action(*tool));
    let allows = r.out.rules.iter().any(|rule| rule.action == Action::Allow);
    r.out.widens = source.trusted() && (allows || looser);
    r.out
}

/// The `codeagent` tools an OpenCode tool name stands for; a `codeagent`
/// name stands for itself.
fn opencode_tools(name: &str) -> &'static [&'static str] {
    match name {
        "write" => &["write_file"],
        "edit" | "patch" => &["edit_file", "move_file", "delete_file"],
        "bash" => &["run_command"],
        "read" => &["read_file"],
        "glob" | "grep" => &["search_files"],
        "list" => &["list_files"],
        "webfetch" => &["fetch_url"],
        "todowrite" => &["todo"],
        "read_file" => &["read_file"],
        "list_files" => &["list_files"],
        "search_files" => &["search_files"],
        "edit_file" => &["edit_file"],
        "write_file" => &["write_file"],
        "move_file" => &["move_file"],
        "delete_file" => &["delete_file"],
        "run_command" => &["run_command"],
        "fetch_url" => &["fetch_url"],
        "generate_image" => &["generate_image"],
        "lsp" => &["lsp"],
        "todo" => &["todo"],
        "ask_user" => &["ask_user"],
        _ => &[],
    }
}

/// `tools: { write: false }`: the tool is not offered. `true` and unknown
/// names are ignored.
fn tools(r: &mut Reader<'_>, entry: &Entry) {
    let Value::Table(table) = &entry.value else {
        r.warn(entry.line, "tools: expected a table of `name: false`");
        return;
    };
    for item in table {
        match item.value.text().map(str::trim) {
            Some("false") => {
                for tool in opencode_tools(&item.key) {
                    r.tool_off(tool);
                }
            }
            Some("true") => {}
            _ => r.warn(item.line, format!("tools.{}: use true or false", item.key)),
        }
    }
}

fn action(text: Option<&str>) -> Option<Action> {
    match text.map(str::trim) {
        Some("allow") => Some(Action::Allow),
        Some("ask") => Some(Action::Ask),
        Some("deny") => Some(Action::Deny),
        _ => None,
    }
}

/// A pattern as OpenCode writes it: `*` is every call.
fn pattern(text: &str) -> Option<String> {
    let text = text.trim();
    (text != "*").then(|| text.to_owned())
}

/// OpenCode's `permission` table: `edit`, `bash` and `webfetch`, each an
/// action or a table of pattern → action.
fn permission(r: &mut Reader<'_>, entry: &Entry) {
    let Value::Table(table) = &entry.value else {
        r.warn(entry.line, "permission: expected a table");
        return;
    };
    for item in table {
        let tool = match item.key.as_str() {
            "edit" => "edit",
            "bash" => "run_command",
            "webfetch" => "fetch_url",
            // No such tool, or a boundary of `codeagent`'s own.
            _ => continue,
        };
        match &item.value {
            Value::Text(text) => match action(Some(text)) {
                Some(action) => r.rule(Wanted {
                    action,
                    tool,
                    pattern: None,
                    line: item.line,
                }),
                None => r.warn(
                    item.line,
                    format!("permission.{}: use allow, ask or deny", item.key),
                ),
            },
            Value::Table(patterns) => {
                for p in patterns {
                    match action(p.value.text()) {
                        Some(action) => r.rule(Wanted {
                            action,
                            tool,
                            pattern: pattern(&p.key),
                            line: p.line,
                        }),
                        None => r.warn(
                            p.line,
                            format!("permission.{}.{}: use allow, ask or deny", item.key, p.key),
                        ),
                    }
                }
            }
            Value::List(_) => r.warn(
                item.line,
                format!("permission.{}: expected an action or a table", item.key),
            ),
        }
    }
}

/// OpenCode's `permissions` list of `{action, resource, effect}`.
fn permissions_list(r: &mut Reader<'_>, entry: &Entry) {
    let Value::List(items) = &entry.value else {
        r.warn(entry.line, "permissions: expected a list");
        return;
    };
    for item in items {
        let Value::Table(table) = item else {
            r.warn(entry.line, "permissions: expected `- action: …` items");
            continue;
        };
        let field = |key: &str| crate::frontmatter::get(table, key);
        let line = table.first().map_or(entry.line, |e| e.line);
        let kind = field("action").and_then(|e| e.value.text()).map(str::trim);
        let tool = match kind {
            Some("shell" | "bash") => "run_command",
            Some("edit") => "edit",
            Some("read" | "glob" | "grep" | "list") => "read",
            Some("webfetch") => "fetch_url",
            Some("subagent" | "task") => continue,
            other => {
                r.warn(
                    line,
                    format!("permissions: unknown action `{}`", other.unwrap_or("")),
                );
                continue;
            }
        };
        let Some(effect) = action(field("effect").and_then(|e| e.value.text())) else {
            r.warn(line, "permissions: effect: use allow, ask or deny");
            continue;
        };
        let resource = field("resource")
            .and_then(|e| e.value.text())
            .unwrap_or("*");
        r.rule(Wanted {
            action: effect,
            tool,
            pattern: pattern(resource),
            line,
        });
    }
}

/// `codeagent:` with its one key, `permissions`, in the syntax of
/// `[permissions]` of the config file.
fn codeagent(r: &mut Reader<'_>, entry: &Entry) {
    let Value::Table(table) = &entry.value else {
        r.warn(entry.line, "codeagent: expected a table");
        return;
    };
    for item in table {
        if item.key != "permissions" {
            r.warn(item.line, format!("codeagent.{}: unknown key", item.key));
            continue;
        }
        let Value::Table(keys) = &item.value else {
            r.warn(item.line, "codeagent.permissions: expected a table");
            continue;
        };
        for key in keys {
            codeagent_key(r, key);
        }
    }
}

fn codeagent_key(r: &mut Reader<'_>, key: &Entry) {
    let name = key.key.as_str();
    let at = format!("codeagent.permissions.{name}");
    if CONFIG_ONLY.contains(&name) {
        r.warn(key.line, format!("{at}: only allowed in the config file"));
        return;
    }
    let table_action = match name {
        "allow" => Some(Action::Allow),
        "ask" => Some(Action::Ask),
        "deny" => Some(Action::Deny),
        _ => None,
    };
    if let Some(table_action) = table_action {
        let Value::Table(tools) = &key.value else {
            r.warn(
                key.line,
                format!("{at}: expected a table of tool: [patterns]"),
            );
            return;
        };
        for tool in tools {
            if tools_named(&tool.key).is_none() {
                // The message of the config file lists the tools.
                r.rule(Wanted {
                    action: table_action,
                    tool: &tool.key,
                    pattern: None,
                    line: tool.line,
                });
                continue;
            }
            let patterns: Vec<String> = match &tool.value {
                Value::List(items) => items
                    .iter()
                    .filter_map(|i| i.text().map(str::to_owned))
                    .collect(),
                Value::Text(text) => vec![text.clone()],
                Value::Table(_) => {
                    r.warn(
                        tool.line,
                        format!("{at}.{}: expected a list of patterns", tool.key),
                    );
                    continue;
                }
            };
            for text in patterns {
                r.rule(Wanted {
                    action: table_action,
                    tool: &tool.key,
                    pattern: Some(text),
                    line: tool.line,
                });
            }
        }
        return;
    }
    let Some(tool) = Tool::from_name(name) else {
        r.warn(
            key.line,
            format!("{at}: {}", crate::config::permissions::unknown_tool(name)),
        );
        return;
    };
    match action(key.value.text()) {
        Some(action) => r.default(tool, action, key.line),
        None => r.warn(key.line, format!("{at}: use allow, ask or deny")),
    }
}

/// An `allow` that a `deny` or `ask` of every call of its tools always
/// comes before: in `codeagent` the stricter rule wins, unlike OpenCode,
/// where the last matching rule does.
fn never_applies(r: &mut Reader<'_>) {
    let mut found = Vec::new();
    for allow in r
        .out
        .rules
        .iter()
        .filter(|rule| rule.action == Action::Allow)
    {
        if let Some(strict) = r.out.rules.iter().find(|s| {
            s.action != Action::Allow
                && s.patterns.is_empty()
                && allow.tools.iter().all(|t| s.tools.contains(t))
        }) {
            let line = match &allow.source {
                RuleSource::Agent { line, .. } => line.unwrap_or(0),
                _ => 0,
            };
            found.push((line, format!("{allow} never applies: {strict} comes first")));
        }
    }
    for (line, message) in found {
        r.warn(line, message);
    }
}
