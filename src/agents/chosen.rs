//! An agent as a session keeps it once set: what was read from its file
//! then, saved in the `agent_changed` event of the log (see
//! `spec/agents.md`, "Switching").

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Agent, Source};
use crate::config::{Action, Permissions, Rule, Source as RuleSource, Tool};

/// A rule of an agent as saved: its action, the tool or group as written,
/// its pattern (`None`: every call) and its line in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRule {
    pub action: Action,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// A tool default of an agent as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDefault {
    pub tool: Tool,
    pub action: Action,
}

/// The agent a session runs: name, instructions, model, limits, tools left
/// out and rules, as read when it was set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chosen {
    pub name: String,
    pub source: Source,
    /// `None` for a built-in agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    /// The instructions; empty for `build`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// `provider/model`, when the agent names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// Tools not offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<SavedDefault>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SavedRule>,
    /// `#rrggbb`: its name in the TUI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// From an imported session: it may only make permissions stricter
    /// (RFC 0036, like RFC 0035 for session rules).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

impl Agent {
    /// The agent as a session keeps it.
    pub fn chosen(&self) -> Chosen {
        Chosen {
            name: self.name.clone(),
            source: self.source,
            file: self.file.clone(),
            text: self.text.clone(),
            model: self.model.as_ref().map(ToString::to_string),
            temperature: self.temperature,
            steps: self.steps,
            tools: self.tools_off.clone(),
            defaults: self
                .defaults
                .iter()
                .map(|(tool, action)| SavedDefault {
                    tool: *tool,
                    action: *action,
                })
                .collect(),
            rules: self
                .rules
                .iter()
                .map(|rule| SavedRule {
                    action: rule.action,
                    tool: rule.label.clone(),
                    pattern: rule.patterns.first().map(|p| p.text().to_owned()),
                    line: match &rule.source {
                        RuleSource::Agent { line, .. } => *line,
                        _ => None,
                    },
                })
                .collect(),
            color: self.color.clone(),
            imported: false,
        }
    }
}

impl Chosen {
    /// The built-in `build`: what a session without an agent runs.
    pub fn build() -> Chosen {
        Chosen {
            name: crate::config::DEFAULT_AGENT.to_owned(),
            source: Source::BuiltIn,
            file: None,
            text: String::new(),
            model: None,
            temperature: None,
            steps: None,
            tools: Vec::new(),
            defaults: Vec::new(),
            rules: Vec::new(),
            color: None,
            imported: false,
        }
    }

    /// Whether it may widen permissions: from the user's own directories,
    /// and not from an imported session.
    pub fn trusted(&self) -> bool {
        self.source.trusted() && !self.imported
    }

    /// Its rules, parsed again with the source `agent NAME`. Rules that no
    /// longer parse are left out; the texts say which. An agent that is not
    /// trusted brings no `allow` rules.
    pub fn parsed_rules(&self, home: Option<&Path>) -> (Vec<Rule>, Vec<String>) {
        let mut rules = Vec::new();
        let mut problems = Vec::new();
        for saved in &self.rules {
            if saved.action == Action::Allow && !self.trusted() {
                continue;
            }
            let source = RuleSource::Agent {
                name: self.name.clone(),
                file: self.file.clone(),
                line: saved.line,
            };
            match Rule::from_text(
                saved.action,
                &saved.tool,
                saved.pattern.as_deref(),
                source,
                home,
            ) {
                Ok(rule) => rules.push(rule),
                Err(e) => problems.push(format!("agent {}: rule left out: {e}", self.name)),
            }
        }
        (rules, problems)
    }

    /// For an imported session: without `allow` rules and `allow` tool
    /// defaults, and marked so that it stays stricter only. Returns it and
    /// how many it dropped.
    pub fn imported(mut self) -> (Chosen, usize) {
        let before = self.rules.len() + self.defaults.len();
        self.rules.retain(|r| r.action != Action::Allow);
        self.defaults.retain(|d| d.action != Action::Allow);
        let dropped = before - self.rules.len() - self.defaults.len();
        self.imported = true;
        (self, dropped)
    }

    /// The permissions while it runs: `base` with its rules and tool
    /// defaults (see `spec/agents.md`, "How the rules combine").
    pub fn permissions(&self, base: &Permissions, rules: Vec<Rule>) -> Permissions {
        let defaults: Vec<(Tool, Action)> =
            self.defaults.iter().map(|d| (d.tool, d.action)).collect();
        base.with_agent(&defaults, rules, self.trusted())
    }

    /// A summary of what widens: `allow run_command(*)`; empty when
    /// nothing does.
    pub fn widening(&self) -> Vec<String> {
        if !self.trusted() {
            return Vec::new();
        }
        let rules = self
            .rules
            .iter()
            .filter(|r| r.action == Action::Allow)
            .map(|r| format!("allow {}({})", r.tool, r.pattern.as_deref().unwrap_or("*")));
        let defaults = self
            .defaults
            .iter()
            .filter(|d| d.action == Action::Allow)
            .map(|d| format!("{} = allow", d.tool.name()));
        rules.chain(defaults).collect()
    }
}

/// An agent ready for a runner: as chosen, with its rules parsed.
#[derive(Debug, Clone)]
pub struct Applied {
    pub chosen: Chosen,
    pub rules: Vec<Rule>,
}

impl Applied {
    /// `chosen` with its rules parsed; also the rules left out.
    pub fn new(chosen: Chosen, home: Option<&Path>) -> (Applied, Vec<String>) {
        let (rules, problems) = chosen.parsed_rules(home);
        (Applied { chosen, rules }, problems)
    }
}
