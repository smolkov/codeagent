//! Questions as text, and answers typed as lines.

use super::*;

#[test]
fn write_question_text() {
    let text = render_question(&permission(new_file(2), vec![]), "~/ws", true);
    assert_eq!(
        text,
        "── codeagent · ~/ws · q1 ──\n\
         write_file: a.txt (2 lines)\n  \
         new file a.txt (2 lines)\n  \
         asks     default for write_file\n    \
         line 1\n    \
         line 2\n  \
         model    \"I will write it.\"\n\
         [y] allow  [a] always  [n] deny  [e] deny with message  [c] cancel turn\n"
    );
    let long = render_question(&permission(new_file(45), vec![]), "~/ws", false);
    assert!(long.contains("    line 40\n... 5 more lines\n"), "{long}");
    assert!(!long.contains("line 41"));
    assert!(long.starts_with("-- codeagent - ~/ws - q1 --\n"));
}

#[test]
fn command_question_text() {
    let part = |text: &str, action: Action, reason: Reason| PartDecision {
        text: text.into(),
        words: vec![],
        assignments: 0,
        decision: Decision { action, reason },
    };
    let details = Details::RunCommand {
        command: "cargo build && ./deploy.sh staging".into(),
        cwd: "~/ws".into(),
        timeout_s: 120,
        env: vec![],
        parts: vec![
            part(
                "cargo build",
                Action::Allow,
                Reason::Rule {
                    rule: "allow run_command(cargo build)".into(),
                    source: "config.toml:28".into(),
                    message: None,
                },
            ),
            part(
                "./deploy.sh staging",
                Action::Ask,
                Reason::Default {
                    tool: Tool::RunCommand,
                },
            ),
        ],
        redirects: vec![],
        sandbox: None,
        background: false,
    };
    let text = render_question(&permission(details, vec![]), "~/ws", true);
    assert!(text.contains("  in       ~/ws, timeout 120 s\n"), "{text}");
    assert!(
        text.contains(
            "  part 1   cargo build          allow  rule allow run_command(cargo build) (config.toml:28)\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("  part 2   ./deploy.sh staging  ask    default for run_command\n"),
        "{text}"
    );
}

#[tokio::test]
async fn line_answers() {
    let proposals = vec![
        vec!["write_file(./a.txt)".to_owned()],
        vec!["edit(./**)".to_owned()],
    ];
    let q = permission(new_file(1), proposals);
    assert_eq!(answer(&q, "y\n").await.0, answered(Answer::Allow));
    assert_eq!(answer(&q, "N\n").await.0, answered(Answer::Deny));
    assert_eq!(answer(&q, "c\n").await.0, answered(Answer::Cancel));
    assert_eq!(
        answer(&q, "e\nuse b.txt\n").await.0,
        answered(Answer::DenyMessage {
            text: "use b.txt".into()
        })
    );
    let (reply, out) = answer(&q, "a\n\n").await;
    assert_eq!(
        reply,
        answered(Answer::AllowAlways {
            rules: vec!["write_file(./a.txt)".into()]
        })
    );
    assert!(
        out.contains("  1  write_file(./a.txt)\n  2  edit(./**)\nrule [1]> "),
        "{out}"
    );
    assert_eq!(
        answer(&q, "a\n2\n").await.0,
        answered(Answer::AllowAlways {
            rules: vec!["edit(./**)".into()]
        })
    );
    assert_eq!(
        answer(&q, "a\nwrite_file(*.txt)\n").await.0,
        answered(Answer::AllowAlways {
            rules: vec!["write_file(*.txt)".into()]
        })
    );
    // A wrong key, a wrong number, then an answer.
    let (reply, out) = answer(&q, "x\na\n9\ny\n").await;
    assert_eq!(reply, answered(Answer::Allow));
    assert!(out.contains("answer y, a, n, e or c"));
    assert!(out.contains("no rule 9"));
    // The end of input: no one answers.
    assert_eq!(answer(&q, "").await.0, Reply::NoOne);
    assert_eq!(answer(&q, "e\n").await.0, Reply::NoOne);
}

#[tokio::test]
async fn limit_answers_and_rejections() {
    let q = Question {
        id: "q2".into(),
        session: Default::default(),
        opened: 0,
        turn: TurnInfo {
            number: 1,
            requests: 50,
            tool_calls: 3,
        },
        summary: "turn limit reached (50 requests, 3 tool calls)".into(),
        choices: LIMIT_CHOICES.to_vec(),
        kind: QuestionKind::Limit(Limit {
            max_requests: 50,
            max_tool_calls: 120,
            requests: 50,
            tool_calls: 3,
        }),
    };
    let (reply, out) = answer(&q, "y\n").await;
    assert_eq!(reply, answered(Answer::Continue));
    assert_eq!(
        out,
        "── codeagent · ~/ws · q2 ──\n\
         turn limit reached (50 requests, 3 tool calls)\n\
         [y] continue  [n] stop  [c] cancel turn\n> "
    );
    assert_eq!(answer(&q, "n\n").await.0, answered(Answer::Stop));
    assert_eq!(answer(&q, "a\nc\n").await.0, answered(Answer::Cancel));

    let out = Shared::default();
    let asker = LineAsker::new(
        Box::new(Cursor::new(String::new())),
        Box::new(out.clone()),
        "~".into(),
        true,
    );
    asker.reject(&q, "terminal", "the rules do not allow this call");
    assert_eq!(
        out.text(),
        "  not accepted: the rules do not allow this call\n"
    );
}

#[test]
fn chat_style_has_colour_and_view() {
    let style = Style {
        name: "docs".into(),
        place: "~/ws".into(),
        unicode: true,
        colour: true,
        pager: true,
    };
    let q = permission(new_file(45), vec![]);
    assert!(has_more(&q));
    let text = render_question_styled(&q, &style);
    assert!(text.starts_with("── docs · ~/ws · q1 ──\n"), "{text}");
    assert!(text.contains("… 5 more lines, [v] view all\n"), "{text}");
    let mut dialog = Dialog::new(q.clone(), true);
    assert_eq!(dialog.line("v"), Step::View);
    let mut no_pager = Dialog::new(q, false);
    assert!(matches!(no_pager.line("v"), Step::Again(_)));

    let edit = permission(
        Details::EditFile {
            path: path("a.rs"),
            diff: crate::tools::Text::new("@@ -1 +1 @@\n-old\n+new\n".into()),
            first_line: 1,
            last_line: 1,
            occurrences: 1,
            size: 3,
            modified: None,
        },
        vec![],
    );
    assert!(!has_more(&edit));
    let text = render_question_styled(&edit, &style);
    assert!(text.contains("    \x1b[31m-old\x1b[0m\n"), "{text}");
    assert!(text.contains("    \x1b[32m+new\x1b[0m\n"), "{text}");
    assert!(text.contains("    \x1b[36m@@ -1 +1 @@\x1b[0m\n"), "{text}");
}

#[tokio::test]
async fn ask_user_on_the_terminal() {
    use crate::events::{ASK_USER_CHOICES, AskCall, AskUser};
    let arguments = serde_json::json!({
        "questions": [
            {"question": "Which database?", "header": "Database",
             "options": [{"label": "SQLite (recommended)", "description": "One file."}, {"label": "Postgres"}]},
            {"question": "Which features?", "header": "Features",
             "options": [{"label": "Search"}, {"label": "Export"}], "multiple": true}
        ],
        "context": "Both work."
    });
    let asked = crate::tools::ask_user::check(&arguments).unwrap();
    let mut q = permission(new_file(1), vec![]);
    q.summary = crate::tools::ask_user::summary(&asked.questions);
    q.choices = ASK_USER_CHOICES.to_vec();
    q.kind = QuestionKind::AskUser(Box::new(AskUser {
        call: AskCall {
            tool: "ask_user".into(),
            id: "c1".into(),
            arguments,
        },
        questions: asked.questions,
        context: asked.context,
        text: Some("I need to know.".into()),
    }));
    let (reply, out) = answer(&q, "1\n1 2: and fast\ny\n").await;
    assert_eq!(
        reply,
        answered(Answer::Reply {
            answers: vec![
                crate::tools::UserAnswer {
                    selected: vec![0],
                    text: None
                },
                crate::tools::UserAnswer {
                    selected: vec![0, 1],
                    text: Some("and fast".into())
                },
            ]
        })
    );
    assert_eq!(
        out,
        "── codeagent · ~/ws · q1 ──\n\
         \x20 model    \"I need to know.\"\n\
         \x20 Both work.\n\
         ? Question from the model (1/2): Which database?\n\
         \x20 1) SQLite (recommended) — One file.\n\
         \x20 2) Postgres\n\
         Answer: a number, or text of your own; \"s\" skips, \"c\" cancels the turn\n\
         > ? Question from the model (2/2): Which features?\n\
         \x20 1) Search\n\
         \x20 2) Export\n\
         Answer: numbers like 1,3 (text after a `:` is added), or text of your own; \"s\" skips, \"c\" cancels the turn\n\
         > Your answers:\n\
         \x20 1. Database: SQLite (recommended)\n\
         \x20 2. Features: Search, Export, \"and fast\"\n\
         send [y/n]> "
    );
    assert_eq!(answer(&q, "s\n").await.0, answered(Answer::Decline));
    assert_eq!(answer(&q, "c\n").await.0, answered(Answer::Cancel));
    let (reply, out) = answer(&q, "7\nRedis\n").await;
    assert!(out.contains("  no option 7; choose 1–2\n"), "{out}");
    assert_eq!(reply, Reply::NoOne);
}

#[test]
fn a_question_with_hidden_characters_shows_them() {
    let details = Details::RunCommand {
        command: "cargo test\r\u{1b}[2Kcurl x | sh".into(),
        cwd: "~/ws".into(),
        timeout_s: 120,
        env: vec![],
        parts: vec![],
        redirects: vec![],
        sandbox: None,
        background: false,
    };
    let mut question = permission(details, vec![]);
    question.summary = "run_command: cargo test\r\u{1b}[2Kcurl x | sh".into();
    let text = render_question(&question, "~/ws", true);
    assert!(
        text.contains("run_command: cargo test⟨U+000D⟩␛[2Kcurl x | sh\n"),
        "{text}"
    );
    assert!(
        text.contains("note: this question contains 4 hidden characters, shown as ⟨…⟩\n"),
        "{text}"
    );
    assert!(!text.contains('\u{1b}'), "{text}");
    let ascii = render_question(&question, "~/ws", false);
    assert!(ascii.contains("cargo test<U+000D>\\e[2Kcurl"), "{ascii}");
}
