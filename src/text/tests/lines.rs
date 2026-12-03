//! Tool lines, the final answer and token counts of `codeagent run`.

use super::*;

#[test]
fn tool_lines_and_final_answer() {
    let events = [
        SessionEvent::TextDone {
            text: "Let me look.".into(),
        },
        call("c1", "read_file", CallState::Pending, None, ""),
        call(
            "c1",
            "read_file",
            CallState::Running,
            Some("src/main.rs (lines 1–3)"),
            "",
        ),
        call(
            "c1",
            "read_file",
            CallState::Done,
            None,
            "     1→a\n     2→b\n     3→c",
        ),
        call(
            "c2",
            "run_command",
            CallState::Running,
            Some("cargo test"),
            "",
        ),
        call(
            "c2",
            "run_command",
            CallState::Error,
            None,
            "test x ... FAILED\n\nexit code 101",
        ),
        call(
            "c3",
            "run_command",
            CallState::Denied,
            None,
            "denied by permission rule: deny run_command(rm)",
        ),
        SessionEvent::Notice {
            text: "rules added: allow run_command(cargo test)".into(),
        },
        SessionEvent::TextDone {
            text: "The test fails.".into(),
        },
        SessionEvent::TextDone {
            text: "Fix it?".into(),
        },
        end(EndReason::Done),
    ];
    let (text, answer) = render(&events, true);
    assert_eq!(
        text,
        "Let me look.\n\
         ✓ read_file src/main.rs (lines 1–3) — 3 lines\n\
         ✗ run_command cargo test — exit code 101\n\
         ⊘ run_command rm -rf / — denied by permission rule: deny run_command(rm)\n\
         codeagent: rules added: allow run_command(cargo test)\n"
    );
    assert_eq!(answer.as_deref(), Some("The test fails.\nFix it?"));

    let (text, _) = render(&events, false);
    assert!(
        text.contains("+ read_file src/main.rs (lines 1–3) - 3 lines\n"),
        "{text}"
    );
    assert!(text.contains("x run_command cargo test - exit code 101\n"));
    assert!(text.contains("- run_command rm -rf / - denied"));
}

#[test]
fn text_of_a_turn_that_did_not_finish_goes_to_stderr() {
    let events = [
        SessionEvent::TextDone {
            text: "Half".into(),
        },
        SessionEvent::Error {
            message: "connection reset".into(),
        },
        end(EndReason::Failed),
    ];
    let (text, answer) = render(&events, true);
    assert_eq!(text, "codeagent: error: connection reset\nHalf\n");
    assert_eq!(answer, None);
}

#[test]
fn long_results_are_cut() {
    let long = "y".repeat(500);
    let (text, _) = render(
        &[call(
            "c1",
            "write_file",
            CallState::Error,
            Some("a.txt"),
            &long,
        )],
        true,
    );
    let line = text.lines().next().unwrap();
    assert!(line.chars().count() < 160, "{line}");
    assert!(line.ends_with('…'));
}

#[test]
fn symbols_from_the_locale() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    };
    assert!(unicode(Symbols::Auto, env(&[("LANG", "en_US.UTF-8")])));
    assert!(!unicode(Symbols::Auto, env(&[("LANG", "C")])));
    assert!(!unicode(
        Symbols::Auto,
        env(&[("LC_ALL", "C"), ("LANG", "en_US.UTF-8")])
    ));
    assert!(!unicode(Symbols::Auto, env(&[])));
    assert!(unicode(Symbols::Unicode, env(&[])));
    assert!(!unicode(Symbols::Ascii, env(&[("LANG", "en_US.UTF-8")])));
}

#[test]
fn token_counts() {
    assert_eq!(tokens(950), "950");
    assert_eq!(tokens(12_345), "12.3k");
    assert_eq!(tokens(200_000), "200k");
    assert_eq!(tokens(1_250_000), "1.2M");
    // Nothing a provider reports can overflow it.
    assert!(tokens(u64::MAX).ends_with('M'));
}

#[test]
fn short_token_counts() {
    assert_eq!(short_tokens(999), "999");
    assert_eq!(short_tokens(32768), "32k");
    assert_eq!(short_tokens(200_000), "200k");
    assert_eq!(short_tokens(1_000_000), "1M");
}

#[test]
fn the_usage_line() {
    let usage = TokenTotals {
        input_tokens: 45_100,
        output_tokens: 3_200,
        cache_read_tokens: 0,
    };
    assert_eq!(
        usage_line(usage, 12_300),
        "tokens: in 45.1k, out 3.2k; context 12.3k"
    );
    let cached = TokenTotals {
        cache_read_tokens: 40_000,
        ..usage
    };
    assert_eq!(
        usage_line(cached, 12_300),
        "tokens: in 45.1k (cached 40k), out 3.2k; context 12.3k"
    );
}

#[test]
fn ask_user_tool_line_shows_the_answers() {
    let text = "The user answered:\n\n1. Which?\n   SQLite\n\n2. More?\n   Search, Export\n   The user added: fast";
    assert_eq!(
        short_result("ask_user", CallState::Done, text),
        "SQLite; Search, Export; The user added: fast"
    );
    assert_eq!(
        short_result(
            "ask_user",
            CallState::Done,
            crate::tools::ask_user::DECLINED
        ),
        crate::tools::ask_user::DECLINED
    );
}

#[test]
fn lsp_tool_line_counts_the_result() {
    let short = |text: &str| short_result("lsp", CallState::Done, text);
    assert_eq!(
        short("3 references to parse:\nsrc/a.rs:1:1: x\n(1 location skipped by permission rules)"),
        "3 references"
    );
    assert_eq!(
        short("1 definition of parse:\nsrc/a.rs:1:1: x"),
        "1 definition"
    );
    assert_eq!(short("2 callers of parse:\na\nb"), "2 callers");
    assert_eq!(short("(none found)"), "none found");
    assert_eq!(short("(no errors or warnings)"), "no errors");
    assert_eq!(
        short("a.rs:2:5: error[E0425]: x\na.rs:3:1: error: y\na.rs:1:1: warning: z"),
        "2 errors, 1 warning"
    );
    assert_eq!(
        short("struct Parser   12-40\n  method new    18-22\nfunction parse  43"),
        "3 symbols"
    );
    assert_eq!(short("struct Parser  src/main.rs:1:4"), "1 symbol");
    assert_eq!(
        short("```rust\nfn parse(&str) -> Vec<Line>\n```"),
        "fn parse(&str) -> Vec<Line>"
    );
    // A failed call shows its error.
    assert_eq!(
        short_result("lsp", CallState::Error, "fake-rs: no answer"),
        "fake-rs: no answer"
    );
}

#[test]
fn hidden_secrets_on_the_tool_line() {
    let text = "     1→a = [secret: token #12ab]\n     2→b = [secret: password #34cd]";
    assert_eq!(
        short_result("read_file", CallState::Done, text),
        "2 lines, 2 secrets hidden"
    );
    assert_eq!(
        short_result(
            "run_command",
            CallState::Done,
            "[secret: env X #0001]\nexit code 0"
        ),
        "exit code 0, 1 secret hidden"
    );
}

#[test]
fn generate_image_tool_line_names_the_image() {
    let one = "created assets/send.png (PNG 1024×1024, 1.3 MB) with openai/image";
    assert_eq!(
        short_result("generate_image", CallState::Done, one),
        "PNG 1024×1024, 1.3 MB"
    );
    let two = format!("{one}\n{}", one.replace("send", "send-2"));
    assert_eq!(
        short_result("generate_image", CallState::Done, &two),
        "2 images"
    );
    let short = format!("{one}\nopenai/image made 1 of 2 images");
    assert_eq!(
        short_result("generate_image", CallState::Done, &short),
        "1 image"
    );
}
