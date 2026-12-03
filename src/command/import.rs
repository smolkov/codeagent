//! `codeagent import` (see `spec/command.md`).

use std::path::PathBuf;

use clap::{Args, ValueHint};

use super::{Context, Execute};
use crate::client::{unexpected, with_client};
use crate::error::{Error, Result};
use crate::output::write_stdout;
use crate::protocol::{Payload, Request};

#[derive(Debug, Args)]
pub struct Import {
    /// File written by `codeagent export`.
    #[arg(value_hint = ValueHint::FilePath)]
    pub file: PathBuf,
    /// Session name. Default: the name in the file, made unique.
    #[arg(long)]
    pub name: Option<String>,
}

impl Execute for Import {
    fn name(&self) -> &'static str {
        "import"
    }

    fn run(&self, ctx: &Context) -> Result<()> {
        let path =
            std::path::absolute(&self.file).map_err(Error::io(self.file.display().to_string()))?;
        let request = Request::Import {
            path,
            name: self.name.clone(),
        };
        let (name, rules, skills, queued, agent_rules) = with_client(ctx, true, async |client| {
            match client.request(request).await? {
                Payload::Imported {
                    session,
                    dropped_rules,
                    dropped_skills,
                    dropped_queued,
                    dropped_agent_rules,
                } => Ok((
                    session.name,
                    dropped_rules,
                    dropped_skills,
                    dropped_queued,
                    dropped_agent_rules,
                )),
                other => Err(unexpected(&other)),
            }
        })?;
        for rule in rules {
            crate::output::note(&format!(
                "left out the session rule {} (rules are not imported)",
                crate::text::safe::terminal(&rule)
            ));
        }
        for skill in skills {
            crate::output::note(&format!(
                "left out the skill {} (skills are not imported)",
                crate::text::safe::terminal(&skill)
            ));
        }
        match queued {
            0 => {}
            1 => {
                crate::output::note("left out 1 queued message (queued messages are not imported)")
            }
            n => crate::output::note(&format!(
                "left out {n} queued messages (queued messages are not imported)"
            )),
        }
        match agent_rules {
            0 => {}
            n => crate::output::note(&format!(
                "left out {n} allow rule{} of the session's agent (an imported agent may only make permissions stricter)",
                if n == 1 { "" } else { "s" }
            )),
        }
        write_stdout(&format!("{name}\n"))
    }
}
