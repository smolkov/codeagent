//! Agents in sessions (RFC 0036): listing, setting, the model, saving,
//! resuming, importing.

use super::*;
use crate::protocol::AgentsInfo;

/// The directory of agents the fixture's user file names, with
/// `[agents]` extra keys.
fn agents_dir(fx: &Fixture, extra: &str) -> PathBuf {
    let dir = fx.tmp.path().join("agents");
    fs::create_dir_all(&dir).unwrap();
    let mut config = fs::read_to_string(&fx.config).unwrap();
    if !config.contains("[agents]") {
        config.push_str(&format!(
            "\n[agents]\ndirs = [{:?}]\n{extra}",
            dir.display().to_string()
        ));
        fs::write(&fx.config, config).unwrap();
    }
    dir
}

fn write_agent(dir: &Path, name: &str, front: &str, body: &str) {
    fs::write(
        dir.join(format!("{name}.md")),
        format!("---\ndescription: About {name}.\n{front}\n---\n{body}\n"),
    )
    .unwrap();
}

async fn agents_of(c: &mut Client, fx: &Fixture, session: Option<&str>) -> AgentsInfo {
    match c
        .request(Request::Agents {
            workspace: fx.ws.clone(),
            session: session.map(str::to_owned),
        })
        .await
        .unwrap()
    {
        Payload::Agents(info) => *info,
        other => panic!("{other:?}"),
    }
}

async fn set_agent(
    c: &mut Client,
    session: &str,
    name: &str,
) -> std::result::Result<Payload, Error> {
    c.request(Request::SetAgent {
        session: session.into(),
        name: name.into(),
    })
    .await
}

async fn new_with_agent(
    c: &mut Client,
    fx: &Fixture,
    name: &str,
    agent: Option<&str>,
) -> std::result::Result<Payload, Error> {
    c.request(Request::New {
        workspace: fx.ws.clone(),
        name: Some(name.into()),
        model: None,
        skills: Vec::new(),
        agent: agent.map(str::to_owned),
    })
    .await
}

#[tokio::test]
async fn an_agent_is_set_with_its_model_and_survives_a_restart() {
    let first = Script::new(vec![say("one")]);
    let second = Script::new(vec![say("two")]);
    let command = Step::Events(vec![
        Ok(Event::ToolCallStart {
            id: "c1".into(),
            name: "run_command".into(),
        }),
        Ok(Event::ToolCallEnd {
            id: "c1".into(),
            arguments: json!({"command": "echo hi"}),
            signature: None,
        }),
        Ok(Event::Done {
            stop_reason: StopReason::ToolUse,
        }),
    ]);
    let third = Script::new(vec![command, say("three")]);
    let mut fx = Fixture::start(vec![first.clone()]).await;
    fx.add_script(second.clone());
    fx.add_script(third.clone());
    let dir = agents_dir(&fx, "");
    write_agent(
        &dir,
        "analyst",
        "model: fake/two\npermission:\n  bash: deny",
        "Analyse.",
    );
    let mut c = fx.client("tui", true).await;
    let mut other = fx.client("chat", true).await;
    let info = new_session(&mut c, &fx.ws, Some("s")).await;
    // A session without an agent runs `build`.
    assert_eq!(info.agent, "build");
    attach(&mut c, "s").await;
    attach(&mut other, "s").await;

    let info = agents_of(&mut c, &fx, Some("s")).await;
    let names: Vec<&str> = info.agents.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["analyst", "build", "plan"]);
    assert_eq!(info.current.as_ref().unwrap().name, "build");
    assert_eq!(info.agents[0].rules, ["deny run_command"]);

    let Payload::Agents(info) = set_agent(&mut c, "s", "analyst").await.unwrap() else {
        panic!()
    };
    assert_eq!(info.current.as_ref().unwrap().name, "analyst");
    // Every attached client hears of it, then of the model.
    let (from, _) = until(&mut other, |e, _| match e {
        SessionEvent::AgentChanged { from, agent } => {
            assert_eq!(agent.text, "Analyse.");
            Some(from.clone())
        }
        _ => None,
    })
    .await;
    assert_eq!(from, "build");
    let (model, seen) = until(&mut other, |e, _| match e {
        SessionEvent::ModelChanged { model, .. } => Some(model.clone()),
        _ => None,
    })
    .await;
    assert_eq!(model, "fake/two");
    assert!(seen.contains(&SessionEvent::Notice {
        text: "agent analyst: model fake/two".into()
    }));
    assert_eq!(c.list().await.unwrap()[0].agent, "analyst");

    send(&mut c, "s", "a").await;
    turn_end(&mut c).await;
    assert!(first.requests.lock().unwrap().is_empty());
    let system = last_system(&second);
    assert!(system.contains("<agent name=\"analyst\""), "{system}");
    assert!(system.contains("Analyse."));

    // The file changes; the session keeps the text it set.
    write_agent(&dir, "analyst", "model: fake/two", "Changed.");
    drop(c);
    drop(other);
    fx.restart().await;
    let mut c = fx.client("tui", true).await;
    assert_eq!(c.list().await.unwrap()[0].agent, "analyst");
    let current = agents_of(&mut c, &fx, Some("s")).await.current.unwrap();
    assert!(current.changed_on_disk && !current.missing, "{current:?}");
    attach(&mut c, "s").await;
    send(&mut c, "s", "b").await;
    turn_end(&mut c).await;
    let system = last_system(&third);
    assert!(
        system.contains("Analyse.") && !system.contains("Changed."),
        "{system}"
    );
    // Its rules came back too: `bash: deny` denies without a question.
    let messages = third.requests.lock().unwrap()[1].messages.clone();
    let result = messages
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|b| match b {
            crate::provider::Block::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        result.starts_with("denied by permission rule: deny run_command"),
        "{result}"
    );
    fx.stop().await;
}

#[tokio::test]
async fn unknown_agents_are_refused() {
    let fx = Fixture::start(vec![]).await;
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    let Err(Error::Usage(message)) = set_agent(&mut c, "s", "nope").await else {
        panic!()
    };
    assert_eq!(message, "unknown agent `nope`; found: build, plan");
    let refused = new_with_agent(&mut c, &fx, "t", Some("nope")).await;
    assert!(matches!(refused, Err(Error::Usage(_))), "{refused:?}");
    assert_eq!(c.list().await.unwrap().len(), 1);
    // A known one runs from the start.
    new_with_agent(&mut c, &fx, "t", Some("plan"))
        .await
        .unwrap();
    let t = c
        .list()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == "t")
        .unwrap();
    assert_eq!(t.agent, "plan");
    fx.stop().await;
}

#[tokio::test]
async fn the_default_agent_of_new_sessions() {
    let fx = Fixture::start(vec![]).await;
    agents_dir(&fx, "default = \"plan\"\n");
    let mut c = fx.client("tui", true).await;
    let info = new_session(&mut c, &fx.ws, Some("s")).await;
    assert_eq!(info.agent, "plan");
    // An unknown default: `build`, with a notice in the log.
    let config = fs::read_to_string(&fx.config)
        .unwrap()
        .replace("default = \"plan\"", "default = \"gone\"");
    fs::write(&fx.config, config).unwrap();
    let info = new_session(&mut c, &fx.ws, Some("t")).await;
    assert_eq!(info.agent, "build");
    attach(&mut c, "t").await;
    let (text, _) = until(&mut c, |e, _| match e {
        SessionEvent::Notice { text } if text.starts_with("agents.default") => Some(text.clone()),
        _ => None,
    })
    .await;
    assert_eq!(
        text,
        "agents.default: unknown agent `gone`; found: build, plan; build is used"
    );
    fx.stop().await;
}

#[tokio::test]
async fn a_widening_agent_says_so_and_an_import_drops_its_allow_rules() {
    let fx = Fixture::start(vec![]).await;
    let dir = agents_dir(&fx, "");
    write_agent(
        &dir,
        "dev",
        "permission:\n  bash:\n    \"cargo test\": allow\n    \"git push\": deny",
        "Implement.",
    );
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    attach(&mut c, "s").await;
    set_agent(&mut c, "s", "dev").await.unwrap();
    let (text, _) = until(&mut c, |e, _| match e {
        SessionEvent::Notice { text } if text.contains("widens") => Some(text.clone()),
        _ => None,
    })
    .await;
    assert_eq!(
        text,
        "agent dev widens permissions: allow run_command(cargo test)"
    );

    let file = fx.tmp.path().join("s.codeagent.json");
    c.request(Request::Export {
        session: "s".into(),
        path: file.clone(),
    })
    .await
    .unwrap();
    let Payload::Imported {
        session,
        dropped_agent_rules,
        ..
    } = c
        .request(Request::Import {
            path: file,
            name: Some("copy".into()),
        })
        .await
        .unwrap()
    else {
        panic!("not an import")
    };
    assert_eq!(dropped_agent_rules, 1);
    assert_eq!(session.agent, "dev");
    // The copy's agent keeps its deny rule only, and stays stricter only.
    let copy = fs::read_dir(fx.sessions_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            fs::read_to_string(p.join("session.json"))
                .unwrap()
                .contains("\"copy\"")
        })
        .unwrap();
    let log = saved_log(&copy);
    let agent = crate::events::current_agent(&log).unwrap();
    assert!(agent.imported);
    assert_eq!(agent.rules.len(), 1);
    assert_eq!(agent.rules[0].action, crate::config::Action::Deny);
    assert!(log.contains(&SessionEvent::Notice {
        text: "agent dev: 1 allow rule of the imported session not used".into()
    }));
    fx.stop().await;
}

/// `codeagent new --agent analyst --model …`: the model given wins over
/// the agent's; without one, the agent's is used.
#[tokio::test]
async fn a_model_given_wins_over_the_agent_model() {
    let fx = Fixture::start(vec![]).await;
    let dir = agents_dir(&fx, "");
    write_agent(&dir, "analyst", "model: fake/two", "Analyse.");
    let mut c = fx.client("tui", true).await;
    let created = c
        .request(Request::New {
            workspace: fx.ws.clone(),
            name: Some("given".into()),
            model: Some("fake/one".into()),
            skills: Vec::new(),
            agent: Some("analyst".into()),
        })
        .await
        .unwrap();
    assert!(matches!(created, Payload::Session { .. }), "{created:?}");
    new_with_agent(&mut c, &fx, "agents", Some("analyst"))
        .await
        .unwrap();
    let sessions = c.list().await.unwrap();
    let model = |name: &str| {
        sessions
            .iter()
            .find(|s| s.name == name)
            .map(|s| (s.model.clone(), s.agent.clone()))
            .unwrap()
    };
    assert_eq!(model("given"), ("fake/one".into(), "analyst".into()));
    assert_eq!(model("agents"), ("fake/two".into(), "analyst".into()));
    fx.stop().await;
}

/// A session in a turn says what it does now, for the Running tab; an
/// idle one says nothing.
#[tokio::test]
async fn a_session_in_a_turn_says_what_it_does() {
    let command = Step::Events(vec![
        Ok(Event::ToolCallStart {
            id: "c1".into(),
            name: "run_command".into(),
        }),
        Ok(Event::ToolCallEnd {
            id: "c1".into(),
            arguments: json!({"command": "rm -rf build"}),
            signature: None,
        }),
        Ok(Event::Done {
            stop_reason: StopReason::ToolUse,
        }),
    ]);
    let fx = Fixture::start(vec![Script::new(vec![command, say("ok")])]).await;
    let mut c = fx.client("tui", true).await;
    new_session(&mut c, &fx.ws, Some("s")).await;
    assert_eq!(c.list().await.unwrap()[0].running, None);
    attach(&mut c, "s").await;
    send(&mut c, "s", "clean").await;
    // `rm` asks: the turn waits on the question.
    until(&mut c, |e, _| match e {
        SessionEvent::Question(_) => Some(()),
        _ => None,
    })
    .await;
    let info = c.list().await.unwrap().remove(0);
    let running = info.running.expect("in a turn");
    assert!(running.activity.starts_with("run_command"), "{running:?}");
    assert!(running.turn_started.is_some(), "{running:?}");
    assert!(info.question.is_some());
    fx.stop().await;
}
