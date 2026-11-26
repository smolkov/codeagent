//! What `move_file` and `delete_file` share (see `spec/tools-files.md`,
//! "move_file", "delete_file"; RFC 0046): the entries below a directory,
//! walked without following links, and the permission check of every path
//! they touch.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{Action, Tool};
use crate::permissions::{Area, Decision, Resolved};

use super::{Env, Failure};

/// The most entries below a directory that is moved or deleted.
pub const MAX_ENTRIES: usize = 1000;

/// Entries listed in a question.
pub const LISTED: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Link,
}

impl Kind {
    /// `file`, `directory`, `link`: for questions.
    pub fn name(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dir => "directory",
            Kind::Link => "link",
        }
    }

    pub fn of(meta: &fs::Metadata) -> Kind {
        let kind = meta.file_type();
        if kind.is_symlink() {
            Kind::Link
        } else if kind.is_dir() {
            Kind::Dir
        } else {
            Kind::File
        }
    }
}

/// A path and what lies below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub kind: Kind,
    /// Below a directory, in name order, depth first; empty otherwise.
    pub entries: Vec<(PathBuf, Kind)>,
}

/// The tree at `path`, which must exist; links are entries, not followed.
pub fn walk(path: &Resolved) -> Result<Tree, Failure> {
    let shown = path.display();
    let meta = match fs::symlink_metadata(&path.abs) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("not found: {shown}").into());
        }
        Err(e) => return Err(format!("{shown}: {e}").into()),
    };
    let kind = Kind::of(&meta);
    let mut entries = Vec::new();
    if kind == Kind::Dir {
        below(&path.abs, &shown, &mut entries)?;
    }
    Ok(Tree { kind, entries })
}

fn below(dir: &Path, shown: &str, out: &mut Vec<(PathBuf, Kind)>) -> Result<(), Failure> {
    let read = fs::read_dir(dir).map_err(|e| Failure::Error(format!("{}: {e}", dir.display())))?;
    let mut names: Vec<(PathBuf, Kind)> = Vec::new();
    for entry in read {
        let entry = entry.map_err(|e| Failure::Error(format!("{}: {e}", dir.display())))?;
        let meta = fs::symlink_metadata(entry.path())
            .map_err(|e| Failure::Error(format!("{}: {e}", entry.path().display())))?;
        names.push((entry.path(), Kind::of(&meta)));
    }
    names.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, kind) in names {
        if out.len() >= MAX_ENTRIES {
            return Err(format!(
                "{shown} has more than {MAX_ENTRIES} entries; use run_command for a directory this large"
            )
            .into());
        }
        out.push((path.clone(), kind));
        if kind == Kind::Dir {
            below(&path, shown, out)?;
        }
    }
    Ok(())
}

/// The root of the workspace, of an extra directory or of the scratch
/// directory: never moved or deleted.
pub fn is_root(path: &Resolved) -> bool {
    match &path.area {
        Area::Workspace(rel) | Area::Extra { rel, .. } => rel.as_os_str().is_empty(),
        Area::Outside => false,
    }
}

/// Checks one path with `tool`'s rules and, for a path whose content is
/// moved or removed (`source`), with the `read_file` rules too. A deny is
/// the call's failure, naming the path when it is not the one the model
/// gave.
pub struct Checks<'a> {
    env: &'a Env,
    tool: Tool,
    /// The strictest decision so far, the first of its action.
    decision: Decision,
}

impl<'a> Checks<'a> {
    /// Starts with the path the model named first.
    pub fn new(
        env: &'a Env,
        tool: Tool,
        first: &Resolved,
        source: bool,
    ) -> Result<Checks<'a>, Failure> {
        let decision = env.checker().check_path(tool, first);
        let mut checks = Checks {
            env,
            tool,
            decision,
        };
        checks.path(first, source, true)?;
        Ok(checks)
    }

    pub fn path(&mut self, path: &Resolved, source: bool, named: bool) -> Result<(), Failure> {
        let checker = self.env.checker();
        let mut decisions = vec![checker.check_path(self.tool, path)];
        if source {
            decisions.push(checker.check_path(Tool::ReadFile, path));
        }
        for decision in decisions {
            if decision.action == Action::Deny {
                let denial = decision.denial();
                return Err(Failure::Denied(if named {
                    denial
                } else {
                    format!("{}: {denial}", path.display())
                }));
            }
            if decision.action > self.decision.action {
                self.decision = decision;
            }
        }
        Ok(())
    }

    /// Every entry of `tree` below `from` and, for a move, where it lands
    /// below `to`.
    pub fn entries(
        &mut self,
        tree: &Tree,
        from: &Resolved,
        to: Option<&Resolved>,
    ) -> Result<(), Failure> {
        for (abs, _) in &tree.entries {
            let here = self.env.workspace.locate(abs);
            self.path(&here, true, false)?;
            if let Some(to) = to
                && let Ok(rel) = abs.strip_prefix(&from.abs)
            {
                let there = self.env.workspace.locate(&to.abs.join(rel));
                self.path(&there, false, false)?;
            }
        }
        Ok(())
    }

    /// The decision of the call: the strictest one.
    pub fn decision(self) -> Decision {
        self.decision
    }
}

/// The action for all paths of a prepared call again, with other rules
/// (the rules "always" would add).
pub fn recheck(
    env: &Env,
    tool: Tool,
    from: &Resolved,
    to: Option<&Resolved>,
    tree: &Tree,
) -> Action {
    let all = || -> Result<Decision, Failure> {
        let mut checks = Checks::new(env, tool, from, true)?;
        if let Some(to) = to {
            checks.path(to, false, true)?;
        }
        checks.entries(tree, from, to)?;
        Ok(checks.decision())
    };
    all().map_or(Action::Deny, |d| d.action)
}

/// Entries for a question: the first [`LISTED`], relative to the
/// workspace, with `/` after a directory.
pub fn listed(env: &Env, tree: &Tree) -> Vec<String> {
    tree.entries
        .iter()
        .take(LISTED)
        .map(|(abs, kind)| {
            let shown = env.workspace.locate(abs).display();
            if *kind == Kind::Dir {
                format!("{shown}/")
            } else {
                shown
            }
        })
        .collect()
}
