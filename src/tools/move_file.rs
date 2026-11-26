//! `move_file` (see `spec/tools-files.md`, "move_file"; RFC 0046).

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::Tool;
use crate::permissions::{Resolved, move_proposals};

use super::output::{ToolOutput, plural};
use super::question::{Details, PathDetails};
use super::tree::{self, Checks, Kind, Tree};
use super::{Call, Env, Failure, Op as AnyOp};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    from: String,
    to: String,
    overwrite: Option<bool>,
}

#[derive(Debug)]
pub struct Op {
    pub from: Resolved,
    pub to: Resolved,
    /// `from` as it was when the call was prepared.
    tree: Tree,
    /// What was at `to`: nothing, or a file or link that is replaced.
    replaced: Option<Kind>,
    dirs: Vec<PathBuf>,
}

pub(super) fn prepare(env: &Env, args: Result<Args, Failure>) -> Result<Call, Failure> {
    let args = args?;
    let from = env.workspace.resolve_entry(&args.from);
    let to = env.workspace.resolve_entry(&args.to);
    let mut checks = Checks::new(env, Tool::MoveFile, &from, true)?;
    checks.path(&to, false, true)?;
    let (shown_from, shown_to) = (from.display(), to.display());
    if tree::is_root(&from) || tree::is_root(&to) {
        return Err(format!(
            "{} is the root of the workspace or an extra directory; it cannot be moved",
            if tree::is_root(&from) {
                &shown_from
            } else {
                &shown_to
            }
        )
        .into());
    }
    if from.abs == to.abs {
        return Err("from and to are the same path".to_owned().into());
    }
    let tree = tree::walk(&from)?;
    if tree.kind == Kind::Dir && to.abs.starts_with(&from.abs) {
        return Err(format!("cannot move {shown_from} into itself").into());
    }
    let overwrite = args.overwrite.unwrap_or(false);
    let replaced = match fs::symlink_metadata(&to.abs) {
        Ok(meta) => {
            let kind = Kind::of(&meta);
            if kind == Kind::Dir {
                return Err(format!(
                    "{shown_to} is a directory; to is the new path, e.g. {shown_to}/{}",
                    from.abs
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                )
                .into());
            }
            if !overwrite {
                return Err(format!("{shown_to} exists; set overwrite to replace it").into());
            }
            if tree.kind == Kind::Dir {
                return Err(format!(
                    "{shown_to} is a {}; a directory cannot replace it",
                    kind.name()
                )
                .into());
            }
            Some(kind)
        }
        Err(_) => None,
    };
    let dirs = missing_dirs(env, &to.abs)?;
    let device = |p: &Path| fs::symlink_metadata(p).ok().map(|m| m.dev());
    let to_parent = dirs
        .first()
        .and_then(|d| d.parent())
        .or_else(|| to.abs.parent());
    if let (Some(a), Some(b)) = (device(&from.abs), to_parent.and_then(device))
        && a != b
    {
        return Err("cannot move across file systems; copy with run_command"
            .to_owned()
            .into());
    }
    checks.entries(&tree, &from, Some(&to))?;
    let entries = tree.entries.len();
    let summary = if tree.kind == Kind::Dir {
        format!(
            "{shown_from} → {shown_to} ({})",
            plural(entries, "entry", "entries")
        )
    } else {
        format!("{shown_from} → {shown_to}")
    };
    Ok(Call {
        summary,
        details: Details::MoveFile {
            from: PathDetails::new(&args.from, &from),
            to: PathDetails::new(&args.to, &to),
            kind: tree.kind.name().to_owned(),
            entries,
            listed: tree::listed(env, &tree),
            replaces: replaced.is_some(),
            created_dirs: dirs
                .iter()
                .map(|d| env.workspace.locate(d).display())
                .collect(),
        },
        proposals: move_proposals(Tool::MoveFile, &from, &to, tree.kind == Kind::Dir),
        decision: checks.decision(),
        denial: None,
        op: AnyOp::Move(Op {
            from,
            to,
            tree,
            replaced,
            dirs,
        }),
    })
}

/// The parents of `path` that do not exist yet, outermost first; a parent
/// that is a file is an error.
pub(super) fn missing_dirs(env: &Env, path: &Path) -> Result<Vec<PathBuf>, Failure> {
    let mut dirs = Vec::new();
    let mut parent = path.parent();
    while let Some(dir) = parent {
        match fs::metadata(dir) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                let shown = env.workspace.locate(dir).display();
                return Err(format!("{shown} is a file, not a directory").into());
            }
            Err(_) => dirs.push(dir.to_path_buf()),
        }
        parent = dir.parent();
    }
    dirs.reverse();
    Ok(dirs)
}

impl Op {
    pub(super) fn recheck(&self, env: &Env) -> crate::config::Action {
        tree::recheck(env, Tool::MoveFile, &self.from, Some(&self.to), &self.tree)
    }

    pub fn run(self) -> ToolOutput {
        let (from, to) = (self.from.display(), self.to.display());
        match tree::walk(&self.from) {
            Ok(now) if now == self.tree => {}
            _ => return ToolOutput::error(format!("{from} changed while waiting for permission")),
        }
        let now = fs::symlink_metadata(&self.to.abs)
            .ok()
            .map(|m| Kind::of(&m));
        if now != self.replaced {
            return ToolOutput::error(format!("{to} changed while waiting for permission"));
        }
        for dir in &self.dirs {
            if let Err(e) = fs::create_dir_all(dir) {
                return ToolOutput::error(format!("{}: {e}", dir.display()));
            }
        }
        if let Err(e) = fs::rename(&self.from.abs, &self.to.abs) {
            if e.kind() == std::io::ErrorKind::CrossesDevices {
                return ToolOutput::error("cannot move across file systems; copy with run_command");
            }
            return ToolOutput::error(format!("moving {from} to {to}: {e}"));
        }
        let replaced = if self.replaced.is_some() {
            format!(", replacing the old {to}")
        } else {
            String::new()
        };
        match self.tree.kind {
            Kind::Dir => ToolOutput::ok(format!(
                "moved directory {from} to {to} ({}){replaced}",
                plural(self.tree.entries.len(), "entry", "entries")
            )),
            Kind::Link => ToolOutput::ok(format!("moved link {from} to {to}{replaced}")),
            Kind::File => ToolOutput::ok(format!("moved {from} to {to}{replaced}")),
        }
    }
}
