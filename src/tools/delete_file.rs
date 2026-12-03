//! `delete_file` (see `spec/tools-files.md`, "delete_file"; RFC 0046).

use std::fs;

use serde::Deserialize;

use crate::config::Tool;
use crate::permissions::{Resolved, path_proposals};

use super::output::{ToolOutput, plural};
use super::question::{Details, PathDetails};
use super::tree::{self, Checks, Kind, Tree};
use super::{Call, Env, Failure, Op as AnyOp};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    path: String,
    recursive: Option<bool>,
}

#[derive(Debug)]
pub struct Op {
    pub path: Resolved,
    /// The path as it was when the call was prepared.
    tree: Tree,
}

pub(super) fn prepare(env: &Env, args: Result<Args, Failure>) -> Result<Call, Failure> {
    let args = args?;
    let path = env.workspace.resolve_entry(&args.path);
    let mut checks = Checks::new(env, Tool::DeleteFile, &path, true)?;
    let shown = path.display();
    if tree::is_root(&path) {
        return Err(format!(
            "{shown} is the root of the workspace or an extra directory; it cannot be deleted"
        )
        .into());
    }
    let tree = tree::walk(&path)?;
    let entries = tree.entries.len();
    if tree.kind == Kind::Dir && entries > 0 && !args.recursive.unwrap_or(false) {
        return Err(format!(
            "{shown} is a directory with {}; set recursive to delete it with all of them",
            plural(entries, "entry", "entries")
        )
        .into());
    }
    checks.entries(&tree, &path, None)?;
    let summary = if tree.kind == Kind::Dir {
        format!("{shown} ({})", plural(entries, "entry", "entries"))
    } else {
        shown
    };
    Ok(Call {
        summary,
        details: Details::DeleteFile {
            path: PathDetails::new(&args.path, &path),
            kind: tree.kind.name().to_owned(),
            entries,
            listed: tree::listed(env, &tree),
        },
        proposals: path_proposals(Tool::DeleteFile, &path),
        decision: checks.decision(),
        denial: None,
        op: AnyOp::Delete(Op { path, tree }),
    })
}

impl Op {
    pub(super) fn recheck(&self, env: &Env) -> crate::config::Action {
        tree::recheck(env, Tool::DeleteFile, &self.path, None, &self.tree)
    }

    pub fn run(self) -> ToolOutput {
        let shown = self.path.display();
        match tree::walk(&self.path) {
            Ok(now) if now == self.tree => {}
            _ => return ToolOutput::error(format!("{shown} changed while waiting for permission")),
        }
        // `remove_dir_all` does not follow links inside the directory.
        let removed = match self.tree.kind {
            Kind::Dir => fs::remove_dir_all(&self.path.abs),
            Kind::File | Kind::Link => fs::remove_file(&self.path.abs),
        };
        if let Err(e) = removed {
            return ToolOutput::error(format!("deleting {shown}: {e}"));
        }
        match self.tree.kind {
            Kind::Dir => ToolOutput::ok(format!(
                "deleted directory {shown} ({})",
                plural(self.tree.entries.len(), "entry", "entries")
            )),
            Kind::Link => ToolOutput::ok(format!("deleted link {shown}")),
            Kind::File => ToolOutput::ok(format!("deleted {shown}")),
        }
    }
}
