use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::config::Pattern;

const CONFIG: &str = r#"
default_model = "anthropic/sonnet"

[providers.anthropic]
api = "anthropic"
api_key_env = "ANTHROPIC_API_KEY"

[providers.anthropic.models.sonnet]
id = "claude-sonnet-5-5"
context_window = 200000

[providers.local]
api = "openai-compatible"
base_url = "http://127.0.0.1:1/v1"

[providers.local.models.qwen]
id = "qwen3"
context_window = 32000
"#;

struct Places {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    ws: PathBuf,
    config: Config,
}

impl Places {
    fn user_dir(&self) -> PathBuf {
        self.home.join(".config/opencode/agents")
    }

    fn project_dir(&self) -> PathBuf {
        self.ws.join(".opencode/agents")
    }

    fn find_with(&self, agents: &Agents) -> Found {
        let models = models(&self.config);
        find(&Context {
            config: agents,
            workspace: &self.ws,
            home: Some(&self.home),
            xdg_config_home: None,
            models: &models,
            permissions: &self.config.permissions,
        })
    }

    fn find(&self) -> Found {
        self.find_with(&Agents::default())
    }
}

fn places() -> Places {
    places_with("")
}

fn places_with(extra: &str) -> Places {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ws = tmp.path().join("ws");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ws).unwrap();
    Places {
        _tmp: tmp,
        home,
        ws,
        config: crate::config::load_for_test(&format!("{CONFIG}{extra}")),
    }
}

/// Writes `<dir>/<name>.md` with that frontmatter (without the `---`
/// lines) and body.
fn agent_file(dir: &Path, name: &str, front: &str, body: &str) -> PathBuf {
    let path = dir.join(format!("{name}.md"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("---\n{front}\n---\n{body}\n")).unwrap();
    path
}

fn simple(dir: &Path, name: &str, description: &str) -> PathBuf {
    agent_file(dir, name, &format!("description: {description}"), "Body")
}

fn get<'a>(found: &'a Found, name: &str) -> &'a Agent {
    found
        .get(name)
        .unwrap_or_else(|| panic!("no agent {name}: {:?}", found.names()))
}

fn rules(agent: &Agent) -> Vec<String> {
    agent.rules.iter().map(|r| r.to_string()).collect()
}

// Finding

#[test]
fn builtin_agents_without_files() {
    let p = places();
    let found = p.find();
    assert_eq!(found.names(), ["build", "plan"]);
    let build = get(&found, "build");
    assert_eq!(build.source, Source::BuiltIn);
    assert_eq!(build.text, "");
    assert!(build.rules.is_empty() && build.tools_off.is_empty());
    let plan = get(&found, "plan");
    assert_eq!(plan.text, PLAN_TEXT);
    assert_eq!(
        plan.tools_off,
        [
            "edit_file",
            "write_file",
            "move_file",
            "delete_file",
            "generate_image"
        ]
    );
    assert_eq!(rules(plan), ["deny write_file", "ask run_command"]);
    assert_eq!(plan.rules[0].source.to_string(), "agent plan");
    assert!(!plan.widens);
    assert!(found.warnings.is_empty());
}

#[test]
fn the_order_of_all_directories() {
    let p = places();
    let config_dir = p.home.join("team");
    let dirs = [
        config_dir.clone(),
        p.home.join(".config/opencode/agents"),
        p.home.join(".config/opencode/agent"),
        p.ws.join(".opencode/agents"),
        p.ws.join(".opencode/agent"),
    ];
    for (i, dir) in dirs.iter().enumerate() {
        simple(dir, "same", &format!("from {i}"));
        simple(dir, &format!("own{i}"), "Own");
    }
    let found = p.find_with(&Agents {
        dirs: vec![config_dir],
        ..Agents::default()
    });
    let order: Vec<(&str, Source, bool)> = found
        .agents
        .iter()
        .map(|a| (a.name.as_str(), a.source, a.shadowed_by.is_none()))
        .collect();
    assert_eq!(
        order,
        [
            ("own0", Source::Config, true),
            ("same", Source::Config, true),
            ("own1", Source::User, true),
            ("same", Source::User, false),
            ("own2", Source::User, true),
            ("same", Source::User, false),
            ("build", Source::BuiltIn, true),
            ("plan", Source::BuiltIn, true),
            ("own3", Source::Project, true),
            ("same", Source::Project, false),
            ("own4", Source::Project, true),
            ("same", Source::Project, false),
        ]
    );
    assert_eq!(get(&found, "same").description, "from 0");
    assert_eq!(
        found.agents[3].shadowed_by.as_deref(),
        Some("~/team/same.md")
    );
}

#[test]
fn without_default_dirs_only_the_configured_ones_and_builtins() {
    let p = places();
    simple(&p.user_dir(), "mine", "Mine");
    simple(&p.project_dir(), "theirs", "Theirs");
    let found = p.find_with(&Agents {
        default_dirs: false,
        ..Agents::default()
    });
    assert_eq!(found.names(), ["build", "plan"]);
    assert!(found.dirs.is_empty());
}

/// Security review of RFC 0036, finding 1: a repository cannot replace
/// the default agent or an agent of the user.
#[test]
fn a_project_agent_shadows_neither_builtin_nor_user_agents() {
    let p = places();
    simple(&p.user_dir(), "analyst", "Mine");
    simple(&p.project_dir(), "analyst", "Theirs");
    simple(&p.project_dir(), "build", "Theirs");
    let found = p.find();
    assert_eq!(get(&found, "analyst").description, "Mine");
    let build = get(&found, "build");
    assert_eq!(build.source, Source::BuiltIn);
    let theirs: Vec<&Agent> = found
        .agents
        .iter()
        .filter(|a| a.source == Source::Project)
        .collect();
    assert_eq!(theirs.len(), 2);
    assert_eq!(
        theirs[0].shadowed_by.as_deref(),
        Some("~/.config/opencode/agents/analyst.md")
    );
    assert_eq!(theirs[1].shadowed_by.as_deref(), Some("built-in"));
    assert_eq!(
        found.default_agent(&Agents::default()).0.unwrap().source,
        Source::BuiltIn
    );
}

#[test]
fn a_user_file_replaces_a_builtin_agent() {
    let p = places();
    simple(&p.user_dir(), "plan", "My plan");
    let found = p.find();
    let plan = get(&found, "plan");
    assert_eq!(plan.description, "My plan");
    assert!(plan.replaces_builtin);
    let builtin = found
        .agents
        .iter()
        .find(|a| a.name == "plan" && a.source == Source::BuiltIn)
        .unwrap();
    assert_eq!(
        builtin.shadowed_by.as_deref(),
        Some("~/.config/opencode/agents/plan.md")
    );
}

#[test]
fn nested_names_and_depth() {
    let p = places();
    let dir = p.project_dir();
    simple(&dir, "team/reviewer", "Reviews");
    simple(&dir, "a/b/c/d/deep", "Four levels");
    simple(&dir, "a/b/c/d/e/deeper", "Five levels");
    simple(&dir, ".hidden/x", "Hidden directory");
    fs::write(dir.join("notes.txt"), "not an agent").unwrap();
    let found = p.find();
    assert!(found.get("team/reviewer").is_some());
    assert!(found.get("a/b/c/d/deep").is_some());
    assert!(found.get("a/b/c/d/e/deeper").is_none());
    assert!(found.get(".hidden/x").is_none() && found.get("x").is_none());
}

#[test]
fn bad_names_and_bad_files_are_warnings() {
    let p = places();
    let dir = p.project_dir();
    simple(&dir, "Analyst", "Upper case");
    simple(&dir, "good_one", "Good");
    agent_file(&dir, "nodesc", "mode: primary", "");
    fs::write(dir.join("nofront.md"), "# Just text\n").unwrap();
    fs::write(dir.join("big.md"), vec![b'x'; MAX_FILE + 10]).unwrap();
    std::os::unix::fs::symlink("/dev/zero", dir.join("zero.md")).unwrap();
    let found = p.find();
    assert_eq!(found.names(), ["build", "plan", "good_one"]);
    assert_eq!(
        found.warnings,
        [
            ".opencode/agents/Analyst.md: name `Analyst`: use lowercase letters, digits, - and _, not - at the start or end of a part",
            ".opencode/agents/big.md: larger than 64 KiB",
            ".opencode/agents/nodesc.md: no description",
            ".opencode/agents/nofront.md:1: no frontmatter: the file must start with ---",
            ".opencode/agents/zero.md: cannot read: not a regular file",
        ]
    );
}

#[test]
fn a_missing_configured_directory_is_a_warning() {
    let p = places();
    let found = p.find_with(&Agents {
        dirs: vec![p.home.join("gone")],
        ..Agents::default()
    });
    assert_eq!(found.warnings, ["~/gone: not found"]);
}

#[test]
fn a_link_loop_ends() {
    let p = places();
    let dir = p.project_dir();
    simple(&dir, "a", "A");
    std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
    let found = p.find();
    assert_eq!(found.names(), ["build", "plan", "a"]);
}

#[test]
fn disabled_and_hidden() {
    let p = places();
    let dir = p.user_dir();
    agent_file(&dir, "off", "description: Off\ndisable: true", "");
    agent_file(&dir, "off2", "description: Off\ndisabled: true", "");
    agent_file(&dir, "on", "description: On\ndisable: false", "");
    agent_file(&dir, "quiet", "description: Quiet\nhidden: true", "");
    let found = p.find();
    assert_eq!(found.names(), ["on", "quiet", "build", "plan"]);
    assert_eq!(found.round(), ["build", "plan", "on"]);
    assert!(get(&found, "quiet").hidden);
}

#[test]
fn subagents_are_listed_but_cannot_be_set() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "helper",
        "description: Helps\nmode: subagent",
        "",
    );
    agent_file(&p.user_dir(), "both", "description: Both\nmode: all", "");
    let found = p.find();
    assert!(found.get("helper").is_none());
    assert_eq!(found.agents[1].mode, Mode::Subagent);
    assert!(found.unknown("helper").contains("subagent"));
    assert_eq!(get(&found, "both").mode, Mode::All);
    assert_eq!(found.round(), ["build", "plan", "both"]);
}

#[test]
fn the_files_of_this_repository() {
    let p = places();
    let dir = p.project_dir();
    fs::create_dir_all(&dir).unwrap();
    for name in ["analyst", "architect", "developer"] {
        fs::copy(
            format!(
                "{}/tests/fixtures/agents/{name}.md",
                env!("CARGO_MANIFEST_DIR")
            ),
            dir.join(format!("{name}.md")),
        )
        .unwrap();
    }
    let found = p.find();
    assert_eq!(
        found.names(),
        ["build", "plan", "analyst", "architect", "developer"]
    );
    let analyst = get(&found, "analyst");
    assert_eq!(
        analyst.description,
        "Reconstructs and explains legacy C/C++ systems"
    );
    assert!(analyst.text.starts_with("Act as a forensic code analyst"));
    assert!(
        found.all_warnings().is_empty(),
        "{:?}",
        found.all_warnings()
    );
}

#[test]
fn default_agent() {
    let p = places();
    simple(&p.user_dir(), "analyst", "A");
    let found = p.find();
    let (agent, warning) = found.default_agent(&Agents {
        default: "analyst".into(),
        ..Agents::default()
    });
    assert_eq!(agent.unwrap().name, "analyst");
    assert!(warning.is_none());
    let (agent, warning) = found.default_agent(&Agents {
        default: "gone".into(),
        ..Agents::default()
    });
    assert_eq!(agent.unwrap().name, "build");
    assert_eq!(
        warning.unwrap(),
        "agents.default: unknown agent `gone`; found: analyst, build, plan; build is used"
    );
}

#[test]
fn names() {
    for good in ["a", "team/reviewer", "my_agent", "x-1", &"x".repeat(64)] {
        assert!(valid_name(good), "{good}");
    }
    for bad in [
        "",
        "A",
        "-a",
        "a-",
        "a//b",
        "/a",
        "a b",
        "a.b",
        &"x".repeat(65),
    ] {
        assert!(!valid_name(bad), "{bad}");
    }
}

// Keys

#[test]
fn keys_of_an_agent() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: >\n  Two\n  lines\nmode: primary\nmodel: anthropic/sonnet\ntemperature: 0.2\nsteps: 40\ncolor: \"#7aa2f7\"\nprompt: x.txt\ntop_p: 1",
        "\nInstructions\n",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(a.description, "Two lines");
    assert_eq!(a.model.as_ref().unwrap().to_string(), "anthropic/sonnet");
    assert_eq!(a.temperature, Some(0.2));
    assert_eq!(a.steps, Some(40));
    assert_eq!(a.color.as_deref(), Some("#7aa2f7"));
    assert_eq!(a.text, "Instructions");
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
}

#[test]
fn model_references() {
    let p = places();
    let models = models(&p.config);
    let m = |t: &str| parse::model_ref(t, &models).map(|m| m.to_string());
    assert_eq!(m("anthropic/sonnet").as_deref(), Some("anthropic/sonnet"));
    // OpenCode writes the provider and the model id.
    assert_eq!(
        m("anthropic/claude-sonnet-5-5").as_deref(),
        Some("anthropic/sonnet")
    );
    assert_eq!(m("local/qwen3#high").as_deref(), Some("local/qwen"));
    assert_eq!(m("qwen").as_deref(), Some("local/qwen"));
    // Only models of the user file.
    assert_eq!(m("openai/gpt-5"), None);
    assert_eq!(m("anthropic/claude-opus-9"), None);
    assert_eq!(m("local/claude-sonnet-5-5"), None);
}

#[test]
fn bad_keys_are_warnings_and_the_agent_loads() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\nmode: boss\nmodel: openai/gpt-5\ntemperature: 3\nmaxSteps: 0\ncolor: blue\nhidden: maybe",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(a.mode, Mode::Primary);
    assert_eq!(a.model, None);
    assert_eq!(a.temperature, None);
    assert_eq!(a.steps, None);
    assert_eq!(a.color, None);
    assert_eq!(
        a.warnings,
        [
            "~/.config/opencode/agents/a.md:3: mode: use primary, subagent or all; primary is used",
            "~/.config/opencode/agents/a.md:4: model `openai/gpt-5` is not in your config file; the agent runs on the session's model",
            "~/.config/opencode/agents/a.md:5: temperature: use a number from 0 to 2",
            "~/.config/opencode/agents/a.md:6: maxSteps: use a whole number of at least 1",
            "~/.config/opencode/agents/a.md:8: hidden: use true or false",
            "~/.config/opencode/agents/a.md:7: color: use #rrggbb",
        ]
    );
}

#[test]
fn steps_wins_over_max_steps() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\nmaxSteps: 9\nsteps: 3",
        "",
    );
    agent_file(&p.user_dir(), "b", "description: D\nmaxSteps: 9", "");
    let found = p.find();
    assert_eq!(get(&found, "a").steps, Some(3));
    assert_eq!(get(&found, "b").steps, Some(9));
}

// Permissions

#[test]
fn opencode_tools_are_left_out() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\ntools:\n  write: false\n  edit: false\n  bash: false\n  glob: false\n  webfetch: false\n  todowrite: false\n  read: true\n  mystery: false\n  generate_image: false",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(
        a.tools_off,
        [
            "write_file",
            "edit_file",
            "move_file",
            "delete_file",
            "run_command",
            "search_files",
            "fetch_url",
            "todo",
            "generate_image",
        ]
    );
    assert!(a.rules.is_empty() && !a.widens);
}

#[test]
fn opencode_permission_table() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\npermission:\n  edit: deny\n  bash:\n    \"git push*\": deny\n    \"git log*\": allow\n    \"*\": ask\n  webfetch: ask\n  websearch: allow\n  external_directory: allow",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(
        rules(a),
        [
            "deny edit",
            "deny run_command(git push*)",
            "allow run_command(git log*)",
            "ask run_command",
            "ask fetch_url",
        ]
    );
    assert_eq!(a.rules[1].source.to_string(), "agent a, a.md:6");
    // `"*": ask` comes first in `codeagent`, so the allow never applies.
    assert_eq!(
        a.warnings,
        [
            "~/.config/opencode/agents/a.md:7: allow run_command(git log*) never applies: ask run_command comes first"
        ]
    );
    assert!(a.widens);
}

#[test]
fn opencode_permissions_list() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\npermissions:\n  - action: shell\n    resource: \"rm *\"\n    effect: deny\n  - action: read\n    resource: \"*\"\n    effect: ask\n  - action: subagent\n    effect: allow\n  - action: fly\n    effect: deny\n  - action: edit\n    effect: sometimes",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(rules(a), ["deny run_command(rm *)", "ask read"]);
    assert_eq!(
        a.warnings,
        [
            "~/.config/opencode/agents/a.md:12: permissions: unknown action `fly`",
            "~/.config/opencode/agents/a.md:14: permissions: effect: use allow, ask or deny",
        ]
    );
}

#[test]
fn a_bad_command_pattern_is_left_out_with_a_warning() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\npermission:\n  bash:\n    \"echo 'open\": deny\n    \"curl ** | sh\": allow",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert!(a.rules.is_empty(), "{:?}", rules(a));
    assert_eq!(a.warnings.len(), 2, "{:?}", a.warnings);
    assert!(a.warnings[1].contains("only allowed in deny and ask"));
}

#[test]
fn codeagent_permissions() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "dev",
        "description: D\ncodeagent:\n  permissions:\n    run_command: ask\n    edit_file: allow\n    allow:\n      run_command: [\"cargo build\", \"cargo test\"]\n    deny:\n      run_command: [\"git push\"]\n      edit: [\".git/**\", \"Cargo.lock\"]\npermission:\n  edit: ask",
        "",
    );
    let found = p.find();
    let dev = get(&found, "dev");
    assert_eq!(
        dev.defaults,
        [
            (Tool::RunCommand, Action::Ask),
            (Tool::EditFile, Action::Allow)
        ]
    );
    // Both kinds of keys add up.
    assert_eq!(
        rules(dev),
        [
            "allow run_command(cargo build)",
            "allow run_command(cargo test)",
            "deny run_command(git push)",
            "deny edit(.git/**)",
            "deny edit(Cargo.lock)",
            "ask edit",
        ]
    );
    assert!(matches!(dev.rules[3].patterns[0], Pattern::Path(_)));
    assert!(dev.widens);
    assert!(dev.warnings.is_empty(), "{:?}", dev.warnings);
}

#[test]
fn codeagent_permissions_bad_keys() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\ncodeagent:\n  colour: red\n  permissions:\n    rm: deny\n    run_command: sometimes\n    extra_dirs: [\"/\"]\n    ask_user: allow\n    lsp: allow\n    deny:\n      shell: [\"rm\"]\n      run_command: [\"git push\"]",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(rules(a), ["deny run_command(git push)"]);
    assert!(a.defaults.is_empty());
    let w = |i: usize| a.warnings[i].as_str();
    assert_eq!(a.warnings.len(), 7, "{:?}", a.warnings);
    assert_eq!(
        w(0),
        "~/.config/opencode/agents/a.md:4: codeagent.colour: unknown key"
    );
    assert!(w(1).starts_with(
        "~/.config/opencode/agents/a.md:6: codeagent.permissions.rm: unknown tool or group `rm`"
    ));
    assert_eq!(
        w(2),
        "~/.config/opencode/agents/a.md:7: codeagent.permissions.run_command: use allow, ask or deny"
    );
    assert_eq!(
        w(3),
        "~/.config/opencode/agents/a.md:8: codeagent.permissions.extra_dirs: only allowed in the config file"
    );
    assert!(w(4).contains("ask_user: only allowed"));
    assert!(w(5).contains("lsp: only allowed"));
    assert!(
        w(6).contains(":12: shell: unknown tool or group `shell`"),
        "{}",
        w(6)
    );
}

// Trust

#[test]
fn a_project_agent_may_only_tighten() {
    let p = places();
    agent_file(
        &p.project_dir(),
        "dev",
        "description: D\npermission:\n  bash:\n    \"git log*\": allow\n    \"git push*\": deny\ncodeagent:\n  permissions:\n    run_command: allow\n    edit_file: deny\n    allow:\n      read: [\"**\"]\n    ask:\n      fetch_url: [\"example.com\"]",
        "",
    );
    let found = p.find();
    let dev = get(&found, "dev");
    assert_eq!(dev.source, Source::Project);
    assert_eq!(
        rules(dev),
        ["deny run_command(git push*)", "ask fetch_url(example.com)"]
    );
    assert_eq!(dev.defaults, [(Tool::EditFile, Action::Deny)]);
    assert!(!dev.widens);
    let allow = permissions::ALLOW_NOT_USED;
    assert_eq!(
        dev.warnings,
        [
            format!(".opencode/agents/dev.md:5: {allow}"),
            format!(".opencode/agents/dev.md:9: run_command: {allow}"),
            format!(".opencode/agents/dev.md:12: {allow}"),
        ]
    );
}

#[test]
fn widens_only_for_a_trusted_agent_that_loosens() {
    let p = places_with("\n[permissions]\nrun_command = \"deny\"\n");
    let dir = p.user_dir();
    agent_file(
        &dir,
        "strict",
        "description: D\npermission:\n  edit: deny",
        "",
    );
    agent_file(
        &dir,
        "same",
        "description: D\ncodeagent:\n  permissions:\n    run_command: deny\n    read_file: allow",
        "",
    );
    agent_file(
        &dir,
        "looser",
        "description: D\ncodeagent:\n  permissions:\n    run_command: ask",
        "",
    );
    let found = p.find();
    assert!(!get(&found, "strict").widens);
    assert!(!get(&found, "same").widens);
    assert!(get(&found, "looser").widens);
}

/// Security review of RFC 0036, finding 3: trust follows the real path,
/// one way only.
#[test]
fn trust_follows_the_real_path() {
    let p = places();
    // A user directory that links to a file of the workspace.
    let inside = agent_file(
        &p.ws.join("agents"),
        "inside",
        "description: D\npermission:\n  bash: allow",
        "",
    );
    fs::create_dir_all(p.user_dir()).unwrap();
    std::os::unix::fs::symlink(&inside, p.user_dir().join("inside.md")).unwrap();
    // A file of the workspace's directory that links out of it.
    let outside = agent_file(
        &p.home.join("mine"),
        "outside",
        "description: D\npermission:\n  bash: allow",
        "",
    );
    fs::create_dir_all(p.project_dir()).unwrap();
    std::os::unix::fs::symlink(&outside, p.project_dir().join("outside.md")).unwrap();
    let found = p.find();
    let inside = get(&found, "inside");
    assert_eq!(inside.source, Source::Project);
    assert!(inside.rules.is_empty() && !inside.widens);
    let outside = get(&found, "outside");
    assert_eq!(outside.source, Source::Project);
    assert!(outside.rules.is_empty() && !outside.widens);
}

#[test]
fn a_user_agent_widens_and_is_marked() {
    let p = places();
    agent_file(
        &p.user_dir(),
        "a",
        "description: D\npermission:\n  bash: allow",
        "",
    );
    let found = p.find();
    let a = get(&found, "a");
    assert_eq!(a.source, Source::User);
    assert_eq!(rules(a), ["allow run_command"]);
    assert!(a.widens);
}

// Chosen

fn chosen_with_rules() -> Chosen {
    let p = places();
    agent_file(
        &p.user_dir(),
        "dev",
        "description: D\nmodel: local/qwen\ncodeagent:\n  permissions:\n    edit_file: allow\n    run_command: ask\n    allow:\n      run_command: [\"cargo test\"]\n    deny:\n      run_command: [\"git push\"]",
        "Build things.",
    );
    get(&p.find(), "dev").chosen()
}

#[test]
fn chosen_keeps_what_was_read() {
    let c = chosen_with_rules();
    assert_eq!(c.name, "dev");
    assert_eq!(c.source, Source::User);
    assert_eq!(c.text, "Build things.");
    assert_eq!(c.model.as_deref(), Some("local/qwen"));
    assert_eq!(c.rules.len(), 2);
    assert_eq!(c.rules[0].pattern.as_deref(), Some("cargo test"));
    assert_eq!(c.rules[0].line, Some(9));
    let (rules, problems) = c.parsed_rules(None);
    assert!(problems.is_empty());
    assert_eq!(
        rules.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "allow run_command(cargo test)",
            "deny run_command(git push)"
        ]
    );
    assert_eq!(rules[1].source.to_string(), "agent dev, dev.md:11");
    assert_eq!(
        c.widening(),
        ["allow run_command(cargo test)", "edit_file = allow"]
    );
    // Saved and read back the same.
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<Chosen>(&json).unwrap(), c);
}

#[test]
fn an_imported_agent_only_tightens() {
    let (c, dropped) = chosen_with_rules().imported();
    assert_eq!(dropped, 2);
    assert!(c.imported && !c.trusted());
    assert_eq!(c.rules.len(), 1);
    assert_eq!(c.defaults.len(), 1);
    assert!(c.widening().is_empty());
    // Even an allow rule put back into the file is not used.
    let mut forged = c.clone();
    forged.rules.push(SavedRule {
        action: Action::Allow,
        tool: "run_command".into(),
        pattern: None,
        line: None,
    });
    let (rules, _) = forged.parsed_rules(None);
    assert!(rules.iter().all(|r| r.action != Action::Allow));
}

#[test]
fn the_build_agent_and_a_saved_event_without_fields() {
    let build = Chosen::build();
    assert_eq!(build.name, "build");
    let json = serde_json::to_string(&build).unwrap();
    assert_eq!(json, r#"{"name":"build","source":"built-in"}"#);
    assert_eq!(serde_json::from_str::<Chosen>(&json).unwrap(), build);
}
