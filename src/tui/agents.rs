//! The state of the agent box (see `spec/tui-boxes.md`, "Agents"): the
//! agents of the workspace from the server, the filter and the selected
//! row on the Agents tab; the selected session on the Running tab. `App`
//! routes keys here; `view::agents` draws it.

use std::path::Path;

use crate::agents::{Mode, Source};
use crate::events::State;
use crate::protocol::{AgentInfo, AgentsInfo, CurrentAgent, SessionInfo};

use super::editor::{Edit, Editor};

/// A row of the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row<'a> {
    /// The directory of the agents below it; `None`: the built-in ones.
    Heading(Option<&'a Path>, Source),
    /// The session's agent, not found any more.
    Missing(&'a CurrentAgent),
    Agent(&'a AgentInfo),
}

impl Row<'_> {
    /// Whether `Up` and `Down` reach it: headings, shadowed agents,
    /// subagents and a missing agent are passed over.
    fn selectable(&self) -> bool {
        match self {
            Row::Agent(a) => a.shadowed_by.is_none() && a.mode != Mode::Subagent,
            Row::Heading(..) | Row::Missing(_) => false,
        }
    }
}

/// The tabs of the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// The agents for a session's workspace.
    Agents,
    /// Every running session of the server.
    Running,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentsBox {
    pub tab: Tab,
    pub info: AgentsInfo,
    /// The session whose agent the box sets.
    pub session: String,
    pub filter: Editor,
    /// Among the selectable rows the filter lets through.
    selected: usize,
    /// The session selected on the Running tab.
    pub running: Option<u64>,
    /// The time of the last session list, in milliseconds since 1970, for
    /// the durations of the Running tab.
    pub now_ms: u64,
}

impl AgentsBox {
    /// Opens with the session's agent selected.
    pub fn new(info: AgentsInfo, session: String) -> AgentsBox {
        let mut open = AgentsBox {
            tab: Tab::Agents,
            info,
            session,
            filter: Editor::default(),
            selected: 0,
            running: None,
            now_ms: 0,
        };
        let current = open.current().map(str::to_owned);
        open.select(current.as_deref());
        open
    }

    /// A newer answer: the selection stays on its name if it can.
    pub fn set(&mut self, info: AgentsInfo) {
        let chosen = self.chosen().map(|a| a.name.clone());
        self.info = info;
        self.select(chosen.as_deref());
    }

    fn select(&mut self, name: Option<&str>) {
        self.selected = name
            .and_then(|name| self.selectable().iter().position(|a| a.name == name))
            .unwrap_or(0);
    }

    /// The session's agent, when it is still found.
    pub fn current(&self) -> Option<&str> {
        self.info
            .current
            .as_ref()
            .filter(|c| !c.missing)
            .map(|c| c.name.as_str())
    }

    /// Whether `agent` is the session's.
    pub fn is_current(&self, agent: &AgentInfo) -> bool {
        agent.shadowed_by.is_none() && self.current() == Some(agent.name.as_str())
    }

    /// The rows the filter lets through: a missing agent first, then a
    /// heading per directory and its agents, in order of priority.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let filter = self.filter.text().to_lowercase();
        let matches = |name: &str, description: &str| {
            name.to_lowercase().contains(&filter) || description.to_lowercase().contains(&filter)
        };
        let mut rows: Vec<Row<'_>> = self
            .info
            .current
            .iter()
            .filter(|c| c.missing && matches(&c.name, ""))
            .map(Row::Missing)
            .collect();
        let mut group: Option<(Option<&Path>, Source)> = None;
        for agent in &self.info.agents {
            if !matches(&agent.name, &agent.description) {
                continue;
            }
            let dir = crate::text::agents::found_in(agent, &self.info.dirs);
            let this = (dir, agent.source);
            if group != Some(this) {
                group = Some(this);
                rows.push(Row::Heading(dir, agent.source));
            }
            rows.push(Row::Agent(agent));
        }
        rows
    }

    fn selectable(&self) -> Vec<&AgentInfo> {
        self.rows()
            .into_iter()
            .filter(Row::selectable)
            .filter_map(|r| match r {
                Row::Agent(a) => Some(a),
                _ => None,
            })
            .collect()
    }

    /// The index in [`AgentsBox::rows`] of the selected row.
    pub fn selected_row(&self) -> Option<usize> {
        self.rows()
            .iter()
            .enumerate()
            .filter(|(_, r)| r.selectable())
            .nth(self.selected)
            .map(|(i, _)| i)
    }

    /// The selected agent; `None` if the filter matches none.
    pub fn chosen(&self) -> Option<&AgentInfo> {
        self.selectable().get(self.selected).copied()
    }

    pub fn up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn down(&mut self) {
        let last = self.selectable().len().saturating_sub(1);
        self.selected = (self.selected + 1).min(last);
    }

    /// A key that edits the filter; the selection goes to the first match.
    pub fn edit(&mut self, edit: Edit) {
        if edit != Edit::Newline {
            self.filter.edit(edit);
            self.selected = 0;
        }
    }

    /// Pasted text goes to the filter, as one line.
    pub fn paste(&mut self, text: &str) {
        self.filter.paste(&text.replace(['\r', '\n'], " "));
        self.selected = 0;
    }

    /// The Agents tab for `session` with its agents: after `a` on the
    /// Running tab, or a newer answer for the same session.
    pub fn show_agents(&mut self, info: AgentsInfo, session: String) {
        let same = session == self.session;
        self.session = session;
        if same {
            self.set(info);
        } else {
            *self = AgentsBox {
                running: self.running,
                now_ms: self.now_ms,
                ..AgentsBox::new(info, self.session.clone())
            };
        }
        self.tab = Tab::Agents;
    }

    /// The other tab.
    pub fn switch_tab(&mut self) {
        self.tab = match self.tab {
            Tab::Agents => Tab::Running,
            Tab::Running => Tab::Agents,
        };
    }
}

/// The sessions of the Running tab: those loaded in the server, in the
/// server's order.
pub fn running(sessions: &[SessionInfo]) -> Vec<&SessionInfo> {
    sessions
        .iter()
        .filter(|s| s.state != State::Saved)
        .collect()
}

impl AgentsBox {
    /// The selected running session: the one chosen before while it runs,
    /// else `attached`, else the first.
    pub fn running_chosen<'a>(
        &self,
        sessions: &'a [SessionInfo],
        attached: u64,
    ) -> Option<&'a SessionInfo> {
        let list = running(sessions);
        let find = |id: u64| list.iter().find(|s| s.id == id).copied();
        self.running
            .and_then(find)
            .or_else(|| find(attached))
            .or_else(|| list.first().copied())
    }

    /// `Up` / `Down` on the Running tab.
    pub fn running_move(&mut self, sessions: &[SessionInfo], attached: u64, down: bool) {
        let list = running(sessions);
        let Some(now) = self.running_chosen(sessions, attached) else {
            return;
        };
        let at = list.iter().position(|s| s.id == now.id).unwrap_or(0);
        let next = if down {
            (at + 1).min(list.len().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        self.running = list.get(next).map(|s| s.id);
    }
}
