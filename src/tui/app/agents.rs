//! The session's agent in the TUI (see `spec/tui-boxes.md`, "Agents", and
//! `spec/agents.md`): the agent box, `/agent`, its value list and the round
//! of `Shift-Tab`.

use crossterm::event::{KeyCode, KeyEvent};

use crate::protocol::{AgentsInfo, Request};
use crate::tui::agents::{AgentsBox, Tab};
use crate::tui::commands;
use crate::tui::keys;

use super::{App, Effect};

impl App {
    /// `agents` for the attached session.
    pub(super) fn agents_request(&self) -> Request {
        Request::Agents {
            workspace: self.session.path.clone(),
            session: Some(self.session.name.clone()),
        }
    }

    /// `/agent` opens the box, `/agent NAME` sets that agent, `/agents
    /// running` waits for the Running tab.
    pub(super) fn agent_command(&mut self, argument: &str) -> Vec<Effect> {
        match argument {
            "" => {
                self.agents_wanted = true;
                vec![Effect::Request(self.agents_request())]
            }
            "running" => {
                if self.prompt.is_some() || self.ended.is_some() {
                    return Vec::new();
                }
                // The Running tab shows at once; the Agents tab fills when
                // the agents come.
                let mut open = AgentsBox::new(AgentsInfo::default(), self.session.name.clone());
                open.tab = Tab::Running;
                open.now_ms = crate::clock::now_ms();
                self.agents_box = Some(open);
                vec![
                    Effect::Request(Request::List),
                    Effect::Request(self.agents_request()),
                ]
            }
            name => vec![self.set_agent(&self.session.name.clone(), name)],
        }
    }

    /// `set_agent` for `session`; for the attached one, the round goes on
    /// from it.
    fn set_agent(&mut self, session: &str, name: &str) -> Effect {
        if session == self.session.name {
            self.agent_pending = Some(name.to_owned());
        }
        Effect::Request(Request::SetAgent {
            session: session.to_owned(),
            name: name.to_owned(),
        })
    }

    /// An answer to `agents` or `set_agent` for `session`. For the attached
    /// session the value list and the round use it, the box opens if it
    /// was asked for, and a waiting `Shift-Tab` goes on. An open box shows
    /// it when it is for its session, or when `a` asked for it.
    pub(super) fn agents(&mut self, info: AgentsInfo, session: &str) -> Vec<Effect> {
        if self.agents_for.as_deref() == Some(session) {
            self.agents_for = None;
            if let Some(open) = &mut self.agents_box {
                open.show_agents(info.clone(), session.to_owned());
            }
        } else if let Some(open) = &mut self.agents_box
            && open.session == session
        {
            open.set(info.clone());
        }
        if session != self.session.name {
            return vec![Effect::Redraw];
        }
        self.agents_asked = false;
        let wanted = std::mem::take(&mut self.agents_wanted);
        let round = std::mem::take(&mut self.agent_round_wanted);
        if self.agents_box.is_some() {
            // Shown above.
        } else if wanted
            && self.prompt.is_none()
            && self.dialog.is_none()
            && self.session_list.is_none()
            && self.picker.is_none()
            && self.ended.is_none()
        {
            self.agents_box = Some(AgentsBox::new(info.clone(), self.session.name.clone()));
        }
        self.agents_info = Some(info);
        let mut effects = vec![Effect::Redraw];
        if round {
            effects.extend(self.next_agent());
        }
        effects
    }

    pub(super) fn agents_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let mut effects = vec![Effect::Redraw];
        let Some(open) = &mut self.agents_box else {
            return effects;
        };
        match key.code {
            KeyCode::Esc => self.agents_box = None,
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                open.switch_tab();
                if open.tab == Tab::Running {
                    effects.push(Effect::Request(Request::List));
                }
            }
            _ if open.tab == Tab::Running => return self.running_key(key),
            KeyCode::Up => open.up(),
            KeyCode::Down => open.down(),
            KeyCode::Enter => {
                let chosen = open
                    .chosen()
                    .filter(|a| !open.is_current(a))
                    .map(|a| a.name.clone());
                let session = open.session.clone();
                self.agents_box = None;
                if let Some(name) = chosen {
                    effects.push(self.set_agent(&session, &name));
                }
            }
            _ => {
                if let Some(edit) = keys::edit(key) {
                    open.edit(edit);
                }
            }
        }
        effects
    }

    /// The keys of the Running tab: select, attach, `a` for the agents of
    /// the selected session.
    fn running_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let mut effects = vec![Effect::Redraw];
        let attached = self.session.id;
        let Some(open) = &mut self.agents_box else {
            return effects;
        };
        match key.code {
            KeyCode::Up => open.running_move(&self.sessions, attached, false),
            KeyCode::Down => open.running_move(&self.sessions, attached, true),
            KeyCode::Enter => {
                let chosen = open
                    .running_chosen(&self.sessions, attached)
                    .map(|s| s.name.clone());
                self.agents_box = None;
                if let Some(name) = chosen {
                    effects.extend(self.switch(&name));
                }
            }
            KeyCode::Char('a') => {
                if let Some(session) = open.running_chosen(&self.sessions, attached) {
                    let request = Request::Agents {
                        workspace: session.path.clone(),
                        session: Some(session.name.clone()),
                    };
                    self.agents_for = Some(session.name.clone());
                    effects.push(Effect::Request(request));
                }
            }
            _ => {}
        }
        effects
    }

    /// `Shift-Tab` in the input: the agent after the session's (or after the
    /// one on its way) in the round, built-in agents first. Without the
    /// agents yet, they are asked for first.
    pub(super) fn next_agent(&mut self) -> Vec<Effect> {
        if self.ended.is_some() {
            return Vec::new();
        }
        let Some(info) = &self.agents_info else {
            self.agent_round_wanted = true;
            return vec![Effect::Request(self.agents_request())];
        };
        let current = self
            .agent_pending
            .clone()
            .unwrap_or_else(|| self.session.agent.clone());
        match info.next_after(&current).map(str::to_owned) {
            Some(next) if next != current => {
                let session = self.session.name.clone();
                vec![self.set_agent(&session, &next), Effect::Redraw]
            }
            _ => {
                self.flash("no other agent");
                vec![Effect::Redraw]
            }
        }
    }

    /// The value list of `/agent `: the agents that can be set, with their
    /// description and `current` before it for the session's.
    pub(super) fn agent_values(&self) -> Vec<commands::Value> {
        let Some(info) = &self.agents_info else {
            return Vec::new();
        };
        let separator = self.settings.look.symbols.separator;
        info.agents
            .iter()
            .filter(|a| info.get(&a.name).is_some_and(|got| std::ptr::eq(got, *a)))
            .map(|a| {
                let description = crate::text::safe::terminal(&a.description).into_owned();
                commands::Value {
                    value: a.name.clone(),
                    description: if a.name == self.session.agent {
                        format!("current {separator} {description}")
                    } else {
                        description
                    },
                    search_description: true,
                }
            })
            .collect()
    }
}
