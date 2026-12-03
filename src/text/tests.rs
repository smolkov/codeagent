//! Plain text output: shared helpers; the tests are in the modules below.

use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::config::{Action, Symbols, Tool};
use crate::events::{
    Answer, CallInfo, CallResult, CallState, EndReason, LIMIT_CHOICES, Limit, PERMISSION_CHOICES,
    Permission, Question, QuestionKind, Reply, SessionEvent, ToolCallEvent, TurnEnd, TurnInfo,
};
use crate::permissions::{Decision, PartDecision, Reason};
use crate::tools::{Details, PathDetails};
use crate::turn::Asker;

use super::*;

mod chat;
mod files;
mod lines;
mod questions;

fn call(
    id: &str,
    name: &str,
    state: CallState,
    summary: Option<&str>,
    result: &str,
) -> SessionEvent {
    SessionEvent::ToolCall(ToolCallEvent {
        details: None,
        id: id.into(),
        name: name.into(),
        state,
        summary: summary.map(str::to_owned),
        arguments: json!({"path": "src/x.rs", "command": "rm -rf /"}),
        output: None,
        result: (!result.is_empty()).then(|| CallResult {
            text: result.into(),
            is_error: state != CallState::Done,
        }),
    })
}

fn end(reason: EndReason) -> SessionEvent {
    SessionEvent::TurnEnd(TurnEnd {
        reason,
        requests: 1,
        tool_calls: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
    })
}

fn render(events: &[SessionEvent], unicode: bool) -> (String, Option<String>) {
    let mut r = Renderer::new(unicode);
    let text: String = events.iter().map(|e| r.event(e)).collect();
    (text, r.answer().map(str::to_owned))
}

fn path(p: &str) -> PathDetails {
    PathDetails {
        written: p.into(),
        resolved: p.into(),
        area: "workspace".into(),
    }
}

fn permission(details: Details, proposals: Vec<Vec<String>>) -> Question {
    Question {
        id: "q1".into(),
        session: Default::default(),
        opened: 0,
        turn: TurnInfo {
            number: 1,
            requests: 1,
            tool_calls: 1,
        },
        summary: "write_file: a.txt (2 lines)".into(),
        choices: PERMISSION_CHOICES.to_vec(),
        kind: QuestionKind::Permission(Box::new(Permission {
            call: CallInfo {
                tool: Tool::WriteFile,
                id: "c1".into(),
                arguments: json!({}),
            },
            details,
            reason: Reason::Default {
                tool: Tool::WriteFile,
            },
            reason_text: "default for write_file".into(),
            proposals,
            text: Some("I will write it.\nThen test.".into()),
        })),
    }
}

fn new_file(lines: usize) -> Details {
    let content: Vec<String> = (1..=lines).map(|i| format!("line {i}")).collect();
    Details::WriteFile {
        path: path("a.txt"),
        exists: false,
        content: Some(crate::tools::Text::new(content.join("\n"))),
        diff: None,
        lines,
        created_dirs: vec![],
    }
}

/// A writer the test can read back.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Shared {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

async fn answer(question: &Question, input: &str) -> (Reply, String) {
    let out = Shared::default();
    let asker = LineAsker::new(
        Box::new(Cursor::new(input.to_owned())),
        Box::new(out.clone()),
        "~/ws".into(),
        true,
    );
    let reply = asker.ask(question).await;
    (reply, out.text())
}

fn answered(answer: Answer) -> Reply {
    Reply::Answer {
        answer,
        by: "terminal".into(),
    }
}
