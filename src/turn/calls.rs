//! The tool calls of an answer: checking, the permission and LSP-start
//! questions, running, and their events.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::run::{Budget, Stop};
use super::secrets::hide_in_details;
use super::stream::Streamed;
use super::{Asker, Record, Runner, history};
use crate::config::{Action, Rule};
use crate::events::{
    Answer, CallInfo, CallResult, CallState, Choice, Closed, EventSink, LSP_START_CHOICES,
    PERMISSION_CHOICES, Permission, Question, QuestionKind, Reply, SessionEvent, SessionRef, State,
    ToolCallEvent, TurnInfo,
};
use crate::provider::Block;
use crate::tools::{self, Prepared, PreparedCall, ToolOutput, ask_user};
use crate::tools::{report, todo};

const NO_ONE: &str = "denied: needs permission, and no one can answer";
const LSP_NOT_STARTED: &str = "language server not started: denied by the user";
/// Added to the result of a command that holds a placeholder (RFC 0030).
const COMMAND_PLACEHOLDER: &str = "\nrun_command does not fill in secrets; use the environment \
                                   variable that holds the value instead";
/// Command output without a newline held back at most, in bytes, before
/// it is sent on with its secrets hidden.
const PROGRESS_HOLD: usize = 4096;

/// One tool call of an answer.
pub(super) struct CallIn {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: Value,
    /// The answer's text before it.
    pub(super) text: Option<String>,
}

impl Runner {
    /// Runs the calls of one answer in order; returns their results and
    /// why the turn stops, if it does.
    pub(super) async fn run_calls(
        &mut self,
        calls: Vec<CallIn>,
        budget: &mut Budget,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: &CancellationToken,
    ) -> (Vec<Block>, Option<Stop>) {
        let mut results = Vec::new();
        // Images the model gets after the results (RFC 0047).
        let mut images = Vec::new();
        let mut stop = None;
        for call in calls {
            if stop.is_none() && cancel.is_cancelled() {
                stop = Some(Stop::Cancelled);
            }
            if stop.is_none() && budget.tool_calls >= self.limits.max_tool_calls {
                stop = self.limit(budget, events, asker, cancel).await;
            }
            let (mut output, state) = match stop {
                Some(stop) => {
                    let (text, state) = stop.not_run(self.cancel_reason.get().as_deref());
                    (ToolOutput::error(text), state)
                }
                None => {
                    budget.tool_calls += 1;
                    budget.total_tool_calls += 1;
                    let (output, state, call_stop) =
                        self.one_call(&call, budget, events, asker, cancel).await;
                    stop = call_stop;
                    (output, state)
                }
            };
            // Nothing of a secret goes to the model or into the log.
            if let Some(secrets) = &self.secrets {
                output.text = secrets.hide(&output.text);
                output.full = secrets.hide(&output.full);
            }
            if let Some(made) = output.made.take() {
                events.emit(SessionEvent::ImagesMade {
                    model: made.model,
                    images: made.images,
                    input_tokens: made.input_tokens,
                    output_tokens: made.output_tokens,
                });
            }
            images.append(&mut output.images);
            events.emit(SessionEvent::ToolCall(ToolCallEvent {
                details: None,
                id: call.id.clone(),
                name: call.name.clone(),
                state,
                summary: None,
                arguments: call.arguments.clone(),
                output: None,
                result: Some(CallResult {
                    text: output.full.clone(),
                    is_error: output.is_error,
                }),
            }));
            // A repeated read of an unchanged file points to the earlier
            // result the model still has (RFC 0028).
            if call.name == "read_file"
                && !output.is_error
                && let Some(earlier) = self.history.unchanged_read(
                    &call.arguments,
                    &output.text,
                    &self.history_settings,
                )
            {
                output.text = history::unchanged_result(&earlier);
            }
            if self
                .history
                .keep_full(&call.id, &output.text, output.full.clone())
            {
                self.journal(Record::Full {
                    call_id: call.id.clone(),
                    text: output.full,
                });
            }
            results.push(Block::ToolResult {
                call_id: call.id,
                content: output.text,
                is_error: output.is_error,
            });
        }
        // Only a model that reads images gets them; it can check what it
        // made and try again.
        let (_, model, model_name) = self.model.get_named();
        if !images.is_empty() && model.images && !self.refused_images.contains(&model_name) {
            let what = if images.len() == 1 {
                "The image generate_image made, to check it:"
            } else {
                "The images generate_image made, to check them:"
            };
            results.push(Block::Text { text: what.into() });
            results.extend(images.into_iter().map(Block::Image));
        }
        (results, stop)
    }

    /// Prepares, asks about and runs one call.
    async fn one_call(
        &mut self,
        call: &CallIn,
        budget: &Budget,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: &CancellationToken,
    ) -> (ToolOutput, CallState, Option<Stop>) {
        // Not offered, but called anyway: the agent leaves it out.
        if self.tools_off().contains(&call.name) {
            let agent = self.agent.as_deref().map_or("", |a| a.chosen.name.as_str());
            return (
                ToolOutput::error(format!(
                    "{} is not available: the agent {agent} does not use it",
                    call.name
                )),
                CallState::Denied,
                None,
            );
        }
        if call.name == ask_user::NAME {
            return self.ask_user(call, budget, events, asker, cancel).await;
        }
        if call.name == report::NAME {
            return self.report_call(call, events);
        }
        if call.name == todo::NAME {
            return self.todo_call(call, events);
        }
        if call.name == tools::jobs::OUTPUT_NAME {
            return self.command_output_call(call, events, cancel).await;
        }
        let arguments = match self.restore_secrets(call) {
            Ok(arguments) => arguments,
            Err(text) => return (ToolOutput::error(text), CallState::Error, None),
        };
        let mut prepared = match tools::prepare(
            &self.env,
            &call.name,
            arguments.as_ref().unwrap_or(&call.arguments),
        ) {
            Prepared::Failed(output) => return (output, CallState::Error, None),
            Prepared::Denied(output) => return (output, CallState::Denied, None),
            Prepared::Ready(prepared) => prepared,
        };
        if let Some(secrets) = &self.secrets {
            prepared.details = hide_in_details(secrets, &prepared.details);
        }
        let summary = Some(prepared.summary.clone());
        if prepared.action() == Action::Ask {
            self.emit_call(
                events,
                call,
                CallState::Waiting,
                summary.clone(),
                None,
                Some(&prepared.details),
            );
            match self
                .ask_permission(call, &prepared, budget, events, asker, cancel)
                .await
            {
                Decided::Run => {}
                Decided::Result(output, state) => return (output, state, None),
                Decided::Stop(stop) => {
                    let (text, state) = stop.not_run(self.cancel_reason.get().as_deref());
                    return (ToolOutput::error(text), state, Some(stop));
                }
            }
        }
        match prepared.lsp_start(&self.env) {
            tools::lsp::Start::Ready => {}
            tools::lsp::Start::Denied => {
                return (ToolOutput::error(LSP_NOT_STARTED), CallState::Denied, None);
            }
            tools::lsp::Start::Ask(details) => {
                self.emit_call(
                    events,
                    call,
                    CallState::Waiting,
                    summary.clone(),
                    None,
                    Some(&prepared.details),
                );
                match self
                    .ask_lsp_start(call, &prepared, *details, budget, events, asker, cancel)
                    .await
                {
                    Decided::Run => {}
                    Decided::Result(output, state) => return (output, state, None),
                    Decided::Stop(stop) => {
                        let (text, state) = stop.not_run(self.cancel_reason.get().as_deref());
                        return (ToolOutput::error(text), state, Some(stop));
                    }
                }
            }
        }
        // A question gave the details already.
        let details = (prepared.action() != Action::Ask).then_some(&prepared.details);
        self.emit_call(events, call, CallState::Running, summary, None, details);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let env = self.env.clone();
        let run = prepared.run_with_progress(&env, cancel.clone(), Some(tx));
        let forward = async {
            // Whole lines only, so a secret is not split between two parts.
            let mut pending = String::new();
            while let Some(text) = rx.recv().await {
                let text = match &self.secrets {
                    Some(secrets) => {
                        pending.push_str(&text);
                        let cut = match pending.rfind('\n') {
                            Some(at) => at + 1,
                            None if pending.len() > PROGRESS_HOLD => pending.len(),
                            None => continue,
                        };
                        let rest = pending.split_off(cut);
                        secrets.hide(&std::mem::replace(&mut pending, rest))
                    }
                    None => text,
                };
                self.emit_call(events, call, CallState::Running, None, Some(text), None);
            }
            if let Some(secrets) = &self.secrets
                && !pending.is_empty()
            {
                let text = secrets.hide(&pending);
                self.emit_call(events, call, CallState::Running, None, Some(text), None);
            }
        };
        let (mut output, ()) = tokio::join!(run, forward);
        if call.name == "run_command"
            && self.secrets.is_some()
            && call
                .arguments
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| crate::secrets::count(c) > 0)
        {
            output.text.push_str(COMMAND_PLACEHOLDER);
            output.full.push_str(COMMAND_PLACEHOLDER);
        }
        if cancel.is_cancelled() {
            return (output, CallState::Cancelled, Some(Stop::Cancelled));
        }
        let state = if output.is_error {
            CallState::Error
        } else {
            CallState::Done
        };
        (output, state, None)
    }

    pub(super) fn emit_call(
        &self,
        events: &EventSink,
        call: &CallIn,
        state: CallState,
        summary: Option<String>,
        output: Option<String>,
        details: Option<&tools::Details>,
    ) {
        events.emit(SessionEvent::ToolCall(ToolCallEvent {
            details: details.map(|d| Box::new(d.clone())),
            id: call.id.clone(),
            name: call.name.clone(),
            state,
            summary,
            arguments: call.arguments.clone(),
            output,
            result: None,
        }));
    }

    /// Opens a permission question and waits for a valid answer.
    async fn ask_permission(
        &mut self,
        call: &CallIn,
        prepared: &PreparedCall,
        budget: &Budget,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: &CancellationToken,
    ) -> Decided {
        let question = self.question(
            budget,
            format!("{}: {}", prepared.tool, prepared.summary),
            &PERMISSION_CHOICES,
            QuestionKind::Permission(Box::new(Permission {
                call: CallInfo {
                    tool: prepared.tool,
                    id: call.id.clone(),
                    arguments: call.arguments.clone(),
                },
                details: prepared.details.clone(),
                reason: prepared.decision.reason.clone(),
                reason_text: prepared.decision.reason.to_string(),
                proposals: prepared.proposals.clone(),
                text: call.text.clone(),
            })),
        );
        let validate = |answer: &Answer| -> Result<Option<Vec<Rule>>, String> {
            match answer {
                Answer::AllowAlways { rules } => prepared.accept_rules(&self.env, rules).map(Some),
                Answer::DenyMessage { text } if text.trim().is_empty() => {
                    Err("the message is empty".into())
                }
                _ => Ok(None),
            }
        };
        let Some((reply, rules)) = wait(&question, events, asker, cancel, validate).await else {
            return Decided::Stop(Stop::Cancelled);
        };
        let answer = match reply {
            Reply::NoOne => return Decided::Result(ToolOutput::error(NO_ONE), CallState::Denied),
            Reply::Answer { answer, .. } => answer,
        };
        match answer {
            Answer::Allow => Decided::Run,
            Answer::AllowAlways { .. } => {
                let rules = rules.unwrap_or_default();
                let texts: Vec<String> = rules.iter().map(ToString::to_string).collect();
                self.journal(Record::Rules {
                    rules: texts.clone(),
                });
                let mut session = (*self.env.session).clone();
                session.add(rules);
                self.env.session = Arc::new(session);
                events.notice(format!("rules added: {}", texts.join(", ")));
                Decided::Run
            }
            Answer::Deny => {
                Decided::Result(ToolOutput::error("denied by the user"), CallState::Denied)
            }
            Answer::DenyMessage { text } => Decided::Result(
                ToolOutput::error(format!("denied by the user: {}", text.trim())),
                CallState::Denied,
            ),
            Answer::Cancel => Decided::Stop(Stop::Cancelled),
            // Not among the choices; `wait` rejects them.
            Answer::Continue | Answer::Stop | Answer::Reply { .. } | Answer::Decline => {
                Decided::Stop(Stop::Cancelled)
            }
        }
    }

    /// Asks whether the language server of an `lsp` call may start (RFC
    /// 0019): it may run code of the project. "Yes" lasts for the session.
    #[allow(clippy::too_many_arguments)]
    async fn ask_lsp_start(
        &mut self,
        call: &CallIn,
        prepared: &PreparedCall,
        details: tools::Details,
        budget: &Budget,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: &CancellationToken,
    ) -> Decided {
        let question = self.question(
            budget,
            prepared.lsp_start_summary(&self.env),
            &LSP_START_CHOICES,
            QuestionKind::Permission(Box::new(Permission {
                call: CallInfo {
                    tool: prepared.tool,
                    id: call.id.clone(),
                    arguments: call.arguments.clone(),
                },
                details,
                reason: crate::permissions::Reason::Default {
                    tool: crate::config::Tool::Lsp,
                },
                reason_text: "starting a language server ([lsp] start = \"ask\")".into(),
                proposals: Vec::new(),
                text: call.text.clone(),
            })),
        );
        let validate = |answer: &Answer| -> Result<(), String> {
            match answer {
                Answer::DenyMessage { text } if text.trim().is_empty() => {
                    Err("the message is empty".into())
                }
                _ => Ok(()),
            }
        };
        let Some((reply, ())) = wait(&question, events, asker, cancel, validate).await else {
            return Decided::Stop(Stop::Cancelled);
        };
        let answer = match reply {
            Reply::NoOne => return Decided::Result(ToolOutput::error(NO_ONE), CallState::Denied),
            Reply::Answer { answer, .. } => answer,
        };
        match answer {
            Answer::Allow | Answer::AllowAlways { .. } => {
                prepared.lsp_started(&self.env, true);
                Decided::Run
            }
            Answer::Deny => {
                prepared.lsp_started(&self.env, false);
                Decided::Result(ToolOutput::error(LSP_NOT_STARTED), CallState::Denied)
            }
            Answer::DenyMessage { text } => {
                prepared.lsp_started(&self.env, false);
                Decided::Result(
                    ToolOutput::error(format!("{LSP_NOT_STARTED}: {}", text.trim())),
                    CallState::Denied,
                )
            }
            _ => Decided::Stop(Stop::Cancelled),
        }
    }

    pub(super) fn question(
        &mut self,
        budget: &Budget,
        summary: String,
        choices: &[Choice],
        kind: QuestionKind,
    ) -> Question {
        let number = self.questions.fetch_add(1, Ordering::Relaxed) + 1;
        Question {
            id: format!("q{number}"),
            session: SessionRef::default(),
            opened: crate::clock::now_secs(),
            turn: TurnInfo {
                number: self.turns,
                requests: budget.total_requests,
                tool_calls: budget.total_tool_calls,
            },
            summary,
            choices: choices.to_vec(),
            kind,
        }
    }
}

/// What the answer to a permission question decided.
enum Decided {
    Run,
    Result(ToolOutput, CallState),
    Stop(Stop),
}

/// Emits a question and waits until it has a valid answer, the asker says
/// no one can answer, or the turn is cancelled (`None`). `validate` checks
/// what the choice alone cannot.
pub(super) async fn wait<T>(
    question: &Question,
    events: &EventSink,
    asker: &dyn Asker,
    cancel: &CancellationToken,
    validate: impl Fn(&Answer) -> Result<T, String>,
) -> Option<(Reply, T)>
where
    T: Default,
{
    events.emit(SessionEvent::State {
        state: State::Waiting,
    });
    events.emit(SessionEvent::Question(Box::new(question.clone())));
    let result = loop {
        let reply = tokio::select! {
            biased;
            () = cancel.cancelled() => break None,
            reply = asker.ask(question) => reply,
        };
        let checked = match &reply {
            Reply::NoOne => Ok(T::default()),
            Reply::Answer { answer, by } => {
                let checked = if question.choices.contains(&answer.choice()) {
                    validate(answer)
                } else {
                    Err(format!(
                        "`{}` is not an answer to this question",
                        answer.choice().name()
                    ))
                };
                if let Err(message) = &checked {
                    asker.reject(question, by, message);
                }
                checked
            }
        };
        if let Ok(value) = checked {
            break Some((reply, value));
        }
    };
    let closed = match &result {
        None => Closed::Cancelled,
        Some((Reply::NoOne, _)) => Closed::NoOne,
        Some((Reply::Answer { answer, by }, _)) => Closed::Answered {
            answer: answer.clone(),
            by: by.clone(),
        },
    };
    events.emit(SessionEvent::QuestionClosed {
        id: question.id.clone(),
        closed,
    });
    events.emit(SessionEvent::State {
        state: State::Working,
    });
    result
}

/// The tool calls of an answer, each with the text before it.
pub(super) fn calls_of(answer: &Streamed) -> Vec<CallIn> {
    let mut text = String::new();
    let mut calls = Vec::new();
    for block in &answer.blocks {
        match block {
            Block::Text { text: t } => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(t);
            }
            Block::ToolCall {
                id,
                name,
                arguments,
                ..
            } => calls.push(CallIn {
                id: id.clone(),
                name: name.clone(),
                arguments: arguments.clone(),
                text: (!text.is_empty()).then(|| text.clone()),
            }),
            Block::ToolResult { .. } | Block::Image(_) => {}
        }
    }
    calls
}
