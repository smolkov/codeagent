//! Who answers the questions of a turn: the session asks its clients,
//! `codeagent run` asks on the terminal or answers by a policy.

use futures_util::future::BoxFuture;

use crate::events::{Answer, Question, QuestionKind, Reply};

/// Gets decisions for the loop: the session asks its clients, `codeagent run`
/// asks on the terminal or answers by a policy.
pub trait Asker: Send + Sync {
    /// Waits for an answer. The loop stops waiting when the turn is
    /// cancelled, so this need not watch for that.
    fn ask<'a>(&'a self, question: &'a Question) -> BoxFuture<'a, Reply>;

    /// The answer was not accepted; the question stays open and is asked
    /// again.
    fn reject(&self, question: &Question, by: &str, message: &str);
}

/// Answers without asking anyone (`codeagent run` without a terminal, `--yes`,
/// `--no-ask`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyAsker {
    /// Permission questions count as denied.
    Deny,
    /// Permission questions are allowed (`--yes`).
    Allow,
}

impl Asker for PolicyAsker {
    fn ask<'a>(&'a self, question: &'a Question) -> BoxFuture<'a, Reply> {
        let reply = match (&question.kind, self) {
            (QuestionKind::Permission(_), PolicyAsker::Allow) => Reply::Answer {
                answer: Answer::Allow,
                by: "--yes".into(),
            },
            _ => Reply::NoOne,
        };
        Box::pin(async move { reply })
    }

    fn reject(&self, _question: &Question, _by: &str, message: &str) {
        tracing::warn!("policy answer rejected: {message}");
    }
}
