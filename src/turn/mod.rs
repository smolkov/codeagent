//! The agent loop: one turn of a session (see `spec/agent-loop.md`).
//!
//! [`Runner::run_turn`] sends the history to the model, streams the answer,
//! checks and runs its tool calls, asks questions through an [`Asker`], and
//! repeats until the model answers without tool calls. It knows no
//! transport: everything it does goes out as [`SessionEvent`]s.
mod ask;
mod asker;
mod calls;
mod errors;
mod handles;
mod history;
mod input;
mod prompt;
mod run;
mod secrets;
mod stream;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use tokio_util::sync::CancellationToken;

use crate::config::{HistorySettings, Limits, Model, Rule};
use crate::events::{EndReason, EventSink, SessionEvent, State, TurnEnd};
use crate::provider::{Block, Provider, Role};
use crate::secrets::Redactor;
use crate::tools::Env;
use crate::tools::report::Reported;

pub use asker::{Asker, PolicyAsker};
pub use handles::{AgentHandle, CancelReason, ModelHandle, SkillsHandle};
pub use history::{History, INTERRUPTED, Journal, Record};
pub use input::UserInput;
pub use prompt::{system_prompt, with_agent_and_skills, with_lsp, with_skills};

use errors::has_images;
use run::Budget;
use secrets::with_secrets;

/// What a session gives its runner.
pub struct Setup {
    pub provider: Arc<dyn Provider>,
    pub model: Model,
    /// `provider/model`, for the `usage` events; empty when not known.
    pub model_name: String,
    pub limits: Limits,
    /// Which old tool results go to the model as placeholders.
    pub history: HistorySettings,
    /// Permissions, session rules and workspace.
    pub env: Env,
    /// The system prompt; see [`system_prompt`].
    pub system: String,
    /// Someone can answer questions from the model (`ask_user`): a session
    /// on the server, `codeagent run` on a terminal.
    pub can_ask: bool,
    /// Hides secrets from the model (RFC 0030); `None` with `[secrets]
    /// redact = false`.
    pub secrets: Option<Arc<Redactor>>,
}

/// The state of a session that turns work on.
pub struct Runner {
    cancel_reason: CancelReason,
    model: ModelHandle,
    limits: Limits,
    history_settings: HistorySettings,
    env: Env,
    system: String,
    /// The prompt and the workspace without skills.
    base_system: String,
    base_workspace: Arc<crate::permissions::Workspace>,
    skills: SkillsHandle,
    /// The version of `skills` applied.
    skills_seen: u64,
    /// The permissions without the agent's rules.
    base_permissions: Arc<crate::config::Permissions>,
    agent_handle: AgentHandle,
    /// The version of `agent_handle` applied.
    agent_seen: u64,
    /// The agent of the running turn; `None` is `build`.
    agent: Option<Arc<crate::agents::Applied>>,
    can_ask: bool,
    history: History,
    turns: u64,
    /// The last question number; shared by all sessions of a server.
    questions: Arc<AtomicU64>,
    journal: Option<Journal>,
    /// The model gets the `report` tool (`codeagent run --report`).
    offers_report: bool,
    /// The last valid `report` call.
    report: Option<Reported>,
    /// A valid `report` call came in the running answer: the turn ends
    /// after its calls, without another request.
    reported: bool,
    secrets: Option<Arc<Redactor>>,
    /// Models (`provider/model`) that refused an image in this session; they
    /// get the text note in place of images from then on.
    refused_images: BTreeSet<String>,
}

impl Runner {
    pub fn new(setup: Setup) -> Runner {
        let system = match setup.env.lsp.as_deref().filter(|l| l.offered()) {
            Some(lsp) => with_lsp(&setup.system, &lsp.languages()),
            None => setup.system,
        };
        let system = match &setup.secrets {
            Some(secrets) => with_secrets(&secrets.hide(&system)),
            None => system,
        };
        Runner {
            cancel_reason: CancelReason::default(),
            model: ModelHandle::new(setup.provider, setup.model, setup.model_name),
            limits: setup.limits,
            history_settings: setup.history,
            base_workspace: setup.env.workspace.clone(),
            base_permissions: setup.env.permissions.clone(),
            agent_handle: AgentHandle::default(),
            agent_seen: 0,
            agent: None,
            env: setup.env,
            base_system: system.clone(),
            system,
            skills: SkillsHandle::default(),
            skills_seen: 0,
            can_ask: setup.can_ask,
            history: History::default(),
            turns: 0,
            questions: Arc::new(AtomicU64::new(0)),
            journal: None,
            offers_report: false,
            report: None,
            reported: false,
            secrets: setup.secrets,
            refused_images: BTreeSet::new(),
        }
    }

    /// Reports every later change of the history and session rules.
    pub fn set_journal(&mut self, journal: Journal) {
        self.journal = Some(journal);
    }

    /// Restores a saved history: messages, full outputs, session rules and
    /// the number of turns. Rules that no longer parse are left out; the
    /// returned texts say which.
    pub fn restore(
        &mut self,
        records: Vec<Record>,
        turns: u64,
        home: Option<&std::path::Path>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let mut rules = Vec::new();
        for record in records {
            match record {
                Record::Message(message) => self.history.push(message.role, message.content),
                Record::Full { call_id, text } => {
                    self.history.keep_full(&call_id, "", text);
                }
                Record::Rules { rules: texts } => {
                    for text in texts {
                        match Rule::parse_session(&text, home) {
                            Ok(rule) => rules.push(rule),
                            Err(e) => problems.push(format!("saved rule left out: {e}")),
                        }
                    }
                }
            }
        }
        if !rules.is_empty() {
            let mut session = (*self.env.session).clone();
            session.add(rules);
            self.env.session = Arc::new(session);
        }
        self.turns = turns;
        problems
    }

    /// Gives every tool call without a result the result
    /// [`INTERRUPTED`]; returns whether there were any.
    pub fn repair(&mut self) -> bool {
        let results = self.history.missing_results();
        if results.is_empty() {
            return false;
        }
        self.push(Role::User, results);
        true
    }

    fn journal(&self, record: Record) {
        if let Some(journal) = &self.journal {
            journal(record);
        }
    }

    fn push(&mut self, role: Role, content: Vec<Block>) {
        if content.is_empty() {
            return;
        }
        self.journal(Record::Message(crate::provider::Message {
            role,
            content: content.clone(),
        }));
        self.history.push(role, content);
    }

    /// Numbers questions from a counter shared with other runners, so that
    /// question ids are unique in the server.
    pub fn share_question_ids(&mut self, counter: Arc<AtomicU64>) {
        self.questions = counter;
    }

    /// The handle to give a reason before cancelling a turn.
    pub fn cancel_reason(&self) -> CancelReason {
        self.cancel_reason.clone()
    }

    /// The handle to change the provider and model.
    pub fn model(&self) -> ModelHandle {
        self.model.clone()
    }

    /// What hides secrets from the model in this session.
    pub fn secrets(&self) -> Option<Arc<Redactor>> {
        self.secrets.clone()
    }

    /// The handle to change the active skills.
    pub fn skills(&self) -> SkillsHandle {
        self.skills.clone()
    }

    /// The handle to change the agent (RFC 0036).
    pub fn agent(&self) -> AgentHandle {
        self.agent_handle.clone()
    }

    /// The system prompt the next turn sends, with the agent and the
    /// active skills.
    pub fn system(&mut self) -> &str {
        self.apply_changes();
        &self.system
    }

    /// Takes a change of the agent or the active skills, at the start of a
    /// turn: the prompt gets the agent's block and the skills' section, the
    /// workspace the skills' directories, read only, and the permissions
    /// the agent's rules.
    fn apply_changes(&mut self) {
        let agent = self.agent_handle.changed_since(self.agent_seen);
        let skills = self.skills.changed_since(self.skills_seen);
        if agent.is_none() && skills.is_none() {
            return;
        }
        if let Some((seen, agent)) = agent {
            self.agent_seen = seen;
            self.env.permissions = match &agent {
                Some(a) => Arc::new(
                    a.chosen
                        .permissions(&self.base_permissions, a.rules.clone()),
                ),
                None => self.base_permissions.clone(),
            };
            self.agent = agent;
        }
        if let Some((seen, _)) = skills {
            self.skills_seen = seen;
        }
        let skills = self.skills.get();
        let dirs: Vec<std::path::PathBuf> = skills.iter().map(|s| s.dir.clone()).collect();
        let workspace = if dirs.is_empty() {
            self.base_workspace.clone()
        } else {
            Arc::new(self.base_workspace.with_read_dirs(&dirs))
        };
        let chosen = self.agent.as_deref().map(|a| &a.chosen);
        self.system = with_agent_and_skills(&self.base_system, &workspace, chosen, &skills);
        if let Some(secrets) = &self.secrets {
            self.system = secrets.hide(&self.system);
        }
        self.env.workspace = workspace;
    }

    /// The tools the agent of the running turn leaves out.
    fn tools_off(&self) -> &[String] {
        self.agent
            .as_deref()
            .map_or(&[], |a| a.chosen.tools.as_slice())
    }

    /// Model requests per budget: the agent's `steps` lowers the limit.
    fn max_requests(&self) -> u32 {
        match self.agent.as_deref().and_then(|a| a.chosen.steps) {
            Some(steps) => steps.min(self.limits.max_requests),
            None => self.limits.max_requests,
        }
    }

    /// Offers the `report` tool from the next request on (RFC 0027).
    pub fn offer_report(&mut self) {
        self.offers_report = true;
    }

    /// What the last valid `report` call handed in.
    pub fn report(&self) -> Option<&Reported> {
        self.report.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn set_history_settings(&mut self, settings: HistorySettings) {
        self.history_settings = settings;
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// The tool environment, with the session rules added so far.
    pub fn env(&self) -> &Env {
        &self.env
    }

    /// Runs one turn for a user message. Cancelling `cancel` ends it as
    /// soon as possible, with the history still valid.
    pub async fn run_turn(
        &mut self,
        message: impl Into<UserInput>,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: CancellationToken,
    ) -> TurnEnd {
        let UserInput { text, images } = message.into();
        self.turns += 1;
        if let Some(lsp) = &self.env.lsp {
            lsp.new_turn();
        }
        // Made at the first turn, again when it went missing (RFC 0029).
        if let Some(scratch) = self.env.workspace.scratch()
            && let Err(e) = scratch.prepare()
        {
            tracing::warn!("scratch directory: {e}");
            events.emit(SessionEvent::Notice {
                text: format!("cannot make the scratch directory: {e}"),
            });
        }
        let mut budget = Budget::default();
        events.emit(SessionEvent::State {
            state: State::Working,
        });
        let input = UserInput {
            text: self.hide_in_message(text, events),
            images,
        };
        let had_images = has_images(self.history.messages());
        events.emit(SessionEvent::UserMessage {
            text: input.text.clone(),
            images: input.images.clone(),
        });
        let (_, _, model_name) = self.model.get_named();
        if !input.images.is_empty() && self.refused_images.contains(&model_name) {
            events.notice(format!(
                "{model_name} refused images earlier in this session; they are sent as notes"
            ));
        } else if !input.images.is_empty() && !had_images {
            // Secret hiding works on text only; said once per session.
            events.notice("images are sent as they are; secrets in them are not hidden");
        }
        self.push(Role::User, input.blocks());
        let reason = self.turn(&mut budget, events, asker, &cancel).await;
        match reason {
            EndReason::Cancelled => match self.cancel_reason.take() {
                Some(why) => events.notice(format!("turn cancelled: {why}")),
                None => events.notice("turn cancelled"),
            },
            EndReason::Limit => events.notice("limit reached"),
            EndReason::Done | EndReason::Failed => {}
        }
        let end = TurnEnd {
            reason,
            requests: budget.total_requests,
            tool_calls: budget.total_tool_calls,
            input_tokens: budget.input_tokens,
            output_tokens: budget.output_tokens,
            cache_read_tokens: budget.cache_read_tokens,
        };
        events.emit(SessionEvent::TurnEnd(end));
        events.emit(SessionEvent::State { state: State::Idle });
        end
    }
}
