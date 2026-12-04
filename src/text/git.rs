//! The git state of a workspace as text (RFC 0050): `main ↑2 ↓1`,
//! `main (rebase)`, `@a1b2c3d`; for the session row, `codeagent ls` and
//! the status box.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::protocol::{GitInfo, SessionStatus};
use crate::text::status::{Options, Section, row, warn};

/// The most cells of a branch name.
pub const NAME_CELLS: usize = 32;

/// The pieces of the git part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitText {
    /// The branch, cut to [`NAME_CELLS`], or `@` and the short commit.
    pub branch: String,
    /// `↑2 ↓1` (ASCII `^2 v1`); `None` when both are zero or absent.
    pub counts: Option<String>,
    /// `(rebase)`.
    pub operation: Option<String>,
}

impl GitText {
    pub fn new(info: &GitInfo, unicode: bool) -> GitText {
        let name = crate::git::clean(&info.branch);
        let branch = if info.detached {
            format!("@{}", cut_cells(&name, NAME_CELLS, unicode))
        } else {
            cut_cells(&name, NAME_CELLS, unicode)
        };
        GitText {
            branch,
            counts: counts(info.ahead, info.behind, unicode),
            operation: info.operation.map(|o| format!("({})", o.name())),
        }
    }

    /// All pieces, with spaces between them: `main ↑2 ↓1 (rebase)`.
    pub fn label(&self) -> String {
        let mut text = self.branch.clone();
        for piece in [&self.counts, &self.operation].into_iter().flatten() {
            text.push(' ');
            text.push_str(piece);
        }
        text
    }
}

/// The Git section of the status (`spec/tui-status.md`, "Status box"):
/// the branch against its upstream, an operation in progress, when it was
/// read; one line with the reason when there is no state. `None` for a
/// saved session.
pub fn section(status: &SessionStatus, options: &Options<'_>) -> Option<Section> {
    let extra = status.git.as_ref()?;
    let Some(info) = &status.session.git else {
        return Some(Section {
            title: "Git".to_owned(),
            head: extra
                .reason
                .clone()
                .unwrap_or_else(|| "not read yet".to_owned()),
            rows: Vec::new(),
        });
    };
    let text = GitText::new(info, options.unicode);
    let mut branch = text.branch;
    if let Some(counts) = &text.counts {
        branch.push_str("  ");
        branch.push_str(counts);
    }
    if info.detached {
        branch.push_str("  detached");
    } else {
        match (&extra.upstream, &text.counts) {
            (Some(upstream), Some(_)) => {
                branch.push_str(&format!(" against {}", crate::git::clean(upstream)));
            }
            (Some(upstream), None) => {
                branch.push_str(&format!("  in step with {}", crate::git::clean(upstream)));
            }
            (None, _) => branch.push_str("  no upstream"),
        }
    }
    let mut rows = vec![row("branch", branch)];
    if let Some(operation) = info.operation {
        rows.push(warn("in progress", operation.name()));
    }
    if let Some(at) = extra.read_at {
        let ago = crate::text::status::duration(status.now.saturating_sub(at));
        rows.push(row("read", format!("{ago} ago")));
    }
    Some(Section {
        title: "Git".to_owned(),
        head: String::new(),
        rows,
    })
}

/// `↑2 ↓1`, a zero left out; `None` when both are.
pub fn counts(ahead: Option<u32>, behind: Option<u32>, unicode: bool) -> Option<String> {
    let (up, down) = if unicode { ("↑", "↓") } else { ("^", "v") };
    let mut parts = Vec::new();
    if let Some(n) = ahead.filter(|n| *n > 0) {
        parts.push(format!("{up}{n}"));
    }
    if let Some(n) = behind.filter(|n| *n > 0) {
        parts.push(format!("{down}{n}"));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// `text` cut to `cells` terminal cells, with `…` (or `...`) at the end.
pub fn cut_cells(text: &str, cells: usize, unicode: bool) -> String {
    if text.width() <= cells {
        return text.to_owned();
    }
    let mark = if unicode { "…" } else { "..." };
    let keep = cells.saturating_sub(mark.width());
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > keep {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push_str(mark);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::GitOperation;

    fn info(branch: &str) -> GitInfo {
        GitInfo {
            branch: branch.to_owned(),
            detached: false,
            ahead: None,
            behind: None,
            operation: None,
        }
    }

    #[test]
    fn labels() {
        assert_eq!(GitText::new(&info("main"), true).label(), "main");
        let both = GitInfo {
            ahead: Some(2),
            behind: Some(1),
            ..info("main")
        };
        assert_eq!(GitText::new(&both, true).label(), "main ↑2 ↓1");
        assert_eq!(GitText::new(&both, false).label(), "main ^2 v1");
        let zero = GitInfo {
            ahead: Some(0),
            behind: Some(3),
            ..info("main")
        };
        assert_eq!(GitText::new(&zero, true).label(), "main ↓3");
        let in_step = GitInfo {
            ahead: Some(0),
            behind: Some(0),
            ..info("main")
        };
        assert_eq!(GitText::new(&in_step, true).label(), "main");
        let rebase = GitInfo {
            operation: Some(GitOperation::Rebase),
            ..info("main")
        };
        assert_eq!(GitText::new(&rebase, true).label(), "main (rebase)");
        let detached = GitInfo {
            detached: true,
            ..info("a1b2c3d")
        };
        assert_eq!(GitText::new(&detached, true).label(), "@a1b2c3d");
    }

    fn status(git: Option<GitInfo>, extra: crate::protocol::GitStatus) -> SessionStatus {
        let mut status = crate::text::status::tests::saved();
        status.session.git = git;
        status.git = Some(extra);
        status
    }

    fn extra(upstream: Option<&str>, reason: Option<&str>) -> crate::protocol::GitStatus {
        crate::protocol::GitStatus {
            upstream: upstream.map(str::to_owned),
            read_at: Some(1_793_491_200_000 + 86_000),
            reason: reason.map(str::to_owned),
        }
    }

    fn as_text(status: &SessionStatus, unicode: bool) -> String {
        let options = Options {
            unicode,
            offset: 0,
            me: "codeagent chat",
        };
        crate::text::status::text(&section(status, &options).into_iter().collect::<Vec<_>>())
    }

    #[test]
    fn the_section_for_each_state() {
        let both = GitInfo {
            ahead: Some(2),
            behind: Some(1),
            operation: Some(GitOperation::Rebase),
            ..info("main")
        };
        assert_eq!(
            as_text(
                &status(Some(both.clone()), extra(Some("origin/main"), None)),
                true
            ),
            "Git\n  branch       main  ↑2 ↓1 against origin/main\n  in progress  rebase\n  read         4s ago\n"
        );
        assert_eq!(
            as_text(&status(Some(both), extra(Some("origin/main"), None)), false),
            "Git\n  branch       main  ^2 v1 against origin/main\n  in progress  rebase\n  read         4s ago\n"
        );
        assert_eq!(
            as_text(
                &status(Some(info("main")), extra(Some("origin/main"), None)),
                true
            ),
            "Git\n  branch       main  in step with origin/main\n  read         4s ago\n"
        );
        assert_eq!(
            as_text(&status(Some(info("feature")), extra(None, None)), true),
            "Git\n  branch       feature  no upstream\n  read         4s ago\n"
        );
        let detached = GitInfo {
            detached: true,
            ..info("a1b2c3d")
        };
        assert_eq!(
            as_text(&status(Some(detached), extra(None, None)), true),
            "Git\n  branch       @a1b2c3d  detached\n  read         4s ago\n"
        );
        for reason in [
            "not a repository",
            "git not found",
            "timed out",
            "turned off",
        ] {
            assert_eq!(
                as_text(&status(None, extra(None, Some(reason))), true),
                format!("Git            {reason}\n")
            );
        }
        // A saved session has no section.
        let saved = crate::text::status::tests::saved();
        assert_eq!(as_text(&saved, true), "");
    }

    #[test]
    fn names_are_cleaned_and_cut() {
        let text = GitText::new(&info("feat\x1b[31m/red\x1b[0m"), true);
        assert_eq!(text.branch, "feat/red");
        let long = "x".repeat(40);
        let text = GitText::new(&info(&long), true);
        assert_eq!(text.branch.width(), NAME_CELLS);
        assert!(text.branch.ends_with('…'));
        let text = GitText::new(&info(&long), false);
        assert_eq!(text.branch.width(), NAME_CELLS);
        assert!(text.branch.ends_with("..."));
        // Wide characters are counted by their cells.
        assert_eq!(cut_cells("日本語の枝", 6, true), "日本…");
    }
}
