//! The tools `ask_user`, `todo` and `report`, and the tools a request
//! offers.

use tokio_util::sync::CancellationToken;

use super::calls::{CallIn, wait};
use super::run::{Budget, Stop};
use super::{Asker, Runner};
use crate::events::{
    ASK_USER_CHOICES, Answer, AskCall, AskUser, CallState, EventSink, QuestionKind, Reply,
    SessionEvent,
};
use crate::tools::{self, ToolOutput, ask_user};
use crate::tools::{report, todo};

impl Runner {
    /// Whether the model gets `ask_user`: someone can answer and the user
    /// did not turn it off.
    fn offers_ask_user(&self) -> bool {
        self.can_ask && !self.env.permissions.ask_user_denied
    }

    /// The tools sent with a request.
    pub(super) fn tool_specs(&self) -> Vec<crate::provider::ToolSpec> {
        let mut specs = tools::specs();
        // No network for commands: none for fetch_url either (RFC 0046).
        if tools::fetch_url::no_network(&self.env) {
            specs.retain(|s| s.name != "fetch_url");
        }
        if self.env.lsp.as_deref().is_some_and(|l| l.offered()) {
            specs.push(tools::lsp::spec());
        }
        // Only with an image model (RFC 0047).
        if self.env.images.is_some() {
            specs.push(tools::generate_image::spec());
        }
        if self.offers_ask_user() {
            specs.push(ask_user::spec());
        }
        if !self.env.permissions.todo_denied {
            specs.push(todo::spec());
        }
        specs.push(tools::jobs::output_spec());
        if self.offers_report {
            specs.push(report::spec());
        }
        // Tools the agent leaves out (RFC 0036).
        let off = self.tools_off();
        specs.retain(|s| !off.contains(&s.name));
        specs
    }

    /// Opens a question from the model and turns the answer into the
    /// call's result.
    pub(super) async fn ask_user(
        &mut self,
        call: &CallIn,
        budget: &Budget,
        events: &EventSink,
        asker: &dyn Asker,
        cancel: &CancellationToken,
    ) -> (ToolOutput, CallState, Option<Stop>) {
        if !self.offers_ask_user() {
            return (
                ToolOutput::error(ask_user::NOT_AVAILABLE),
                CallState::Denied,
                None,
            );
        }
        let asked = match ask_user::check(&call.arguments) {
            Ok(asked) => asked,
            Err(e) => return (ToolOutput::error(e), CallState::Error, None),
        };
        let headers: Vec<&str> = asked.questions.iter().map(|q| q.header.as_str()).collect();
        self.emit_call(
            events,
            call,
            CallState::Waiting,
            Some(headers.join(", ")),
            None,
            None,
        );
        let question = self.question(
            budget,
            ask_user::summary(&asked.questions),
            &ASK_USER_CHOICES,
            QuestionKind::AskUser(Box::new(AskUser {
                call: AskCall {
                    tool: ask_user::NAME.into(),
                    id: call.id.clone(),
                    arguments: call.arguments.clone(),
                },
                questions: asked.questions.clone(),
                context: asked.context,
                text: call.text.clone(),
            })),
        );
        let validate = |answer: &Answer| match answer {
            Answer::Reply { answers } => ask_user::check_answers(&asked.questions, answers),
            _ => Ok(()),
        };
        let stopped = |agent: &Runner| {
            let (text, state) = Stop::Cancelled.not_run(agent.cancel_reason.get().as_deref());
            (ToolOutput::error(text), state, Some(Stop::Cancelled))
        };
        let Some((reply, ())) = wait(&question, events, asker, cancel, validate).await else {
            return stopped(self);
        };
        match reply {
            Reply::NoOne => (
                ToolOutput::error(ask_user::NOT_AVAILABLE),
                CallState::Denied,
                None,
            ),
            Reply::Answer { answer, .. } => match answer {
                Answer::Reply { answers } => (
                    ToolOutput::ok(ask_user::result_text(&asked.questions, &answers)),
                    CallState::Done,
                    None,
                ),
                Answer::Decline => (ToolOutput::ok(ask_user::DECLINED), CallState::Done, None),
                // `cancel`, and choices `wait` rejects.
                _ => stopped(self),
            },
        }
    }

    /// Keeps the report of a `report` call; not permission-checked.
    pub(super) fn report_call(
        &mut self,
        call: &CallIn,
        events: &EventSink,
    ) -> (ToolOutput, CallState, Option<Stop>) {
        if !self.offers_report {
            return (
                ToolOutput::error(report::NOT_AVAILABLE),
                CallState::Error,
                None,
            );
        }
        match report::check(&call.arguments) {
            Ok(reported) => {
                let summary = Some(reported.status.text().to_owned());
                self.emit_call(events, call, CallState::Running, summary, None, None);
                let text = report::result_text(&reported);
                self.report = Some(reported);
                self.reported = true;
                (ToolOutput::ok(text), CallState::Done, None)
            }
            Err(e) => (ToolOutput::error(e), CallState::Error, None),
        }
    }

    /// Reads or stops a background command of this session (RFC 0046);
    /// not checked by permissions: it only touches what this session
    /// started.
    pub(super) async fn command_output_call(
        &mut self,
        call: &CallIn,
        events: &EventSink,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> (ToolOutput, CallState, Option<Stop>) {
        let (id, stop, wait_s) = match tools::jobs::output_args(&call.arguments) {
            Ok(args) => args,
            Err(e) => return (ToolOutput::error(e), CallState::Error, None),
        };
        let summary = Some(if stop {
            format!("{id} stop")
        } else {
            id.clone()
        });
        self.emit_call(events, call, CallState::Running, summary, None, None);
        let jobs = self.env.jobs.clone();
        let output = jobs.output(&id, stop, wait_s, cancel).await;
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

    /// Replaces the task list: checks it, and sends it as `todo_changed`.
    pub(super) fn todo_call(
        &mut self,
        call: &CallIn,
        events: &EventSink,
    ) -> (ToolOutput, CallState, Option<Stop>) {
        if self.env.permissions.todo_denied {
            return (
                ToolOutput::error(todo::NOT_AVAILABLE),
                CallState::Denied,
                None,
            );
        }
        match todo::check(&call.arguments) {
            Ok(items) => {
                let summary = Some(todo::summary(&items));
                self.emit_call(events, call, CallState::Running, summary, None, None);
                let text = todo::result_text(&items);
                events.emit(SessionEvent::TodoChanged { items });
                (ToolOutput::ok(text), CallState::Done, None)
            }
            Err(e) => (ToolOutput::error(e), CallState::Error, None),
        }
    }
}
