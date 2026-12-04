//! Agents as text: `codeagent agents` and `/agent` in `codeagent chat` (see
//! `spec/command.md`, "codeagent agents").

use std::path::Path;

use crate::agents::{Mode, Source};
use crate::output::{Align, columns};
use crate::protocol::{AgentInfo, AgentsInfo};
use crate::skills::display;
use crate::text::safe::terminal;

/// The agents grouped by directory, in order of priority: a heading per
/// directory (`~/.config/opencode/agents (user)`, `built-in`), then one
/// line per agent: name, mode, model and what it is about. With `current`,
/// the session's agent is marked `*`; one not found any more comes first.
/// Without agents, the directories searched. Text from files is cleaned of
/// escape sequences.
pub fn table(info: &AgentsInfo, workspace: &Path, current: bool) -> String {
    let show = |p: &Path| display(p, workspace, info.home.as_deref());
    let session = info.current.as_ref().filter(|_| current);
    let mark = |agent: &AgentInfo| {
        let is = session
            .is_some_and(|c| !c.missing && c.name == agent.name && agent.shadowed_by.is_none());
        if !current {
            String::new()
        } else if is {
            "* ".to_owned()
        } else {
            "  ".to_owned()
        }
    };
    // Headings and rows, aligned over all rows.
    let mut headings: Vec<Option<String>> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    if let Some(c) = session.filter(|c| c.missing) {
        headings.push(None);
        rows.push(vec![
            format!("* {}", c.name),
            String::new(),
            String::new(),
            match &c.file {
                Some(file) => format!("not found any more: {}", show(file)),
                None => "not found any more".to_owned(),
            },
        ]);
    }
    let mut last: Option<String> = None;
    for agent in &info.agents {
        let heading = heading(agent, &info.dirs, &show);
        headings.push((last.as_ref() != Some(&heading)).then(|| heading.clone()));
        last = Some(heading);
        let changed = session.is_some_and(|c| {
            c.changed_on_disk && c.name == agent.name && agent.shadowed_by.is_none()
        });
        rows.push(vec![
            format!("{}{}", mark(agent), agent.name),
            agent.mode.name().to_owned(),
            agent.model.clone().unwrap_or_default(),
            about(agent, changed),
        ]);
    }
    let mut out = String::new();
    if info.agents.is_empty() && rows.is_empty() {
        out.push_str("no agents found; searched:\n");
        for dir in &info.dirs {
            out.push_str(&format!("  {}\n", terminal(&show(dir))));
        }
        return out;
    }
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|c| terminal(c).into_owned()).collect())
        .collect();
    let lines = columns(&rows, &[Align::Left, Align::Left, Align::Left]);
    for (line, heading) in lines.iter().zip(headings) {
        if let Some(heading) = heading {
            out.push_str(&terminal(&heading));
            out.push('\n');
        }
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The warnings, one line each: `warning: …`, cleaned.
pub fn warnings(info: &AgentsInfo) -> String {
    info.warnings
        .iter()
        .map(|w| format!("warning: {}\n", terminal(w)))
        .collect()
}

/// The directory an agent was found in, with its source.
fn heading(
    agent: &AgentInfo,
    dirs: &[std::path::PathBuf],
    show: &dyn Fn(&Path) -> String,
) -> String {
    match found_in(agent, dirs) {
        Some(dir) => format!("{} ({})", show(dir), agent.source.name()),
        None => Source::BuiltIn.name().to_owned(),
    }
}

/// The directory an agent was found in: the first one searched that holds
/// its file, else the file's own directory; `None` when built in.
pub fn found_in<'a>(agent: &'a AgentInfo, dirs: &'a [std::path::PathBuf]) -> Option<&'a Path> {
    let file = agent.file.as_deref()?;
    Some(
        dirs.iter()
            .find(|d| file.starts_with(d))
            .map(|d| d.as_path())
            .or_else(|| file.parent())
            .unwrap_or(file),
    )
}

/// The description, or who shadows it; with what is special about it.
fn about(agent: &AgentInfo, changed: bool) -> String {
    if let Some(by) = &agent.shadowed_by {
        return format!("shadowed by {by}");
    }
    let mut parts = Vec::new();
    if changed {
        parts.push("changed on disk".to_owned());
    }
    parts.push(agent.description.clone());
    if agent.mode == Mode::Subagent {
        parts.push("subagents are not supported yet".to_owned());
    }
    if agent.hidden {
        parts.push("hidden".to_owned());
    }
    if agent.replaces_builtin {
        parts.push("replaces the built-in agent".to_owned());
    }
    if agent.widens {
        parts.push("widens permissions".to_owned());
    }
    parts.join("; ")
}

/// The running sessions as `/agents running` in `codeagent chat` prints
/// them: the session attached marked `*`, its agent, model, state, what it
/// does now, how long its turn has run and its tokens. `now_ms`:
/// milliseconds since 1970.
pub fn running_table(
    sessions: &[crate::protocol::SessionInfo],
    attached: u64,
    now_ms: u64,
) -> String {
    use crate::events::State;
    let mut rows = vec![
        ["NAME", "AGENT", "MODEL", "STATE", "NOW", "TURN", "TOKENS"]
            .map(str::to_owned)
            .to_vec(),
    ];
    let running: Vec<_> = sessions
        .iter()
        .filter(|s| s.state != State::Saved)
        .collect();
    if running.is_empty() {
        return "no running session\n".to_owned();
    }
    for s in &running {
        let now = match (&s.question, &s.running) {
            (Some(q), _) => format!("asks: {}", q.summary),
            (None, Some(r)) => r.activity.clone(),
            (None, None) => "-".to_owned(),
        };
        let turn = s.running.as_ref().and_then(|r| r.turn_started).map_or_else(
            || "-".to_owned(),
            |at| crate::text::status::duration(now_ms.saturating_sub(at)),
        );
        let mark = if s.id == attached { "* " } else { "  " };
        rows.push(vec![
            format!("{mark}{}", s.name),
            s.agent.clone(),
            s.model.clone(),
            crate::text::sessions::state_name(s.state).to_owned(),
            now,
            turn,
            crate::text::tokens(s.usage.input_tokens.saturating_add(s.usage.output_tokens)),
        ]);
    }
    if let Some(head) = rows.first_mut()
        && let Some(name) = head.first_mut()
    {
        *name = format!("  {name}");
    }
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|c| terminal(c).into_owned()).collect())
        .collect();
    let mut out = String::new();
    for line in columns(&rows, &[Align::Left; 7]) {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::protocol::CurrentAgent;

    fn agent(name: &str, source: Source, file: Option<&str>) -> AgentInfo {
        AgentInfo {
            name: name.into(),
            description: format!("About {name}."),
            mode: Mode::Primary,
            source,
            file: file.map(PathBuf::from),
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

    fn info() -> AgentsInfo {
        let mut analyst = agent(
            "analyst",
            Source::User,
            Some("/h/.config/opencode/agents/analyst.md"),
        );
        analyst.model = Some("anthropic/sonnet".into());
        let mut dev = agent("dev", Source::Project, Some("/w/.opencode/agents/dev.md"));
        dev.hidden = true;
        let mut shadowed = agent(
            "analyst",
            Source::Project,
            Some("/w/.opencode/agents/analyst.md"),
        );
        shadowed.shadowed_by = Some("~/.config/opencode/agents/analyst.md".into());
        AgentsInfo {
            agents: vec![
                analyst,
                agent("build", Source::BuiltIn, None),
                agent("plan", Source::BuiltIn, None),
                shadowed,
                dev,
            ],
            dirs: vec![
                "/h/.config/opencode/agents".into(),
                "/h/.config/opencode/agent".into(),
                "/w/.opencode/agents".into(),
                "/w/.opencode/agent".into(),
            ],
            warnings: vec!["bad.md: no description\x1b]52;c;eA==\x07".into()],
            current: None,
            home: Some("/h".into()),
        }
    }

    #[test]
    fn grouped_by_directory() {
        assert_eq!(
            table(&info(), Path::new("/w"), false),
            "~/.config/opencode/agents (user)\n\
             \x20 analyst  primary  anthropic/sonnet  About analyst.\n\
             built-in\n\
             \x20 build    primary                    About build.\n\
             \x20 plan     primary                    About plan.\n\
             .opencode/agents (project)\n\
             \x20 analyst  primary                    shadowed by ~/.config/opencode/agents/analyst.md\n\
             \x20 dev      primary                    About dev.; hidden\n"
        );
        assert_eq!(warnings(&info()), "warning: bad.md: no description\n");
    }

    #[test]
    fn the_current_agent_is_marked() {
        let mut info = info();
        info.current = Some(CurrentAgent {
            name: "analyst".into(),
            source: Source::User,
            file: Some("/h/.config/opencode/agents/analyst.md".into()),
            changed_on_disk: true,
            missing: false,
        });
        let text = table(&info, Path::new("/w"), true);
        assert!(
            text.contains(
                "\n  * analyst  primary  anthropic/sonnet  changed on disk; About analyst.\n"
            ),
            "{text}"
        );
        // The shadowed one of the same name is not marked.
        assert!(text.contains("\n    analyst  primary"), "{text}");
        info.current = Some(CurrentAgent {
            name: "gone".into(),
            source: Source::User,
            file: Some("/h/.config/opencode/agents/gone.md".into()),
            changed_on_disk: false,
            missing: true,
        });
        let text = table(&info, Path::new("/w"), true);
        assert!(
            text.starts_with(
                "  * gone                                not found any more: \
                 ~/.config/opencode/agents/gone.md\n~/.config"
            ),
            "{text}"
        );
    }

    #[test]
    fn no_agents_names_the_directories() {
        let info = AgentsInfo {
            agents: Vec::new(),
            dirs: vec!["/h/.config/opencode/agents".into()],
            warnings: Vec::new(),
            current: None,
            home: Some("/h".into()),
        };
        assert_eq!(
            table(&info, Path::new("/w"), false),
            "no agents found; searched:\n  ~/.config/opencode/agents\n"
        );
    }

    /// Security review of RFC 0036, finding 2: a repository's agent cannot
    /// write escape sequences to the terminal.
    #[test]
    fn escape_sequences_are_removed() {
        let mut info = info();
        if let Some(a) = info.agents.get_mut(4) {
            a.description = "x\x1b]52;c;aGFja2Vk\x07y".into();
            a.name = "d\x1b[2Jev".into();
        }
        let text = table(&info, Path::new("/w"), false);
        assert!(!text.contains('\x1b'), "{text:?}");
        assert!(
            text.contains("dev      primary                    xy; hidden"),
            "{text}"
        );
    }

    #[test]
    fn the_running_sessions() {
        use crate::events::State;
        use crate::protocol::{RunningInfo, SessionInfo};
        let session = |id: u64, name: &str, state: State| SessionInfo {
            id,
            name: name.into(),
            workspace: "~/ws".into(),
            path: "/ws".into(),
            model: "test/m".into(),
            state,
            created: 0,
            updated: 0,
            turns: 0,
            queued: 0,
            question: None,
            usage: Default::default(),
            tmp: None,
            agent: "build".into(),
            running: None,
            git: None,
        };
        let mut a = session(1, "a", State::Working);
        a.running = Some(RunningInfo {
            turn_started: Some(1_000),
            activity: "read_file x\x1b[2J".into(),
        });
        a.agent = "plan".into();
        let sessions = [
            a,
            session(2, "b", State::Idle),
            session(3, "c", State::Saved),
        ];
        assert_eq!(
            running_table(&sessions, 2, 73_000),
            "  NAME  AGENT  MODEL   STATE    NOW          TURN    TOKENS\n\
             \x20 a     plan   test/m  working  read_file x  1m 12s  0\n\
             * b     build  test/m  idle     -            -       0\n"
        );
        assert_eq!(running_table(&sessions[2..], 2, 0), "no running session\n");
    }
}
