//! `edit_file` with `edits`: several replacements in one call.

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::super::question::Details;
use super::Fixture;

#[tokio::test]
async fn in_order_one_diff() {
    let f = Fixture::new();
    f.write("a.rs", "fn a() {}\nx\ny\nz\nfn b() {}\nw\n");
    let call = f.ready(
        "edit_file",
        json!({"path": "a.rs", "edits": [
            {"old_text": "fn a() {}", "new_text": "fn a2() {}"},
            // Sees the result of the edit before it.
            {"old_text": "fn a2() {}\nx", "new_text": "fn a3() {}\nx"},
            {"old_text": "w\n", "new_text": "w1\nw2\nw3\n"}
        ]}),
    );
    assert_eq!(call.summary, "a.rs (lines 1–8)");
    let Details::EditFile {
        diff, occurrences, ..
    } = &call.details
    else {
        panic!("{:?}", call.details)
    };
    assert_eq!(*occurrences, 3);
    assert!(diff.text.contains("+fn a3() {}"), "{}", diff.text);
    assert!(diff.text.contains("+w3"), "{}", diff.text);
    let out = call.run(&f.env, CancellationToken::new()).await;
    assert_eq!(out.text, "edited a.rs: 3 edits (lines 1, 6–8)");
    assert_eq!(
        f.read("a.rs"),
        "fn a3() {}\nx\ny\nz\nfn b() {}\nw1\nw2\nw3\n"
    );
}

#[tokio::test]
async fn replace_all_and_crlf() {
    let f = Fixture::new();
    f.write("w.txt", "foo\r\nbar\r\nfoo\r\nend");
    let text = f
        .ok(
            "edit_file",
            json!({"path": "w.txt", "edits": [
                {"old_text": "foo", "new_text": "f", "replace_all": true},
                {"old_text": "bar\nf", "new_text": "b\nf"}
            ]}),
        )
        .await;
    assert_eq!(text, "edited w.txt: 2 edits (lines 1–3)");
    assert_eq!(f.read("w.txt"), "f\r\nb\r\nf\r\nend");
}

#[test]
fn one_failing_edit_writes_nothing() {
    let f = Fixture::new();
    f.write("a.rs", "one\ntwo\ntwo\n");
    let e = f.failed(
        "edit_file",
        json!({"path": "a.rs", "edits": [
            {"old_text": "one", "new_text": "1"},
            {"old_text": "three", "new_text": "3"}
        ]}),
    );
    assert_eq!(e, "edit 2 of 2: old_text not found in a.rs");
    let e = f.failed(
        "edit_file",
        json!({"path": "a.rs", "edits": [
            {"old_text": "two", "new_text": "2"}
        ]}),
    );
    assert!(
        e.starts_with("edit 1 of 1: old_text occurs 2 times (lines 2, 3)"),
        "{e}"
    );
    let e = f.failed(
        "edit_file",
        json!({"path": "a.rs", "edits": [
            {"old_text": "one", "new_text": "1"},
            {"old_text": "", "new_text": "3"}
        ]}),
    );
    assert_eq!(
        e,
        "edit 2 of 2: old_text is empty; to create a file, use write_file"
    );
    assert_eq!(f.read("a.rs"), "one\ntwo\ntwo\n");
}

#[test]
fn forms_and_limits() {
    let f = Fixture::new();
    f.write("a.rs", "one\n");
    let e = f.failed(
        "edit_file",
        json!({"path": "a.rs", "old_text": "one", "new_text": "1",
               "edits": [{"old_text": "one", "new_text": "1"}]}),
    );
    assert_eq!(e, "give either edits or old_text and new_text, not both");
    let e = f.failed("edit_file", json!({"path": "a.rs", "old_text": "one"}));
    assert_eq!(
        e,
        "old_text and new_text are required unless edits is given"
    );
    let e = f.failed("edit_file", json!({"path": "a.rs", "edits": []}));
    assert_eq!(e, "edits is empty; give at least one edit");
    let many: Vec<_> = (0..51)
        .map(|i| json!({"old_text": format!("x{i}"), "new_text": "y"}))
        .collect();
    let e = f.failed("edit_file", json!({"path": "a.rs", "edits": many}));
    assert_eq!(e, "51 edits; at most 50 in one call");
    let e = f.failed(
        "edit_file",
        json!({"path": "a.rs", "edits": [
            {"old_text": "one", "new_text": "two"},
            {"old_text": "two", "new_text": "one"}
        ]}),
    );
    assert_eq!(e, "the edits leave the file unchanged");
}
