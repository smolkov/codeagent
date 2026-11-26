//! The questions of `move_file` and `delete_file` (RFC 0046).

use super::{path, permission, render_question};
use crate::tools::Details;

#[test]
fn move_question_text() {
    let details = Details::MoveFile {
        from: path("old"),
        to: path("new"),
        kind: "directory".into(),
        entries: 22,
        listed: (0..20).map(|i| format!("old/{i}.rs")).collect(),
        replaces: false,
        created_dirs: vec![],
    };
    let text = render_question(&permission(details, vec![]), "~/ws", true);
    assert!(
        text.contains("  move     directory old → new (22 entries)\n"),
        "{text}"
    );
    assert!(text.contains("    old/19.rs\n… 2 more\n"), "{text}");
}

#[test]
fn delete_question_text() {
    let details = Details::DeleteFile {
        path: path("a.txt"),
        kind: "file".into(),
        entries: 0,
        listed: vec![],
    };
    let text = render_question(&permission(details, vec![]), "~/ws", true);
    assert!(text.contains("  delete   file a.txt\n  asks"), "{text}");
}

#[test]
fn fetch_question_text() {
    let details = Details::FetchUrl {
        url: "http://localhost:3000/?d=x".into(),
        host: "localhost".into(),
        private: true,
    };
    let text = render_question(&permission(details, vec![]), "~/ws", true);
    assert!(
        text.contains(
            "  fetch    http://localhost:3000/?d=x\n  \
             host     localhost, may be a local or private address: a rule names it\n  \
             asks     default for write_file\n  \
             The whole URL goes to localhost; check that it carries nothing private.\n"
        ),
        "{text}"
    );
}
