//! `codeagent agents`: list the agents a workspace would find (see
//! `spec/command.md`, "codeagent agents", and `spec/agents.md`).

use std::path::PathBuf;

use clap::{Args, ValueHint};

use super::{Context, Execute};
use crate::error::Result;
use crate::output::{note, write_stdout};
use crate::protocol::AgentsInfo;
use crate::text::agents::table;
use crate::text::safe::terminal;

#[derive(Debug, Args)]
pub struct Agents {
    /// Workspace. Default: the current directory.
    #[arg(short = 'C', value_name = "DIR", value_hint = ValueHint::DirPath)]
    pub dir: Option<PathBuf>,
    /// Print a JSON object instead of the list.
    #[arg(long)]
    pub json: bool,
}

impl Execute for Agents {
    fn name(&self) -> &'static str {
        "agents"
    }

    fn run(&self, ctx: &Context) -> Result<()> {
        let workspace = ctx.workspace(self.dir.as_deref())?;
        let options = ctx.load_options(workspace.clone());
        let config = crate::config::load(&options)?;
        let found = crate::agents::find_for(&config, &workspace, &options.env);
        let home = options.env.home.as_deref();
        let mut info = AgentsInfo::new(&found, None, home);
        if self.json {
            // Absolute paths: no home to shorten them with.
            info.home = None;
            let text = serde_json::to_string_pretty(&info).unwrap_or_default();
            return write_stdout(&format!("{text}\n"));
        }
        // Names, descriptions and paths may come from a repository: no
        // escape sequences reach the terminal.
        for warning in &info.warnings {
            note(&format!("warning: {}", terminal(warning)));
        }
        write_stdout(&table(&info, &workspace, false))
    }
}
