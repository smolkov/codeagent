//! The agent box, `/agent`, `Shift-Tab` and the agent in the session row
//! (RFC 0036).

#![allow(clippy::wildcard_imports)]

use super::*;
use crate::agents::{Chosen, Mode, Source};
use crate::protocol::{AgentInfo, AgentsInfo, CurrentAgent};

pub(super) fn agent_info(name: &str, source: Source, file: Option<&str>) -> AgentInfo {
    AgentInfo {
        name: name.to_owned(),
        description: format!("About {name}."),
        mode: Mode::Primary,
        source,
        file: file.map(Into::into),
        model: None,
        tools: Vec::new(),
        rules: Vec::new(),
        hidden: false,
        widens: false,
        replaces_builtin: false,
        shadowed_by: None,
        color: None,
    }
}

/// `analyst` (user, with a model), `build`, `plan`, a shadowed project
/// `analyst`, a hidden `dev`, a subagent `reviewer`; the session runs
/// `build`.
pub(super) fn agents_found() -> AgentsInfo {
    let mut analyst = agent_info(
        "analyst",
        Source::User,
        Some("/home/u/.config/opencode/agents/analyst.md"),
    );
    analyst.model = Some("anthropic/opus".into());
    analyst.rules = vec!["deny edit_file".into()];
    let mut plan = agent_info("plan", Source::BuiltIn, None);
    plan.tools = vec!["edit_file".into(), "write_file".into()];
    let mut shadowed = agent_info(
        "analyst",
        Source::Project,
        Some("/ws/project/.opencode/agents/analyst.md"),
    );
    shadowed.shadowed_by = Some("~/.config/opencode/agents/analyst.md".into());
    let mut dev = agent_info(
        "dev",
        Source::Project,
        Some("/ws/project/.opencode/agents/dev.md"),
    );
    dev.hidden = true;
    let mut reviewer = agent_info(
        "reviewer",
        Source::Project,
        Some("/ws/project/.opencode/agents/reviewer.md"),
    );
    reviewer.mode = Mode::Subagent;
    AgentsInfo {
        agents: vec![
            analyst,
            agent_info("build", Source::BuiltIn, None),
            plan,
            shadowed,
            dev,
            reviewer,
        ],
        dirs: vec![
            "/home/u/.config/opencode/agents".into(),
            "/ws/project/.opencode/agents".into(),
        ],
        warnings: vec!["dev.md: allow rules of project agents are not used".into()],
        current: Some(CurrentAgent {
            name: "build".into(),
            source: Source::BuiltIn,
            file: None,
            changed_on_disk: false,
            missing: false,
        }),
        home: Some("/home/u".into()),
    }
}

pub(super) fn agents_request() -> Request {
    Request::Agents {
        workspace: "/ws/project".into(),
        session: Some("project".into()),
    }
}

pub(super) fn agents_answer(info: AgentsInfo) -> Input {
    Input::Response {
        request: agents_request(),
        result: Ok(Payload::Agents(Box::new(info))),
    }
}

fn set_agent_of(effects: &[Effect]) -> Vec<String> {
    requests(effects)
        .into_iter()
        .filter_map(|r| match r {
            Request::SetAgent { name, .. } => Some(name),
            _ => None,
        })
        .collect()
}

fn changed(from: &str, name: &str, color: Option<&str>) -> SessionEvent {
    SessionEvent::AgentChanged {
        from: from.into(),
        agent: Box::new(Chosen {
            name: name.into(),
            color: color.map(Into::into),
            ..Chosen::build()
        }),
    }
}

/// An app with the agent box open on the usual list.
fn choosing_agents() -> App {
    let mut app = app();
    assert_eq!(requests(&command(&mut app, "/agent")), [agents_request()]);
    assert!(app.agents_box.is_none(), "it opens with the answer");
    app.update(agents_answer(agents_found()));
    assert!(app.agents_box.is_some());
    app
}

fn chosen(app: &App) -> Option<String> {
    app.agents_box
        .as_ref()
        .and_then(|b| b.chosen())
        .map(|a| a.name.clone())
}

#[test]
fn the_box_opens_on_the_current_agent_and_enter_sets_another() {
    let mut app = choosing_agents();
    assert_eq!(chosen(&app).as_deref(), Some("build"));
    // Shadowed agents and subagents are passed over; hidden ones count.
    let mut seen = Vec::new();
    for _ in 0..6 {
        app.update(key(KeyCode::Down));
        seen.push(chosen(&app).unwrap());
    }
    assert_eq!(seen, ["plan", "dev", "dev", "dev", "dev", "dev"]);
    app.update(key(KeyCode::Up));
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(set_agent_of(&effects), ["plan"]);
    assert!(app.agents_box.is_none());
}

#[test]
fn enter_on_the_current_agent_and_esc_only_close() {
    let mut app = choosing_agents();
    assert!(set_agent_of(&app.update(key(KeyCode::Enter))).is_empty());
    assert!(app.agents_box.is_none());
    let mut app = choosing_agents();
    app.update(key(KeyCode::Down));
    assert!(requests(&app.update(key(KeyCode::Esc))).is_empty());
    assert!(app.agents_box.is_none());
}

#[test]
fn the_filter_looks_at_names_and_descriptions() {
    let mut app = choosing_agents();
    typed(&mut app, "ANALYST.");
    assert_eq!(chosen(&app).as_deref(), Some("analyst"));
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(set_agent_of(&effects), ["analyst"]);
}

#[test]
fn slash_agent_name_sets_it_and_a_refusal_is_shown() {
    let mut app = app();
    let effects = command(&mut app, "/agent plan");
    assert_eq!(set_agent_of(&effects), ["plan"]);
    app.update(Input::Response {
        request: Request::SetAgent {
            session: "project".into(),
            name: "nope".into(),
        },
        result: Err("unknown agent `nope`; found: build, plan".into()),
    });
    assert!(
        kinds(&app).iter().any(|k| matches!(
            k,
            Kind::Error(text) if text == "unknown agent `nope`; found: build, plan"
        )),
        "{:?}",
        kinds(&app)
    );
}

#[test]
fn the_change_shows_in_the_conversation_and_the_session_row() {
    let mut app = app();
    app.update(live(changed("build", "analyst", Some("#7aa2f7"))));
    assert_eq!(app.session.agent, "analyst");
    assert_eq!(app.agent_color.as_deref(), Some("#7aa2f7"));
    assert_eq!(notices(&app), ["agent: analyst (was build)"]);
    assert!(
        session_row(&mut app).starts_with("project · ~/ws/project · analyst · anthropic/sonnet"),
        "{}",
        session_row(&mut app)
    );
    app.update(live(changed("analyst", "plan", None)));
    assert_eq!(app.session.agent, "plan");
    assert_eq!(app.agent_color, None);
}

#[test]
fn the_agent_is_in_its_colour() {
    let mut app = App::new(settings(true, true), attachment(Vec::new()), Instant::now());
    app.update(live(changed("build", "analyst", Some("#7aa2f7"))));
    let terminal = screen_of(&mut app, 120, 24);
    let buffer = terminal.backend().buffer();
    let row = buffer.area.height - 1;
    let line: String = (0..buffer.area.width)
        .map(|x| buffer[(x, row)].symbol().to_owned())
        .collect();
    let at = line.find("analyst").unwrap();
    let x = u16::try_from(line[..at].chars().count()).unwrap();
    assert_eq!(buffer[(x, row)].fg, Color::Indexed(111));
    // The model next to it is not.
    assert_ne!(buffer[(x + 12, row)].fg, Color::Indexed(111));
}

#[test]
fn shift_tab_goes_round_the_agents() {
    let mut app = app();
    let back_tab = || press(KeyCode::BackTab, KeyModifiers::SHIFT);
    // The agents are asked for first.
    let effects = app.update(back_tab());
    assert_eq!(requests(&effects), [agents_request()]);
    let effects = app.update(agents_answer(agents_found()));
    assert!(app.agents_box.is_none());
    assert_eq!(set_agent_of(&effects), ["plan"]);
    // The next press goes on from the one on its way: built-in first, then
    // the found ones, without hidden ones, shadowed ones and subagents.
    assert_eq!(set_agent_of(&app.update(back_tab())), ["analyst"]);
    app.update(live(changed("build", "analyst", None)));
    assert_eq!(set_agent_of(&app.update(back_tab())), ["build"]);
    assert_eq!(app.focus, Focus::Input);
    // In the conversation, Shift-Tab moves the focus as before.
    app.update(key(KeyCode::Tab));
    assert_eq!(app.focus, Focus::Conversation);
    assert!(set_agent_of(&app.update(back_tab())).is_empty());
    assert_eq!(app.focus, Focus::Input);
}

#[test]
fn the_argument_list_offers_the_agents() {
    let mut app = app();
    typed(&mut app, "/agen");
    let asked = requests(&app.update(key(KeyCode::Tab)));
    assert_eq!(app.editor.text(), "/agent ");
    assert_eq!(asked, [agents_request()]);
    app.update(agents_answer(agents_found()));
    assert!(app.agents_box.is_none(), "only the list asked");
    assert_eq!(values(&app), ["analyst", "build", "plan", "dev"]);
    let build = app
        .arguments()
        .into_iter()
        .find(|v| v.value == "build")
        .unwrap();
    assert!(
        build.description.starts_with("current"),
        "{}",
        build.description
    );
}

#[test]
fn a_question_closes_the_agent_box() {
    let mut app = choosing_agents();
    app.update(live(SessionEvent::Question(Box::new(limit()))));
    assert!(app.agents_box.is_none());
    let mut app = self::app();
    command(&mut app, "/agent");
    app.update(live(SessionEvent::Question(Box::new(limit()))));
    app.update(agents_answer(agents_found()));
    assert!(app.agents_box.is_none());
}

#[test]
fn frame_agents_box() {
    let mut app = choosing_agents();
    app.update(key(KeyCode::Up));
    insta::assert_snapshot!(screen(&mut app, 80, 24));
}

#[test]
fn frame_agents_box_ascii() {
    let mut app = App::new(
        settings(false, true),
        attachment(Vec::new()),
        Instant::now(),
    );
    command(&mut app, "/agent");
    app.update(agents_answer(agents_found()));
    let text = screen(&mut app, 80, 24);
    assert!(text.is_ascii(), "{text}");
    insta::assert_snapshot!(text);
}

/// Three running sessions and a saved one: `project` (attached, working on
/// a tool), `docs` (waiting on a question), `web` (idle), `old` (saved).
fn running_sessions() -> Vec<SessionInfo> {
    let mut project = session(1, "project");
    project.state = State::Working;
    project.agent = "analyst".into();
    project.usage = TokenTotals {
        input_tokens: 40_000,
        output_tokens: 8_100,
        ..TokenTotals::default()
    };
    project.running = Some(crate::protocol::RunningInfo {
        turn_started: Some(1_000_000),
        activity: "read_file src/io.c".into(),
    });
    let mut docs = session(2, "docs");
    docs.state = State::Waiting;
    docs.agent = "plan".into();
    docs.workspace = "~/ws/docs".into();
    docs.turns = 14;
    docs.queued = 2;
    let mut question = permission();
    question.opened = 1_000;
    question.summary = "run_command: make".into();
    docs.question = Some(question);
    docs.running = Some(crate::protocol::RunningInfo {
        turn_started: Some(900_000),
        activity: "run_command make".into(),
    });
    let web = session(3, "web");
    let mut old = session(4, "old");
    old.state = State::Saved;
    vec![project, docs, web, old]
}

/// The box open on the Running tab, with the sessions and a fixed clock.
fn watching_running() -> App {
    let mut app = app();
    app.update(sessions_answer(running_sessions()));
    let effects = command(&mut app, "/agents running");
    assert_eq!(requests(&effects), [Request::List, agents_request()]);
    let open = app.agents_box.as_mut().unwrap();
    assert_eq!(open.tab, crate::tui::agents::Tab::Running);
    open.now_ms = 1_072_000;
    app
}

fn running_chosen(app: &App) -> String {
    let open = app.agents_box.as_ref().unwrap();
    open.running_chosen(&app.sessions, app.session.id)
        .unwrap()
        .name
        .clone()
}

#[test]
fn the_running_tab_selects_and_attaches() {
    let mut app = watching_running();
    // It opens on the attached session; the saved one is not listed.
    assert_eq!(running_chosen(&app), "project");
    for _ in 0..4 {
        app.update(key(KeyCode::Down));
    }
    assert_eq!(running_chosen(&app), "web");
    app.update(key(KeyCode::Up));
    // The selection stays on its session when the list comes again.
    app.update(sessions_answer(running_sessions()));
    assert_eq!(running_chosen(&app), "docs");
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(switches(&effects), ["docs"]);
    assert!(app.agents_box.is_none());
    // Enter on the attached session only closes.
    let mut app = watching_running();
    assert!(switches(&app.update(key(KeyCode::Enter))).is_empty());
    assert!(app.agents_box.is_none());
}

#[test]
fn the_running_tab_asks_every_second() {
    let mut app = watching_running();
    assert!(requests(&app.update(Input::Tick)).contains(&Request::List));
    assert!(requests(&app.update(Input::Tick)).contains(&Request::List));
    // Tab goes to the Agents tab, which does not.
    app.update(key(KeyCode::Tab));
    let ticks: Vec<Request> = (0..2)
        .flat_map(|_| requests(&app.update(Input::Tick)))
        .collect();
    assert_eq!(
        ticks,
        [Request::List],
        "every second tick, as without the box"
    );
    // Left goes back, and asks at once.
    assert_eq!(requests(&app.update(key(KeyCode::Left))), [Request::List]);
}

#[test]
fn a_sets_the_agent_of_another_session() {
    let mut app = watching_running();
    app.update(key(KeyCode::Down));
    let effects = app.update(ch('a'));
    let docs = Request::Agents {
        workspace: "/ws/project".into(),
        session: Some("docs".into()),
    };
    assert_eq!(requests(&effects), std::slice::from_ref(&docs));
    let mut info = agents_found();
    info.current = Some(CurrentAgent {
        name: "plan".into(),
        source: Source::BuiltIn,
        file: None,
        changed_on_disk: false,
        missing: false,
    });
    app.update(Input::Response {
        request: docs,
        result: Ok(Payload::Agents(Box::new(info))),
    });
    let open = app.agents_box.as_ref().unwrap();
    assert_eq!(open.tab, crate::tui::agents::Tab::Agents);
    assert_eq!(open.session, "docs");
    assert_eq!(chosen(&app).as_deref(), Some("plan"));
    // Not the attached session's: the round of Shift-Tab does not use it.
    app.update(key(KeyCode::Up));
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(
        requests(&effects),
        [Request::SetAgent {
            session: "docs".into(),
            name: "build".into(),
        }]
    );
    let effects = app.update(press(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(requests(&effects), [agents_request()]);
}

#[test]
fn frame_running_tab() {
    let mut app = watching_running();
    app.update(key(KeyCode::Down));
    insta::assert_snapshot!(screen(&mut app, 100, 24));
}

#[test]
fn frame_running_tab_narrow() {
    let mut app = watching_running();
    insta::assert_snapshot!(screen(&mut app, 60, 24));
}

#[test]
fn the_line_under_the_running_list() {
    let sessions = running_sessions();
    let docs = sessions.get(1).unwrap();
    assert_eq!(
        crate::tui::view::about_session(docs, 1_130, "·"),
        "docs · ~/ws/docs · 14 turns · 2 queued · question open for 2m 10s"
    );
}
