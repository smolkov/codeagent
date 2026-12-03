use super::*;

const MAX: usize = 64 * 1024;

fn ok(text: &str) -> Frontmatter {
    read(text.as_bytes(), MAX).unwrap_or_else(|e| panic!("{e:?}"))
}

fn err(text: &str) -> Problem {
    read(text.as_bytes(), MAX).unwrap_err()
}

fn text<'a>(entries: &'a [Entry], key: &str) -> &'a str {
    get(entries, key)
        .and_then(|e| e.value.text())
        .unwrap_or_else(|| panic!("no text {key}"))
}

fn table<'a>(entries: &'a [Entry], key: &str) -> &'a [Entry] {
    match get(entries, key).map(|e| &e.value) {
        Some(Value::Table(t)) => t,
        other => panic!("no table {key}: {other:?}"),
    }
}

fn list<'a>(entries: &'a [Entry], key: &str) -> &'a [Value] {
    match get(entries, key).map(|e| &e.value) {
        Some(Value::List(l)) => l,
        other => panic!("no list {key}: {other:?}"),
    }
}

fn texts(values: &[Value]) -> Vec<&str> {
    values.iter().map(|v| v.text().unwrap()).collect()
}

#[test]
fn plain_values_and_body() {
    let f = ok(
        "---\nname: release-check\ndescription: Steps before a release. # note\n---\n\n# Release\n\n1. Test\n\n",
    );
    assert_eq!(text(&f.entries, "name"), "release-check");
    assert_eq!(text(&f.entries, "description"), "Steps before a release.");
    assert_eq!(f.body, "# Release\n\n1. Test");
    assert_eq!(get(&f.entries, "description").unwrap().line, 3);
}

#[test]
fn quoted_values() {
    let f = ok("---\nname: 'pdf'\ndescription: \"Read \\\"PDF\\\" files: fill, merge\"\n---\nbody");
    assert_eq!(text(&f.entries, "name"), "pdf");
    assert_eq!(
        text(&f.entries, "description"),
        "Read \"PDF\" files: fill, merge"
    );
    let f = ok("---\ndescription: 'It''s here'\n---\n");
    assert_eq!(text(&f.entries, "description"), "It's here");
    assert_eq!(f.body, "");
    assert_eq!(err("---\ndescription: 'open\n---\n").line, Some(2));
}

#[test]
fn blocks() {
    let f =
        ok("---\ndescription: >\n  Steps before\n  a release.\n\n  Use it often.\nname: x\n---\n");
    assert_eq!(
        text(&f.entries, "description"),
        "Steps before a release.\nUse it often."
    );
    let f = ok("---\ndescription: |-\n  one\n    two\n---\n");
    assert_eq!(text(&f.entries, "description"), "one\n  two");
    assert_eq!(err("---\ndescription: >x\n---\n").line, Some(2));
}

#[test]
fn plain_values_go_on_over_indented_lines() {
    let f = ok("---\ndescription: Steps before\n  a release.\n---\n");
    assert_eq!(text(&f.entries, "description"), "Steps before a release.");
    // Not a table: the second line has no key.
    let f = ok("---\ndescription:\n  Steps: one\n  two\n---\n");
    assert_eq!(text(&f.entries, "description"), "Steps: one two");
}

#[test]
fn nested_tables_with_quoted_keys() {
    let f = ok("---\n\
         description: D\n\
         permission:\n  \
           edit: deny\n  \
           bash:\n    \
             \"git log*\": allow\n    \
             '*': ask # last\n\
         codeagent:\n  \
           permissions:\n    \
             allow:\n      \
               run_command: [\"cargo test\", 'git log', make]\n\
         ---\nbody\n");
    let permission = table(&f.entries, "permission");
    assert_eq!(text(permission, "edit"), "deny");
    let bash = table(permission, "bash");
    assert_eq!(text(bash, "git log*"), "allow");
    assert_eq!(text(bash, "*"), "ask");
    assert_eq!(get(bash, "*").unwrap().line, 7);
    let allow = table(
        table(table(&f.entries, "codeagent"), "permissions"),
        "allow",
    );
    assert_eq!(
        texts(list(allow, "run_command")),
        ["cargo test", "git log", "make"]
    );
    assert_eq!(f.body, "body");
}

#[test]
fn deeper_than_four_levels_is_text() {
    let f = ok("---\na:\n  b:\n    c:\n      d:\n        e: x\n---\n");
    let c = table(table(table(&f.entries, "a"), "b"), "c");
    assert_eq!(text(c, "d"), "e: x");
}

#[test]
fn lists_of_strings_and_tables() {
    let f = ok("---\n\
         tools:\n\
         - Read\n\
         - \"Bash\"\n\
         permissions:\n  \
           - action: shell\n    \
             resource: \"rm *\"\n    \
             effect: deny\n\n  \
           - action: edit\n    \
             effect: ask\n\
         empty: []\n\
         ---\n");
    assert_eq!(texts(list(&f.entries, "tools")), ["Read", "Bash"]);
    let rules = list(&f.entries, "permissions");
    assert_eq!(rules.len(), 2);
    let Value::Table(first) = &rules[0] else {
        panic!("{rules:?}")
    };
    assert_eq!(text(first, "action"), "shell");
    assert_eq!(text(first, "resource"), "rm *");
    assert_eq!(text(first, "effect"), "deny");
    assert_eq!(get(first, "resource").unwrap().line, 7);
    let Value::Table(second) = &rules[1] else {
        panic!("{rules:?}")
    };
    assert_eq!(text(second, "effect"), "ask");
    assert!(list(&f.entries, "empty").is_empty());
}

#[test]
fn a_bad_inline_list_is_text() {
    let f = ok("---\na: [x, \"y\" z]\nb: [open\n---\n");
    assert_eq!(text(&f.entries, "a"), "[x, \"y\" z]");
    assert_eq!(text(&f.entries, "b"), "[open");
}

#[test]
fn wider_closing_line_and_blank_lines() {
    let f = ok("---\n\ndescription: D\n\nmode: primary\n-----------\n\nBody\n");
    assert_eq!(text(&f.entries, "description"), "D");
    assert_eq!(text(&f.entries, "mode"), "primary");
    assert_eq!(f.body, "Body");
    // `--` is not a closing line; an indented `---` neither.
    assert!(err("---\ndescription: D\n--\n").message.contains("closing"));
}

#[test]
fn the_agent_files_of_this_repository() {
    for (bytes, description) in [
        (
            &include_bytes!("../../tests/fixtures/agents/analyst.md")[..],
            "Reconstructs and explains legacy C/C++ systems",
        ),
        (
            &include_bytes!("../../tests/fixtures/agents/architect.md")[..],
            "Designs and evaluates Embedded Linux C/C++ architecture",
        ),
        (
            &include_bytes!("../../tests/fixtures/agents/developer.md")[..],
            "Implements production-grade C/C++ changes for Embedded Linux",
        ),
    ] {
        let f = read(bytes, MAX).unwrap();
        assert_eq!(text(&f.entries, "description"), description);
        assert_eq!(text(&f.entries, "mode"), "primary");
        assert!(!f.body.is_empty() && !f.body.starts_with('-'));
    }
}

#[test]
fn keys_without_a_reader_are_kept_but_harmless() {
    let f = ok(
        "---\nname: a\nallowed-tools:\n- Read\n- Bash\nmetadata:\n  version: 1\n  tags: [x]\nlicense: MIT\ndescription: D\n---\n",
    );
    assert_eq!(text(&f.entries, "description"), "D");
    assert_eq!(texts(list(&f.entries, "allowed-tools")), ["Read", "Bash"]);
    assert_eq!(text(table(&f.entries, "metadata"), "version"), "1");
}

#[test]
fn crlf_and_bom() {
    let f = ok("\u{feff}---\r\nname: a\r\ndescription: D\r\n---\r\nline 1\r\nline 2\r\n");
    assert_eq!(text(&f.entries, "description"), "D");
    assert_eq!(f.body, "line 1\nline 2");
}

#[test]
fn problems() {
    assert_eq!(err("# no frontmatter\n").line, Some(1));
    assert!(
        err("---\nname: a\ndescription: D\n")
            .message
            .contains("closing ---")
    );
    assert_eq!(err("---\nname: a\njust text\n---\n").line, Some(3));
    let big = format!("---\ndescription: d\n---\n{}", "x".repeat(MAX));
    assert!(err(&big).message.contains("64 KiB"));
    assert_eq!(
        read(b"---\ndescription: \xff\n---\n", MAX)
            .unwrap_err()
            .message,
        "not UTF-8"
    );
}
