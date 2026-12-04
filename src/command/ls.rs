//! `codeagent ls` (see `spec/command.md`).

use clap::Args;
use serde_json::{Value, json};

use super::{Context, Execute};
use crate::client::with_client;
use crate::clock::now_secs;
use crate::error::Result;
use crate::events::QuestionKind;
use crate::output::write_stdout;
use crate::protocol::SessionInfo;
use crate::text::sessions::{state_name, table};

#[derive(Debug, Args)]
pub struct Ls {
    /// Print a JSON array instead of the table.
    #[arg(long)]
    pub json: bool,
}

impl Execute for Ls {
    fn name(&self) -> &'static str {
        "ls"
    }

    fn run(&self, ctx: &Context) -> Result<()> {
        let sessions = with_client(ctx, true, async |client| client.list().await)?;
        let text = if self.json {
            let list: Vec<Value> = sessions.iter().map(json_of).collect();
            format!("{}\n", Value::Array(list))
        } else {
            let unicode =
                crate::text::Terminal::detect(super::chat::symbols(ctx), &ctx.startup).unicode;
            table(&sessions, now_secs(), unicode)
        };
        if sessions.is_empty() && !self.json {
            return Ok(());
        }
        write_stdout(&text)
    }
}

fn json_of(s: &SessionInfo) -> Value {
    let question = s.question.as_ref().map(|q| {
        json!({
            "id": q.id,
            "kind": match q.kind {
                QuestionKind::Permission(_) => "permission",
                QuestionKind::Limit(_) => "limit",
                QuestionKind::AskUser(_) => "ask_user",
            },
            "summary": q.summary,
        })
    });
    json!({
        "name": s.name,
        "workspace": s.path,
        "model": s.model,
        "agent": s.agent,
        "state": state_name(s.state),
        "created": s.created,
        "queued": s.queued,
        "question": question,
        "input_tokens": s.usage.input_tokens,
        "output_tokens": s.usage.output_tokens,
        "cache_read_tokens": s.usage.cache_read_tokens,
        "tmp": s.tmp,
        "git": s.git.as_ref().map(|g| json!({
            "branch": crate::git::clean(&g.branch),
            "detached": g.detached,
            "ahead": g.ahead,
            "behind": g.behind,
            "operation": g.operation.map(crate::protocol::GitOperation::name),
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{GitInfo, GitOperation};

    fn session() -> SessionInfo {
        SessionInfo {
            id: 1,
            name: "s".into(),
            workspace: "~/ws".into(),
            path: "/home/u/ws".into(),
            model: "anthropic/sonnet".into(),
            state: crate::events::State::Idle,
            created: 0,
            updated: 0,
            turns: 0,
            queued: 0,
            question: None,
            usage: Default::default(),
            tmp: None,
            running: None,
            git: None,
            agent: "build".into(),
        }
    }

    #[test]
    fn git_in_json() {
        assert_eq!(json_of(&session())["git"], Value::Null);
        let mut s = session();
        s.git = Some(GitInfo {
            branch: "main".into(),
            detached: false,
            ahead: Some(2),
            behind: None,
            operation: Some(GitOperation::CherryPick),
        });
        assert_eq!(
            json_of(&s)["git"],
            json!({
                "branch": "main",
                "detached": false,
                "ahead": 2,
                "behind": null,
                "operation": "cherry-pick",
            })
        );
    }
}
