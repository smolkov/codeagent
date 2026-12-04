//! The agent loop against a scripted provider, with tools in a temporary
//! workspace: the fixture and the script helpers; the tests by topic.

mod agents;
mod ask_user;
mod basic;
mod cancel;
mod errors;
mod images;
mod limits;
mod lsp;
mod permissions;
mod report;
mod requests;
mod secrets;
mod todo;

use std::collections::VecDeque;
use std::fs;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::future::{self, BoxFuture};
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};

use crate::config::permissions::parse_for_test;
use crate::permissions::{SessionRules, Workspace};
use crate::provider::{Event, EventStream, Message};

use super::*;
use crate::config::{Action, Limits, Model};
use crate::events::{
    ASK_USER_CHOICES, Answer, CallState, Closed, EndReason, EventSink, LIMIT_CHOICES,
    LSP_START_CHOICES, Limit, PERMISSION_CHOICES, Question, QuestionKind, Reply, SessionEvent,
    State, TurnEnd,
};
use crate::provider::{Block, ErrorKind, Provider, ProviderError, Request, Role, StopReason};
use crate::tools::Env;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// A known secret value of the test sessions (RFC 0030).
const TEST_SECRET: &str = "test-secret-value-0001";

const CONFIG: &str = r#"
[permissions]
run_command = "ask"

[permissions.allow]
run_command = ["echo", "sleep"]

[permissions.deny]
run_command = ["rm"]
"#;

/// One answer of the script.
enum Step {
    Events(Vec<Result<Event, ProviderError>>),
    /// These events, then nothing until the request is cancelled.
    Hang(Vec<Result<Event, ProviderError>>),
}

#[derive(Default)]
struct Script {
    steps: Mutex<VecDeque<Step>>,
    requests: Mutex<Vec<Request>>,
}

impl Provider for Script {
    fn stream(&self, request: Request, cancel: CancellationToken) -> EventStream {
        self.requests.lock().unwrap().push(request);
        match self.steps.lock().unwrap().pop_front() {
            Some(Step::Events(events)) => stream::iter(events).boxed(),
            Some(Step::Hang(events)) => stream::iter(events)
                .chain(stream::once(async move {
                    cancel.cancelled().await;
                    Err(ProviderError::cancelled())
                }))
                .boxed(),
            None => stream::iter([Err(ProviderError::protocol("script: no more answers"))]).boxed(),
        }
    }
}

/// What the test asker does when asked.
enum Act {
    Answer(Answer),
    NoOne,
    /// Cancels the turn and never answers.
    CancelTurn(CancellationToken),
}

#[derive(Default)]
struct TestAsker {
    acts: Mutex<VecDeque<Act>>,
    asked: Mutex<Vec<Question>>,
    rejected: Mutex<Vec<String>>,
}

impl TestAsker {
    fn new(acts: Vec<Act>) -> TestAsker {
        TestAsker {
            acts: Mutex::new(acts.into()),
            ..TestAsker::default()
        }
    }

    fn answers(answers: Vec<Answer>) -> TestAsker {
        TestAsker::new(answers.into_iter().map(Act::Answer).collect())
    }

    fn asked(&self) -> Vec<Question> {
        self.asked.lock().unwrap().clone()
    }

    fn rejected(&self) -> Vec<String> {
        self.rejected.lock().unwrap().clone()
    }
}

impl Asker for TestAsker {
    fn ask<'a>(&'a self, question: &'a Question) -> BoxFuture<'a, Reply> {
        self.asked.lock().unwrap().push(question.clone());
        let act = self.acts.lock().unwrap().pop_front();
        match act {
            Some(Act::Answer(answer)) => Box::pin(future::ready(Reply::Answer {
                answer,
                by: "test".into(),
            })),
            Some(Act::NoOne) => Box::pin(future::ready(Reply::NoOne)),
            Some(Act::CancelTurn(token)) => {
                token.cancel();
                Box::pin(future::pending())
            }
            None => panic!("unexpected question: {}", question.summary),
        }
    }

    fn reject(&self, _question: &Question, by: &str, message: &str) {
        assert_eq!(by, "test");
        self.rejected.lock().unwrap().push(message.to_owned());
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    script: Arc<Script>,
    agent: Runner,
}

impl Fixture {
    fn new(steps: Vec<Step>) -> Fixture {
        Fixture::with_limits(steps, Limits::default())
    }

    fn with_limits(steps: Vec<Step>, limits: Limits) -> Fixture {
        Fixture::build(steps, limits, None, false)
    }

    /// With language servers (RFC 0019).
    fn with_lsp(steps: Vec<Step>, lsp: crate::tools::lsp::LspEnv) -> Fixture {
        Fixture::build(steps, Limits::default(), Some(Arc::new(lsp)), false)
    }

    /// With a scratch directory (RFC 0029), at `<tmp>/run/sessions/s1/tmp`.
    fn with_scratch(steps: Vec<Step>) -> Fixture {
        Fixture::build(steps, Limits::default(), None, true)
    }

    fn build(
        steps: Vec<Step>,
        limits: Limits,
        lsp: Option<Arc<crate::tools::lsp::LspEnv>>,
        scratch: bool,
    ) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        let mut workspace = Workspace::new(&root, &[], None).unwrap();
        if scratch {
            let runtime = tmp.path().canonicalize().unwrap().join("run");
            workspace = workspace.with_scratch(crate::scratch::Scratch::new(&runtime, "s1"));
        }
        let root = workspace.root().to_path_buf();
        let script = Arc::new(Script {
            steps: Mutex::new(steps.into()),
            ..Script::default()
        });
        let system = system_prompt(&workspace, "2026-11-01");
        let agent = Runner::new(Setup {
            provider: script.clone(),
            model: Model {
                name: "m".into(),
                id: "model-1".into(),
                display_name: "Model One".into(),
                context_window: 200_000,
                max_output_tokens: Some(1000),
                temperature: None,
                images: true,
                kind: crate::config::ModelKind::Chat,
            },
            model_name: "test/m".into(),
            limits,
            history: crate::config::HistorySettings::default(),
            env: Env {
                permissions: Arc::new(parse_for_test(CONFIG, None)),
                session: Arc::new(SessionRules::default()),
                workspace: Arc::new(workspace),
                lsp,
                jobs: Arc::default(),
                images: None,
            },
            system,
            can_ask: true,
            secrets: Some(Arc::new(crate::secrets::Redactor::new(
                &crate::config::SecretsSettings::default(),
                vec![("env TEST_TOKEN".into(), TEST_SECRET.into())],
            ))),
        });
        Fixture {
            _tmp: tmp,
            root,
            script,
            agent,
        }
    }

    fn write(&self, rel: &str, content: &str) {
        fs::write(self.root.join(rel), content).unwrap();
    }

    async fn turn(&mut self, message: &str, asker: &dyn Asker) -> (TurnEnd, Vec<SessionEvent>) {
        self.turn_with(message, asker, CancellationToken::new())
            .await
    }

    async fn turn_with(
        &mut self,
        message: &str,
        asker: &dyn Asker,
        cancel: CancellationToken,
    ) -> (TurnEnd, Vec<SessionEvent>) {
        self.turn_input(UserInput::from(message), asker, cancel)
            .await
    }

    async fn turn_input(
        &mut self,
        input: UserInput,
        asker: &dyn Asker,
        cancel: CancellationToken,
    ) -> (TurnEnd, Vec<SessionEvent>) {
        let (sink, mut rx) = EventSink::channel();
        let end = self.agent.run_turn(input, &sink, asker, cancel).await;
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        check_history(self.agent.history().messages());
        for request in self.script.requests.lock().unwrap().iter() {
            check_request(&request.messages);
        }
        (end, events)
    }

    fn messages(&self) -> Vec<Message> {
        self.agent.history().messages().to_vec()
    }

    fn requests(&self) -> Vec<Request> {
        self.script.requests.lock().unwrap().clone()
    }
}

/// Every tool call has exactly one result, in the next message, in order.
fn check_history(messages: &[Message]) {
    for (i, message) in messages.iter().enumerate() {
        let calls: Vec<&str> = message
            .content
            .iter()
            .filter_map(|b| match b {
                Block::ToolCall { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        if calls.is_empty() {
            continue;
        }
        assert_eq!(message.role, Role::Assistant);
        let next = messages
            .get(i + 1)
            .unwrap_or_else(|| panic!("calls {calls:?} have no results"));
        assert_eq!(next.role, Role::User);
        let results: Vec<&str> = next
            .content
            .iter()
            .filter_map(|b| match b {
                Block::ToolResult { call_id, .. } => Some(call_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(results, calls, "results of message {i}");
    }
}

/// A request never ends with calls that have no results.
fn check_request(messages: &[Message]) {
    check_history(messages);
    if let Some(last) = messages.last() {
        assert_eq!(last.role, Role::User, "a request ends with a user message");
    }
}

// Script helpers.

fn text(t: &str) -> Result<Event, ProviderError> {
    Ok(Event::TextDelta { text: t.into() })
}

fn call(id: &str, name: &str, arguments: Value) -> Vec<Result<Event, ProviderError>> {
    vec![
        Ok(Event::ToolCallStart {
            id: id.into(),
            name: name.into(),
        }),
        Ok(Event::ToolCallArgsDelta {
            id: id.into(),
            json: arguments.to_string(),
        }),
        Ok(Event::ToolCallEnd {
            id: id.into(),
            arguments,
            signature: None,
        }),
    ]
}

fn done(stop_reason: StopReason) -> Vec<Result<Event, ProviderError>> {
    vec![
        Ok(Event::Usage {
            input_tokens: 100,
            output_tokens: 10,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        }),
        Ok(Event::Done { stop_reason }),
    ]
}

/// An answer with only text.
fn say(t: &str) -> Step {
    let mut events = vec![text(t)];
    events.extend(done(StopReason::EndTurn));
    Step::Events(events)
}

/// An answer with tool calls: `(id, tool, arguments)`.
fn calls(list: &[(&str, &str, Value)]) -> Step {
    let mut events = Vec::new();
    for (id, name, arguments) in list {
        events.extend(call(id, name, arguments.clone()));
    }
    events.extend(done(StopReason::ToolUse));
    Step::Events(events)
}

fn results(message: &Message) -> Vec<(String, bool)> {
    message
        .content
        .iter()
        .filter_map(|b| match b {
            Block::ToolResult {
                content, is_error, ..
            } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

fn last_results(f: &Fixture) -> Vec<(String, bool)> {
    let messages = f.messages();
    let last = messages
        .iter()
        .rev()
        .find(|m| m.role == Role::User && !results(m).is_empty())
        .unwrap();
    results(last)
}

/// The final state of each call, by id, in order.
fn final_states(events: &[SessionEvent]) -> Vec<(String, CallState)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolCall(c) if c.state.is_final() => Some((c.id.clone(), c.state)),
            _ => None,
        })
        .collect()
}

fn notices(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn read_call(id: &str) -> Step {
    calls(&[(id, "list_files", json!({}))])
}

fn no_questions() -> TestAsker {
    TestAsker::default()
}
