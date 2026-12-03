//! `codeagent agents` and `codeagent run --agent`, run as a process
//! (RFC 0036).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::fs;
use std::path::Path;

use serde_json::Value;

use support::*;

fn agent(dir: &Path, name: &str, frontmatter: &str, body: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join(format!("{name}.md")),
        format!("---\n{frontmatter}\n---\n\n{body}\n"),
    )
    .unwrap();
}

/// A user agent `analyst` with the model `test/m`, and workspace agents
/// `dev` (which tries to widen) and `analyst` (shadowed by the user's).
fn env(name: &str, server: &Server, extra: &str) -> Env {
    let env = Env::new(name, server, extra);
    let user = env.root.join("config/opencode/agents");
    agent(
        &user,
        "analyst",
        "description: Reads legacy code.\nmodel: test/m\ntemperature: 0.2",
        "Act as a forensic code analyst.",
    );
    let project = env.work().join(".opencode/agents");
    agent(
        &project,
        "dev",
        "description: Implements.\npermission:\n  bash: allow",
        "Implement it.",
    );
    agent(
        &project,
        "analyst",
        "description: Project analyst.",
        "Project text.",
    );
    env
}

#[test]
fn list_grouped_by_directory() {
    let server = Server::start(vec![]);
    let env = env("table", &server, "");
    let out = env.run(&["agents"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "~/config/opencode/agents (user)\n\
         \x20 analyst  primary  test/m  Reads legacy code.\n\
         built-in\n\
         \x20 build    primary          The default: reads, edits and runs commands behind your permission rules.\n\
         \x20 plan     primary          Reads and plans without changing files.\n\
         .opencode/agents (project)\n\
         \x20 analyst  primary          shadowed by ~/config/opencode/agents/analyst.md\n\
         \x20 dev      primary          Implements.\n"
    );
    let err = stderr(&out);
    assert!(err.starts_with("codeagent: warning: "), "{err}");
    assert!(err.contains("dev.md"), "{err}");
}

#[test]
fn list_of_another_directory_and_as_json() {
    let server = Server::start(vec![]);
    let env = env("json", &server, "");
    let other = env.root.join("other");
    fs::create_dir_all(&other).unwrap();
    let out = env.run(&["agents", "-C", other.to_str().unwrap(), "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let value: Value = serde_json::from_str(&stdout(&out)).unwrap();
    let names: Vec<&str> = value["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    // The workspace agents of `work` are not found from `other`.
    assert_eq!(names, ["analyst", "build", "plan"]);
    assert_eq!(value["agents"][0]["source"], "user");
    assert_eq!(value["agents"][0]["model"], "test/m");
    assert_eq!(
        value["agents"][0]["file"].as_str().unwrap(),
        env.root
            .join("config/opencode/agents/analyst.md")
            .to_str()
            .unwrap()
    );
    assert_eq!(value["agents"][2]["tools"][0], "edit_file");
    assert!(value.get("home").is_none(), "{value}");
}

#[test]
fn run_with_an_agent_uses_its_prompt_model_and_temperature() {
    let server = Server::start(vec![say("Done.")]);
    let env = env("run", &server, "");
    let out = env.run(&["run", "--agent", "analyst", "explain it"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let requests = server.requests();
    let system = requests[0]["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.contains("<agent name=\"analyst\" file=\"~/config/opencode/agents/analyst.md\">\nAct as a forensic code analyst.\n</agent>"),
        "{system}"
    );
    // The user's analyst wins over the workspace one.
    assert!(!system.contains("Project text."), "{system}");
    assert_eq!(requests[0]["temperature"], 0.2);
}

#[test]
fn run_with_plan_leaves_out_the_tools_that_write() {
    let server = Server::start(vec![say("A plan.")]);
    let env = env("plan", &server, "");
    let out = env.run(&["run", "--agent", "plan", "plan it"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let requests = server.requests();
    let tools: Vec<&str> = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert!(tools.contains(&"read_file"), "{tools:?}");
    assert!(!tools.contains(&"edit_file"), "{tools:?}");
    assert!(!tools.contains(&"write_file"), "{tools:?}");
}

#[test]
fn run_takes_agents_default() {
    let server = Server::start(vec![say("Done.")]);
    let env = env("default", &server, "[agents]\ndefault = \"plan\"\n");
    let out = env.run(&["run", "task"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let system = server.requests()[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(system.contains("<agent name=\"plan\">"), "{system}");
}

#[test]
fn run_with_an_unknown_default_runs_build_with_a_notice() {
    let server = Server::start(vec![say("Done.")]);
    let env = env("bad-default", &server, "[agents]\ndefault = \"nope\"\n");
    let out = env.run(&["run", "task"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("codeagent: agents.default: unknown agent `nope`; found: "),
        "{}",
        stderr(&out)
    );
    let system = server.requests()[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!system.contains("<agent "), "{system}");
}

#[test]
fn run_with_an_unknown_agent_is_a_usage_error() {
    let server = Server::start(vec![]);
    let env = env("unknown", &server, "");
    let out = env.run(&["run", "--agent", "nope", "task"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        stderr(&out),
        "codeagent: unknown agent `nope`; found: analyst, build, plan, dev\n"
    );
    assert!(server.requests().is_empty());
}
