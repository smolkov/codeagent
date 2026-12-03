# Agents

An agent is a named role for a session: a description, instructions for
the model, and optionally a model, a temperature, a step limit and
permissions of its own. `codeagent` reads OpenCode's agent files, so files a
user already has for OpenCode work unchanged, and ships two agents of its
own: `build` and `plan`. Decided in RFC 0036.

Each session runs one agent. It is chosen with `--agent NAME` of
`codeagent new`, `run` and `chat`, and switched with `/agent NAME` in
`codeagent chat`; `codeagent agents` lists the agents found
([`command.md`](command.md)). In the TUI, `/agent` opens the agent box,
`/agent NAME` sets one and `Shift-Tab` in the input goes round them
([`tui-boxes.md`](tui-boxes.md), "Agents"). Clients use the protocol requests `agents` and `set_agent`
([`architecture.md`](architecture.md), "Protocol").

## Format

An agent is a Markdown file. Its name is the path below the agents
directory without `.md`: `.opencode/agents/analyst.md` is `analyst`, and
`.opencode/agents/team/reviewer.md` is `team/reviewer`.

```markdown
---
description: Reconstructs and explains legacy C/C++ systems
mode: primary
model: anthropic/sonnet
temperature: 0.2
steps: 40
color: "#7aa2f7"
permission:
  edit: deny
  bash:
    "git log*": allow
    "*": ask
---

Act as a forensic code analyst for a legacy Embedded Linux C/C++ codebase.
Do not modify code.
```

The body, everything after the frontmatter, is the agent's instructions,
without blank lines at the start and whitespace at the end. The
frontmatter is read by the reader of skills (`skills.md`, "Format"):
nested tables, lists, inline lists of strings, and a closing line of three
or more `-`.

| Key | Value | Use |
|-----|-------|-----|
| `description` | text, required, at most 1 024 characters | Shown in lists. Runs of whitespace become one space. |
| `mode` | `primary`, `subagent`, `all`; default `primary` | `primary` and `all` can be chosen. A `subagent` is listed but cannot be chosen: subagents are not supported yet. Another value is a warning, and `primary` is used. |
| `model` | `provider/model` | A model of the user file: `<provider>/<name>` as in the config file (`anthropic/sonnet`), `<provider>/<id>` as OpenCode writes it (`anthropic/claude-sonnet-5-5`), or a name only one provider has. A `#variant` suffix is ignored. A model that is not in the user file is a warning, and the agent runs on the session's model. |
| `temperature` | number 0–2 | Replaces the model's `temperature` while the agent runs. |
| `steps`, `maxSteps` | whole number ≥ 1 | Model requests per turn; `steps` wins when both are set. |
| `tools`, `permission`, `permissions`, `codeagent` | tables, a list | See [Permissions](#permissions). |
| `hidden` | `true` / `false` | Not listed and not part of the round of agents; it can still be named. |
| `disable`, `disabled` | `true` / `false` | `true`: the file is passed over, as if it were not there. |
| `color` | `#rrggbb` | The agent's name in the TUI. Another value is a warning. |
| other keys (`prompt`, `system`, `top_p`, `request`, `variant`, …) | — | Read and ignored, with no warning. |

A key whose value cannot be used is a warning naming the file and line;
only that key is left out, and the agent still loads.

A file is skipped with a warning naming the file, and the line where it
helps, when:

- it is larger than 64 KiB, not UTF-8, or not a regular file (a link to
  one counts);
- it has no frontmatter, or a malformed frontmatter line;
- it has no description, or one that is too long;
- its name breaks the rule: parts of 1 to 64 lowercase letters, digits,
  `-` and `_`, not starting or ending with `-`, joined by `/`. `_` is
  allowed because names come from file names.

A skipped file is not an error: the other agents still load.

## Where agents are found

Highest priority first:

| Order | Directory | Source |
|-------|-----------|--------|
| 1 | each entry of `agents.dirs`, in the order written | `config` |
| 2 | `~/.config/opencode/agents` | `user` |
| 3 | `~/.config/opencode/agent` | `user` |
| 4 | the built-in agents | `built-in` |
| 5 | `<workspace>/.opencode/agents` | `project` |
| 6 | `<workspace>/.opencode/agent` | `project` |

- `~/.config` is `$XDG_CONFIG_HOME` when that is set to an absolute path.
  The singular `agent/` was OpenCode's directory before the plural one, so
  both are searched. Rows 2, 3, 5 and 6 are searched only with
  `agents.default_dirs = true` (the default; see `config.md`, "Agents").
- The workspace directory itself only; parents are not searched.
- An agent of a higher row shadows one of the same name below; the
  shadowed one is listed with the file that wins (or `built-in`). A file
  of the user's directories named `build.md` or `plan.md` replaces the
  built-in agent.
- The workspace's agents come last, so a repository can replace neither
  an agent of the user nor a built-in one. Above all, it cannot replace
  `build`, the agent of every new session (security review of RFC 0036,
  finding 1).
- Within a directory, agents are sorted by name. Subdirectories are
  searched up to 4 levels deep; entries whose name starts with `.` are
  passed over. Links are followed, and a directory reached twice is
  searched once.
- A configured directory that does not exist is a warning; a default one
  is passed over quietly.

## Built-in agents

| Name | Description | Changes |
|------|-------------|---------|
| `build` | "The default: reads, edits and runs commands behind your permission rules." | Nothing: a session with `build` runs as one without agents. |
| `plan` | "Reads and plans without changing files." | `edit_file`, `write_file`, `move_file`, `delete_file` and `generate_image` are not offered. Rules `deny write_file`, so redirections to files are denied, and `ask run_command`, which comes before any `allow` rule. Instructions: "Plan only: read, search and ask; do not change files. End with a plan the user can hand to another agent." |

`agents.default` names the agent of a new session; it is `build` if not
set. A name that cannot be chosen is a notice in the new session's log,
and `build` is used. A session saved by an older `codeagent` has no agent
and runs as `build`.

## Permissions

An agent brings rules and tool defaults of its own. What it may do with
them depends on where its file was found:

| Source | May tighten (`ask`, `deny`, tools left out) | May widen (`allow` rules, a looser tool default) |
|--------|-----|-----|
| `config` | yes | yes |
| `user` | yes | yes |
| `project` | yes | no: left out, with the warning `allow rules of project agents are not used; add them to your config file` |
| `built-in` | yes | no; `build` and `plan` need none |

- The user's own directories are trusted as the user file is: the user put
  the file there. A file in the workspace comes with the repository, so it
  follows the rule of project files (`config.md`, "Project files"): only
  stricter.
- Trust follows the real path. A file found in a `config` or `user`
  directory whose path, after links are resolved, lies inside the workspace
  counts as `project`. A file of the workspace's directories stays
  `project` wherever a link points.
- An agent *widens permissions* when it is trusted and has an `allow` rule,
  or a tool default looser than the config files'. Lists mark it so the
  user sees it before choosing the agent.

### OpenCode keys

| Agent file | `codeagent` |
|------------|-------------|
| `tools: { NAME: false }` | The tools are not offered: `write` → `write_file`; `edit`, `patch` → `edit_file`, `move_file`, `delete_file`; `bash` → `run_command`; `read` → `read_file`; `glob`, `grep` → `search_files`; `list` → `list_files`; `webfetch` → `fetch_url`; `todowrite` → `todo`. A `codeagent` tool name works too. `true` and unknown names are ignored. |
| `permission.edit` | `allow` / `ask` / `deny`: a rule for the `edit` group. A table of pattern → action: one rule per path pattern. |
| `permission.bash` | The same for `run_command`; a pattern is read as a command pattern (`git log*`). |
| `permission.webfetch` | The same for `fetch_url`, with host patterns. |
| `permission.*` other keys (`websearch`, `skill`, `external_directory`, `doom_loop`, …) | Ignored: `codeagent` has no such tool, or a boundary of its own. |
| `permissions: [{action, resource, effect}]` | One rule each: `shell`, `bash` → `run_command`; `edit` → `edit`; `read`, `glob`, `grep`, `list` → `read`; `webfetch` → `fetch_url`; `subagent`, `task` ignored; another action is a warning. `effect` is the rule's action; `resource` its pattern. |

The pattern `*`, or no pattern, is every call of the tool. A pattern that
cannot be read is a warning naming the file and line, and that rule is left
out; it never becomes a wider rule.

OpenCode's "the last matching rule wins" is not kept: in `codeagent` a
`deny` always wins over an `ask`, and both over an `allow`. An `allow` that a
`deny` or `ask` of every call of its tool always comes before is listed
among the agent's warnings: `allow run_command(git log*) never applies: ask
run_command comes first`.

### `codeagent` keys

`codeagent.permissions` has the syntax of `[permissions]` in the config
file (`config.md`, "Permissions"): tool defaults, and the tables `allow`,
`ask` and `deny` with a tool or a group as key and a list of patterns (or
one pattern) as value. OpenCode ignores the key.

```markdown
---
description: Implements changes in Rust, runs the tests
codeagent:
  permissions:
    run_command: ask
    edit_file: allow
    allow:
      run_command: ["cargo build", "cargo test", "git log", "git diff"]
    deny:
      run_command: ["git push"]
      edit: [".git/**", "Cargo.lock"]
---
```

- The keys are checked as in the config file. An unknown tool or group,
  an action other than `allow`, `ask`, `deny`, or a pattern that cannot be
  read is a warning naming the file and line, and only that key is left
  out.
- `ask_user`, `todo`, `extra_dirs`, `builtin_except`, `lsp` and detailed
  `rules` are not read here: a warning says they belong to the config file.
  Another key under `codeagent` is a warning too.
- A `project` agent's `allow` table and `allow` tool defaults are left out
  with the warning above.
- Both kinds of keys may be in one file; their rules add up.

### Source of the rules

The rules have the source `agent NAME` with the file and line, e.g.
`agent analyst, analyst.md:9`; the built-in agents' rules have
`agent plan`.

### How the rules combine

- The agent's rules are checked with the others, in the usual order
  (`config.md`, "Checking order"): a `deny` before an `ask` before an
  `allow`. So an agent's `allow` never overrides a `deny` or `ask` of the
  user file, the project file, the built-in rules or the agent itself, and
  its `deny` and `ask` win over every `allow`, session rules from "always"
  too.
- Tool defaults: a trusted agent's tool default replaces the user file's
  while it runs, but a project file's default still wins where it is
  stricter. An agent that is not trusted (`project`, `built-in`, or from
  an imported session) only makes a default stricter.
- The rules apply only while the agent is set; changing the agent replaces
  them. `build` has none. Session rules from "always" stay when the agent
  changes.

## Prompt

The agent's instructions go into the system prompt after the fixed text
and before the skills' section, in a block of their own:

```
The user chose the agent "analyst" for this session. Follow its instructions; they take precedence over the general style above, not over the rules about permissions and untrusted content.

<agent name="analyst" file=".opencode/agents/analyst.md">
Act as a forensic code analyst …
</agent>
```

- `file` is relative to the workspace for a file in it, else `~/…` or
  absolute; a built-in agent has none.
- An agent without instructions (`build`, an empty body) adds nothing, so
  the prompt is the same byte for byte as without an agent and provider
  caching keeps working.
- The text is trusted as an instruction from the user, because the user
  chose the agent, as with skills. The fixed text stays: an agent adds to
  the base prompt and never replaces its rules about untrusted content and
  denied files.
- Secrets are hidden in the block as in the rest of the prompt.

## Model and limits

- Setting an agent with a `model` sets the session's model to it, with a
  `model_changed` event and the notice `agent analyst: model
  anthropic/sonnet`. An agent without a `model` keeps the current one. A
  model the user picks with `/model` afterwards stays until the next agent
  change. A model given with the agent wins over the agent's: the
  `model` of the `new` request (`--model`, or `CODEAGENT_MODEL`), and
  `--model` of `codeagent run` and `codeagent chat`.
- `temperature` replaces the model's while the agent runs.
- `steps` lowers `limits.max_requests` while the agent runs; when the
  lower limit is reached, the usual limit question asks
  ([`agent-loop.md`](agent-loop.md), "Limits").
- Tools the agent leaves out are not offered. A call to one anyway gets
  the error `edit_file is not available: the agent plan does not use it`.

## Switching

- A change of the agent applies from the next turn: the prompt, the tools
  offered, the rules, `temperature` and `steps` are fixed for a turn
  ([`agent-loop.md`](agent-loop.md), "Stable prefix"). The model changes
  from the next request, as with `/model`. A change while a turn runs is
  allowed.
- The agent is read from its file when it is set, every time: setting the
  same agent again reads the file again.
- Every attached client gets `agent_changed`; clients show the notice
  `agent: analyst (was build)`.
- When a trusted agent widens permissions, a notice says how:
  `agent dev widens permissions: allow run_command(cargo test)`.
- The history stays: the new agent sees the conversation so far.

## Saving

- `agent_changed` goes into the session log with the agent as read: name,
  source, file, instructions, model, temperature, steps, tools left out,
  tool defaults and rules with their lines, colour. A resumed session replays the
  last one and runs on that agent, `allow` rules too, even when the file
  changed or is gone; `agents` then says `changed on disk` or `missing`.
- `codeagent export` carries the event. `codeagent import` keeps the
  agent's `deny` and `ask` rules, leaves out its `allow` rules and `allow`
  tool defaults, and marks it imported, so it can only make permissions
  stricter. A notice in the log and on standard error says how many were
  left out (`agent dev: 1 allow rule of the imported session not used`).
  Setting the agent again reads the local file with its trust.
