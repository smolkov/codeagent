//! `move_file` and `delete_file` (RFC 0046).

use std::fs;
use std::os::unix::fs::symlink;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::super::question::Details;
use super::Fixture;
use crate::config::Action;

#[tokio::test]
async fn move_a_file() {
    let f = Fixture::new();
    f.write("src/a.rs", "a\n");
    let call = f.ready("move_file", json!({"from": "src/a.rs", "to": "lib/b.rs"}));
    assert_eq!(call.action(), Action::Ask);
    assert_eq!(call.summary, "src/a.rs → lib/b.rs");
    let Details::MoveFile {
        kind, created_dirs, ..
    } = &call.details
    else {
        panic!("{:?}", call.details)
    };
    assert_eq!(kind, "file");
    assert_eq!(created_dirs, &["lib"]);
    assert_eq!(
        call.proposals,
        [
            vec![
                "move_file(src/a.rs)".to_owned(),
                "move_file(lib/b.rs)".to_owned()
            ],
            vec!["move_file(./**)".to_owned()],
            vec!["edit(./**)".to_owned()],
        ]
    );
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert_eq!(out.text, "moved src/a.rs to lib/b.rs");
    assert_eq!(f.read("lib/b.rs"), "a\n");
    assert!(!f.root().join("src/a.rs").exists());
}

#[tokio::test]
async fn move_a_directory_and_overwrite() {
    let f = Fixture::new();
    f.write("old/x.rs", "x");
    f.write("old/sub/y.rs", "y");
    let call = f.ready("move_file", json!({"from": "old", "to": "new"}));
    assert_eq!(call.summary, "old → new (3 entries)");
    let Details::MoveFile { listed, .. } = &call.details else {
        panic!()
    };
    assert_eq!(listed, &["old/sub/", "old/sub/y.rs", "old/x.rs"]);
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert_eq!(out.text, "moved directory old to new (3 entries)");
    assert_eq!(f.read("new/sub/y.rs"), "y");

    f.write("a.txt", "a");
    f.write("b.txt", "b");
    let e = f.failed("move_file", json!({"from": "a.txt", "to": "b.txt"}));
    assert_eq!(e, "b.txt exists; set overwrite to replace it");
    let text = f
        .ok(
            "move_file",
            json!({"from": "a.txt", "to": "b.txt", "overwrite": true}),
        )
        .await;
    assert_eq!(text, "moved a.txt to b.txt, replacing the old b.txt");
    assert_eq!(f.read("b.txt"), "a");
}

#[test]
fn move_errors() {
    let f = Fixture::new();
    f.write("d/x", "x");
    f.write("f", "f");
    let e = f.failed("move_file", json!({"from": "d", "to": "d/inner"}));
    assert_eq!(e, "cannot move d into itself");
    let e = f.failed("move_file", json!({"from": "f", "to": "d"}));
    assert_eq!(e, "d is a directory; to is the new path, e.g. d/f");
    let e = f.failed(
        "move_file",
        json!({"from": "d", "to": "f", "overwrite": true}),
    );
    assert_eq!(e, "f is a file; a directory cannot replace it");
    let e = f.failed("move_file", json!({"from": "missing", "to": "x"}));
    assert_eq!(e, "not found: missing");
    let e = f.failed("move_file", json!({"from": "f", "to": "f"}));
    assert_eq!(e, "from and to are the same path");
    let e = f.failed("move_file", json!({"from": ".", "to": "x"}));
    assert!(e.contains("root of the workspace"), "{e}");
    let e = f.failed("move_file", json!({"from": "f", "to": "f/g"}));
    assert_eq!(e, "f is a file, not a directory");
}

#[test]
fn rules_on_every_path() {
    let f = Fixture::new();
    f.write("cfg/.env", "SECRET=1");
    f.write("cfg/a.toml", "");
    f.write(".env", "SECRET=1");
    f.write("a.txt", "a");
    // A secret moved to a readable name, or inside a directory.
    let e = f.denied("move_file", json!({"from": ".env", "to": "env.txt"}));
    assert!(e.starts_with("denied by permission rule"), "{e}");
    let e = f.denied("move_file", json!({"from": "cfg", "to": "conf"}));
    assert!(e.starts_with("cfg/.env: denied by permission rule"), "{e}");
    let e = f.denied("delete_file", json!({"path": "cfg", "recursive": true}));
    assert!(e.starts_with("cfg/.env: denied"), "{e}");
    assert!(f.root().join("cfg/.env").exists());
    // git's own files.
    fs::create_dir_all(f.root().join(".git/hooks")).unwrap();
    let e = f.denied(
        "move_file",
        json!({"from": "a.txt", "to": ".git/hooks/pre-commit"}),
    );
    assert!(e.contains(".git"), "{e}");
    let e = f.denied("delete_file", json!({"path": ".git", "recursive": true}));
    assert!(e.contains(".git"), "{e}");
    // A read rule that asks makes the call ask, even where moving is allowed.
    let g = Fixture::with(
        "[permissions]\nmove_file = \"allow\"\n\n[permissions.ask]\nread = [\"notes/**\"]\n",
    );
    g.write("notes/a.md", "");
    g.write("b.md", "");
    assert_eq!(
        g.ready("move_file", json!({"from": "b.md", "to": "c.md"}))
            .action(),
        Action::Allow
    );
    assert_eq!(
        g.ready("move_file", json!({"from": "notes", "to": "n"}))
            .action(),
        Action::Ask
    );
}

#[test]
fn outside_the_workspace() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    let outside = f.root().parent().unwrap().join("out.txt");
    fs::write(&outside, "o").unwrap();
    let e = f.denied("delete_file", json!({"path": outside.to_str().unwrap()}));
    assert!(e.contains("outside the workspace"), "{e}");
    let e = f.denied("move_file", json!({"from": "a.txt", "to": "../a.txt"}));
    assert!(e.contains("outside the workspace"), "{e}");
}

#[tokio::test]
async fn links_are_not_followed() {
    let f = Fixture::new();
    let outside = f.root().parent().unwrap().join("target.txt");
    fs::write(&outside, "keep").unwrap();
    symlink(&outside, f.root().join("link")).unwrap();
    let text = f.ok("delete_file", json!({"path": "link"})).await;
    assert_eq!(text, "deleted link link");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");

    // A link inside a directory is an entry, not a way out.
    let dir = f.root().parent().unwrap().join("outdir");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("x"), "keep").unwrap();
    f.write("d/a", "a");
    symlink(&dir, f.root().join("d/out")).unwrap();
    let text = f
        .ok("delete_file", json!({"path": "d", "recursive": true}))
        .await;
    assert_eq!(text, "deleted directory d (2 entries)");
    assert_eq!(fs::read_to_string(dir.join("x")).unwrap(), "keep");

    symlink(&outside, f.root().join("l2")).unwrap();
    let text = f.ok("move_file", json!({"from": "l2", "to": "l3"})).await;
    assert_eq!(text, "moved link l2 to l3");
    assert!(
        fs::symlink_metadata(f.root().join("l3"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[tokio::test]
async fn delete_files_and_directories() {
    let f = Fixture::new();
    f.write("a.txt", "a");
    let text = f.ok("delete_file", json!({"path": "a.txt"})).await;
    assert_eq!(text, "deleted a.txt");
    fs::create_dir_all(f.root().join("empty")).unwrap();
    let text = f.ok("delete_file", json!({"path": "empty"})).await;
    assert_eq!(text, "deleted directory empty (0 entries)");
    f.write("full/x", "x");
    let e = f.failed("delete_file", json!({"path": "full"}));
    assert_eq!(
        e,
        "full is a directory with 1 entry; set recursive to delete it with all of them"
    );
    let e = f.failed("delete_file", json!({"path": "."}));
    assert!(e.contains("root of the workspace"), "{e}");
    let e = f.failed("delete_file", json!({"path": "missing"}));
    assert_eq!(e, "not found: missing");
}

#[test]
fn the_entry_limit() {
    let f = Fixture::new();
    for i in 0..1001 {
        f.write(&format!("big/{i}"), "");
    }
    let e = f.failed("delete_file", json!({"path": "big", "recursive": true}));
    assert_eq!(
        e,
        "big has more than 1000 entries; use run_command for a directory this large"
    );
}

#[tokio::test]
async fn a_change_while_asking_fails() {
    let f = Fixture::new();
    f.write("d/a", "a");
    let call = f.ready("delete_file", json!({"path": "d", "recursive": true}));
    // A file appears that the question did not show.
    f.write("d/.env", "SECRET=1");
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert!(out.is_error);
    assert_eq!(out.text, "d changed while waiting for permission");
    assert!(f.root().join("d/.env").exists());

    f.write("x", "x");
    let call = f.ready("move_file", json!({"from": "x", "to": "y"}));
    f.write("y", "now here");
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert_eq!(out.text, "y changed while waiting for permission");
    assert_eq!(f.read("y"), "now here");
}

#[test]
fn always_allows_the_call() {
    let f = Fixture::new();
    f.write("src/a.rs", "");
    let call = f.ready("move_file", json!({"from": "src/a.rs", "to": "src/b.rs"}));
    assert_eq!(
        call.proposals[0],
        ["move_file(src/a.rs)", "move_file(src/b.rs)"]
    );
    assert_eq!(call.proposals[1], ["move_file(src/**)"]);
    for proposal in &call.proposals {
        assert!(call.accept_rules(&f.env, proposal).is_ok(), "{proposal:?}");
    }
    let e = call
        .accept_rules(&f.env, &["move_file(src/a.rs)".into()])
        .unwrap_err();
    assert_eq!(e, "the rules do not allow this call");
    let call = f.ready("delete_file", json!({"path": "src/a.rs"}));
    assert_eq!(call.proposals[0], ["delete_file(src/a.rs)"]);
    assert!(call.accept_rules(&f.env, &call.proposals[0]).is_ok());
}
