//! What a tool shows in a permission question (see `spec/tools.md`,
//! "Questions"). The same data goes to every client.

use serde::{Deserialize, Serialize};

use crate::permissions::{Area, PartDecision, RedirectDecision, Resolved};

use super::output::{FULL_BYTES, cap_bytes};

/// A path as the model wrote it and as it was resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathDetails {
    pub written: String,
    /// Relative to the workspace, or absolute.
    pub resolved: String,
    /// `workspace`, `extra_dir` or `outside`.
    pub area: String,
}

impl PathDetails {
    pub fn new(written: &str, resolved: &Resolved) -> PathDetails {
        PathDetails {
            written: written.to_owned(),
            resolved: resolved.display(),
            area: match resolved.area {
                Area::Workspace(_) => "workspace",
                Area::Extra { .. } => "extra_dir",
                Area::Outside => "outside",
            }
            .to_owned(),
        }
    }
}

/// Large texts in a question, cut at 1 MiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    pub cut: bool,
}

impl Text {
    pub fn new(text: String) -> Text {
        let cut = text.len() > FULL_BYTES;
        Text {
            text: cap_bytes(text, FULL_BYTES),
            cut,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Details {
    ReadFile {
        path: PathDetails,
        first_line: u64,
        last_line: u64,
        size: u64,
        /// Counted for files up to 10 MiB.
        lines: Option<usize>,
    },
    ListFiles {
        path: PathDetails,
        pattern: String,
    },
    SearchFiles {
        path: PathDetails,
        pattern: String,
        ignore_case: bool,
        glob: Option<String>,
    },
    EditFile {
        path: PathDetails,
        diff: Text,
        first_line: usize,
        last_line: usize,
        occurrences: usize,
        size: u64,
        /// Seconds since the Unix epoch.
        modified: Option<u64>,
    },
    WriteFile {
        path: PathDetails,
        exists: bool,
        /// For a new file.
        content: Option<Text>,
        /// For `overwrite`: against the old content.
        diff: Option<Text>,
        lines: usize,
        created_dirs: Vec<String>,
    },
    /// Renaming a file, link or directory (RFC 0046).
    MoveFile {
        from: PathDetails,
        to: PathDetails,
        /// `file`, `directory` or `link`.
        kind: String,
        /// Entries below a directory.
        entries: usize,
        /// The first entries, relative, a directory with `/`.
        listed: Vec<String>,
        /// `to` exists and is replaced (`overwrite`).
        replaces: bool,
        created_dirs: Vec<String>,
    },
    /// Removing a file, link or directory (RFC 0046).
    DeleteFile {
        path: PathDetails,
        kind: String,
        entries: usize,
        listed: Vec<String>,
    },
    /// Making an image (RFC 0047): what it costs is the reason to ask.
    GenerateImage {
        /// The files to write, in order.
        paths: Vec<PathDetails>,
        prompt: Text,
        /// `provider/model`.
        model: String,
        size: String,
        count: u32,
        background: Option<String>,
        /// `PNG`, `JPEG` or `WebP`.
        format: String,
        /// Reference images, sent to the image provider.
        references: Vec<PathDetails>,
        mask: Option<PathDetails>,
        /// An existing file is replaced (`overwrite`).
        replaces: bool,
    },
    /// Reading a web page (RFC 0046).
    FetchUrl {
        /// The whole URL, in ASCII.
        url: String,
        host: String,
        /// A rule names the host, so it may be a private address.
        private: bool,
    },
    RunCommand {
        command: String,
        cwd: String,
        timeout_s: u64,
        env: Vec<(String, String)>,
        parts: Vec<PartDecision>,
        redirects: Vec<RedirectDecision>,
        /// `sandbox` or `sandbox, no network` when the command runs in the
        /// sandbox (RFC 0035).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sandbox: Option<String>,
        /// Started in the background (RFC 0046).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        background: bool,
    },
    /// A question to a language server; `path` is missing for
    /// `workspace_symbols` without one.
    Lsp {
        path: Option<PathDetails>,
        operation: String,
        server: String,
        /// The project root, with `~`.
        root: String,
    },
    /// Starting a language server (RFC 0019): it may run code of the
    /// project.
    LspStart {
        server: String,
        command: Vec<String>,
        /// The project root, with `~`; the process's working directory.
        root: String,
        /// Extra environment variables.
        env: Vec<(String, String)>,
    },
}
