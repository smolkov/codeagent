//! The session's agent (RFC 0036): prompt, tools, rules, limits,
//! temperature, and when a change applies.

use super::*;
use crate::agents::{Applied, Chosen, SavedRule, Source};

fn applied(chosen: Chosen) -> Applied {
    Applied::new(chosen, None).0
}

fn analyst() -> Chosen {
    Chosen {
        name: "analyst".into(),
        source: Source::User,
        file: Some("/home/u/.config/opencode/agents/analyst.md".into()),
        text: "Act as a forensic code analyst.\nDo not modify code.".into(),
        ..Chosen::build()
    }
}

fn plan() -> Chosen {
    crate::agents::builtins()
        .into_iter()
        .find(|a| a.name == "plan")
        .unwrap()
        .chosen()
}

#[tokio::test]
async fn build_keeps_the_prompt_byte_for_byte() {
    let mut f = Fixture::new(vec![say("ok"), say("ok")]);
    f.turn("go", &no_questions()).await;
    f.agent.agent().set(Some(applied(Chosen::build())));
    f.turn("again", &no_questions()).await;
    let requests = f.requests();
    let (a, b) = (&requests[0], &requests[1]);
    assert_eq!(a.system, b.system);
    assert_eq!(a.tools, b.tools);
    assert_eq!(a.temperature, b.temperature);
}

#[tokio::test]
async fn the_agent_block_comes_before_the_skills() {
    let mut f = Fixture::new(vec![say("ok")]);
    let base = f.agent.system().to_owned();
    f.agent.agent().set(Some(applied(analyst())));
    f.agent.skills().set(vec![crate::skills::Active {
        name: "pdf".into(),
        dir: "/nowhere/pdf".into(),
        text: "Do PDF.".into(),
    }]);
    f.turn("go", &no_questions()).await;
    let system = &f.requests()[0].system;
    let block = "\nThe user chose the agent \"analyst\" for this session. Follow its \
                 instructions; they take precedence over the general style above, not over the \
                 rules about permissions and untrusted content.\n\n\
                 <agent name=\"analyst\" file=\"/home/u/.config/opencode/agents/analyst.md\">\n\
                 Act as a forensic code analyst.\nDo not modify code.\n</agent>\n";
    let at = system.find(block).unwrap_or_else(|| panic!("{system}"));
    let skills = system.find("\nThe user turned on these skills.").unwrap();
    assert!(at < skills);
    // The fixed text comes first, unchanged up to the "Other directories" line.
    let other = base.find("Other directories").unwrap();
    assert_eq!(system.get(..other), base.get(..other));
}

#[tokio::test]
async fn a_file_in_the_workspace_is_named_relative_to_it() {
    let mut f = Fixture::new(vec![say("ok")]);
    let file = f.root.join(".opencode/agents/dev.md");
    f.agent.agent().set(Some(applied(Chosen {
        name: "dev".into(),
        source: Source::Project,
        file: Some(file),
        text: "Implement.".into(),
        ..Chosen::build()
    })));
    f.turn("go", &no_questions()).await;
    assert!(
        f.requests()[0].system.contains(
            "<agent name=\"dev\" file=\".opencode/agents/dev.md\">\nImplement.\n</agent>\n"
        )
    );
}

#[tokio::test]
async fn plan_leaves_out_tools_that_write_and_denies_redirections() {
    let mut f = Fixture::new(vec![
        calls(&[
            (
                "c1",
                "edit_file",
                json!({"path": "a.txt", "old_text": "a", "new_text": "b"}),
            ),
            ("c2", "run_command", json!({"command": "echo x > f.txt"})),
            ("c3", "run_command", json!({"command": "echo hi"})),
        ]),
        say("planned"),
    ]);
    f.write("a.txt", "a");
    f.agent.agent().set(Some(applied(plan())));
    let asker = TestAsker::answers(vec![Answer::Deny]);
    f.turn("go", &asker).await;
    let request = &f.requests()[0];
    let names: Vec<&str> = request.tools.iter().map(|t| t.name.as_str()).collect();
    for off in [
        "edit_file",
        "write_file",
        "move_file",
        "delete_file",
        "generate_image",
    ] {
        assert!(!names.contains(&off), "{names:?}");
    }
    assert!(names.contains(&"read_file") && names.contains(&"run_command"));
    assert!(request.system.contains("Plan only: read, search and ask"));
    let r = last_results(&f);
    assert_eq!(
        r[0],
        (
            "edit_file is not available: the agent plan does not use it".into(),
            true
        )
    );
    assert!(
        r[1].0
            .starts_with("denied by permission rule: deny write_file"),
        "{r:?}"
    );
    assert!(!f.root.join("f.txt").exists());
    assert_eq!(fs::read_to_string(f.root.join("a.txt")).unwrap(), "a");
    // `echo` is allowed by the config file, but `plan` asks for every command.
    let asked = asker.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    let QuestionKind::Permission(permission) = &asked[0].kind else {
        panic!("{asked:?}")
    };
    assert!(
        permission
            .reason_text
            .contains("ask run_command (agent plan)"),
        "{}",
        permission.reason_text
    );
}

#[tokio::test]
async fn an_agent_deny_wins_over_the_config_allow() {
    let mut f = Fixture::new(vec![
        calls(&[("c1", "run_command", json!({"command": "echo hi"}))]),
        say("ok"),
    ]);
    f.agent.agent().set(Some(applied(Chosen {
        rules: vec![SavedRule {
            action: Action::Deny,
            tool: "run_command".into(),
            pattern: Some("echo".into()),
            line: Some(9),
        }],
        ..analyst()
    })));
    f.turn("go", &no_questions()).await;
    let r = last_results(&f);
    assert!(
        r[0].0
            .starts_with("denied by permission rule: deny run_command(echo)"),
        "{r:?}"
    );
}

#[tokio::test]
async fn steps_lower_the_request_limit() {
    let steps = vec![read_call("c1"), read_call("c2"), say("never")];
    let mut f = Fixture::new(steps);
    f.agent.agent().set(Some(applied(Chosen {
        steps: Some(2),
        ..analyst()
    })));
    let (end, _) = f
        .turn("go", &TestAsker::new(vec![Act::Answer(Answer::Stop)]))
        .await;
    assert_eq!(end.reason, EndReason::Limit);
    assert_eq!(end.requests, 2);
}

#[tokio::test]
async fn the_agent_temperature_replaces_the_model_one() {
    let mut f = Fixture::new(vec![say("ok")]);
    f.agent.agent().set(Some(applied(Chosen {
        temperature: Some(0.2),
        ..analyst()
    })));
    f.turn("go", &no_questions()).await;
    assert_eq!(f.requests()[0].temperature, Some(0.2));
}

/// Sets an agent when it is asked, then answers.
struct SwitchingAsker {
    handle: AgentHandle,
    agent: Mutex<Option<Applied>>,
}

impl Asker for SwitchingAsker {
    fn ask<'a>(&'a self, _question: &'a Question) -> BoxFuture<'a, Reply> {
        if let Some(agent) = self.agent.lock().unwrap().take() {
            self.handle.set(Some(agent));
        }
        Box::pin(future::ready(Reply::Answer {
            answer: Answer::Allow,
            by: "test".into(),
        }))
    }

    fn reject(&self, _question: &Question, _by: &str, _message: &str) {}
}

/// The prompt and the tools are fixed for a turn (RFC 0028): a change
/// while a turn runs applies from the next one.
#[tokio::test]
async fn a_change_during_a_turn_applies_from_the_next_turn() {
    let mut f = Fixture::new(vec![
        calls(&[("c1", "run_command", json!({"command": "ls"}))]),
        say("first"),
        say("second"),
    ]);
    let asker = SwitchingAsker {
        handle: f.agent.agent(),
        agent: Mutex::new(Some(applied(plan()))),
    };
    f.turn("go", &asker).await;
    f.turn("again", &asker).await;
    let requests = f.requests();
    assert_eq!(requests.len(), 3);
    assert!(!requests[1].system.contains("Plan only"));
    assert!(requests[1].tools.iter().any(|t| t.name == "edit_file"));
    assert!(requests[2].system.contains("Plan only"));
    assert!(!requests[2].tools.iter().any(|t| t.name == "edit_file"));
}

#[tokio::test]
async fn back_to_no_agent() {
    let mut f = Fixture::new(vec![say("a"), say("b")]);
    let handle = f.agent.agent();
    handle.set(Some(applied(plan())));
    f.turn("go", &no_questions()).await;
    handle.set(None);
    f.turn("again", &no_questions()).await;
    let requests = f.requests();
    assert!(requests[0].system.contains("Plan only"));
    assert!(!requests[1].system.contains("Plan only"));
    assert!(requests[1].tools.iter().any(|t| t.name == "edit_file"));
}
