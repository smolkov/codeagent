# Git in the session row

- RFC: 0050
- Status: done
- Milestone: none
- Spec: [`spec/tui.md`](../spec/tui.md), "Layout" (session row);
  [`spec/tui-status.md`](../spec/tui-status.md), "Token counters", "Status
  box"; [`spec/architecture.md`](../spec/architecture.md), "Protocol";
  [`spec/config.md`](../spec/config.md), "TUI";
  [`spec/command.md`](../spec/command.md), "codeagent ls";
  [`spec/commit.md`](../spec/commit.md), "Git"; [`spec/security.md`](../spec/security.md)

## Summary

The session row shows the git state of the session's workspace: the
branch, how far it is ahead of and behind its upstream, and a merge or
rebase in progress. It does not count files. The server reads it with a
few cheap, safe `git` calls that do not scan the work tree, keeps it per
session, and refreshes it after the session's own changes and now and then
for changes made elsewhere. Clients get it in the session info they
already ask for. The status box gains a Git section, and `codeagent ls` a
`GIT` column with the branch (and `git` in `--json`).

## Motivation

The model edits files and runs commands; the user wants to see at a glance
where the repository stands: still on the right branch, commits not yet
pushed or not yet pulled, a merge or rebase left half done. Today that
needs a second terminal. Other coding agents and most shell prompts show
the branch in their status line.

## Scope

In:

- The git state of a session's workspace, read by the server.
- The session row of the TUI, its order of leaving parts out on a narrow
  terminal, and ASCII symbols.
- A Git section in the status box (`/status`), and so in `/status` of
  `codeagent chat`.
- `git` in `SessionInfo`; a `GIT` column in `codeagent ls` (and so in
  `/sessions` of `codeagent chat`), and `git` in `codeagent ls --json`.
- A setting to turn it off.

Out:

- Counts of staged, changed, untracked or conflicting files: decided
  against, to keep the row short and the read cheap (no scan of the work
  tree).
- Writing anything to the repository (no `git fetch`, no index refresh).
- Remote state beyond what is already known locally: ahead and behind are
  against the upstream as last fetched.
- The stash count: decided against; it would need one more call.
- Submodules' own state.
- A git column in the TUI's session list: the session row shows the
  attached session's branch.
- Other version control systems.

## Design

### What is read

Up to four calls in the workspace, each `git --no-pager -c
core.fsmonitor=false -c core.quotepath=false …` with the environment of
`codeagent commit` (`GIT_PAGER=cat`, `GIT_TERMINAL_PROMPT=0`,
`GIT_OPTIONAL_LOCKS=0`, `LC_ALL=C`), standard input closed, and without
the provider keys, as every child of the server (`spec/tools-run.md`,
"run_command"):

| Call | Gives |
|------|-------|
| `rev-parse --show-toplevel --git-dir --git-path MERGE_HEAD …` | whether this is a repository, and the paths that name an operation in progress |
| `symbolic-ref --quiet --short HEAD` | the branch; it fails on a detached head |
| `rev-parse --short HEAD` | the commit, for a detached head only |
| `for-each-ref --format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket) refs/heads/BRANCH` | the upstream's name, ahead and behind; empty without an upstream |

None of them looks at the work tree or the index, so the cost does not grow
with the size of the repository, and nothing is written.

| Field | Shown |
|-------|-------|
| `branch`, or the short commit when detached | `main`, `@a1b2c3d` |
| `ahead`, `behind` against the upstream, as last fetched; absent without one | `↑2 ↓1` |
| `operation`: merge, rebase, cherry-pick, revert, bisect in progress | `(rebase)` |

A workspace that is not in a repository, a missing `git`, a failed call or
a timeout gives no git state: the row shows nothing, and the log says why
once per session.

The workspace may be a directory below the repository's root; the state is
the repository's.

### When it is read

The server keeps the state per running session, and reads it again:

- when the session starts or is resumed;
- after each tool call that may change files ends: `edit_file`,
  `write_file`, `move_file`, `delete_file`, `generate_image`, and every
  `run_command` (a command may commit, switch branches or write);
- at the end of a turn;
- every 10 s while a client is attached, for changes made outside the
  session (another terminal that switches branches, pushes or pulls); not
  for sessions without clients.

At most one read runs per session at a time, at most one every 2 s; a
trigger during a read is remembered and runs once after it. A read has a
2 s time limit and reads at most 64 KiB of output; past that it gives up
for this time, and after three timeouts in a row the session stops reading
until the next turn ends.

### On the wire

`SessionInfo` gains `git: Option<GitInfo>` with the fields above
(the upstream counts and `operation` optional). It is optional on the wire,
so the protocol version stays the same. Clients take it from the `list`
answers they already ask for (the TUI every 2 s) and from `attach`; no new
event, so nothing goes into the session log. A saved session has none.

### Session row

After the workspace:

```
project · ~/ws/project · main ↑2 ↓1 · build · anthropic/sonnet · 1/3 · 12.3k/200k · in 45.1k out 3.2k
project · ~/ws/project · main (rebase) · build · …
project · ~/ws/project · @a1b2c3d · build · …
```

- Ahead and behind are left out when zero; a branch in step with its
  upstream, or without one, is only its name.
- In ASCII (`tui.symbols`), `↑` and `↓` become `^` and `v`: `main ^2 v1`.
- The branch name is in the `accent` colour, an operation in progress in
  the `warning` colour, the rest dim, as now.
- On a narrow terminal the parts are left out in this order: the tokens,
  the workspace, ahead and behind (the branch stays), the agent, the
  branch; then the rest is cut with `…` (`spec/tui-status.md`, "Token
  counters", gains the git parts).
- A branch name comes from the repository: control characters and escape
  sequences are removed, and a name longer than 32 cells is cut with `…`.

### Status box

The Session tab gains a section after "Session":

```
│ Git                                                                          │
│   branch       main  ↑2 ↓1 against origin/main                               │
│   in progress  rebase                                                        │
│   read         4s ago                                                        │
```

Without git state: `git  not a repository` or the reason (`git not
found`, `timed out`). `session_status` carries the same `GitInfo` and, for
the box, the upstream's name and when it was read. `/status` in `codeagent
chat` prints the section as text, as it does the others.

### `codeagent ls`

A `GIT` column after the workspace, as in the session row: the branch or
`@a1b2c3d`, with `↑2 ↓1` and `(rebase)` when they apply (ASCII as in the
TUI). Empty for a saved session, a workspace outside a repository, and
when `[tui] git = false`. The branch name is cleaned and cut as in the
session row. `/sessions` of `codeagent chat` prints the same table.

```
codeagent  ~/ws/rust/codeagent  main ↑2   anthropic/sonnet  build    waiting  12m  ? run_command: cargo test parse
docs       ~/ws/docs            draft     local/qwen        analyst  idle     2h
old        ~/ws/old                       local/qwen        build    saved    3d
```

`--json` gains `git`: `branch`, `detached`, `ahead`, `behind`,
`operation`, or `null`.

### Setting

`[tui] git = true` (default). `false` hides it in the TUI; a project file
may set `false` but not `true`. The server reads the setting of the
session's workspace and does not run `git` at all when it is `false`.

### Code

| Place | Change |
|-------|--------|
| `src/git.rs` (new) | The safe `git` runner moves here from `src/commit/git.rs`, which uses it; `state(dir) -> Result<GitInfo>`. |
| `src/session/` | The cached state, the triggers, the rate limit and the time limit; reads run on a blocking task, never in the actor. |
| `src/protocol/` | `GitInfo`; `SessionInfo.git`; the status box's extra fields. |
| `src/tui/view/info.rs` | The git part of the session row and its place in the order of leaving out. |
| `src/text/status.rs` | The Git section, shared by the TUI and `codeagent chat`. |
| `src/text/sessions.rs` | The `GIT` column of the `codeagent ls` table, also used by `/sessions` of `codeagent chat`. |
| `src/command/ls.rs` | `git` in `--json`. |
| `src/config/` | `[tui] git`. |

### Security

The checklist of `spec/security.md`:

1. **Input:** the repository (attacker: a cloned repository): its
   `.git/config` and branch names. Only the branch name, two counts and
   the operation reach the client; no file names.
2. **Writes:** nothing; `GIT_OPTIONAL_LOCKS=0` keeps the index as it is.
3. **Child process:** `git`, without a shell, with fixed arguments, the
   options of `codeagent commit` that keep repository config from running
   programs (`core.fsmonitor=false`; `rev-parse`, `symbolic-ref` and
   `rev-list` run no diff drivers, text conversion, filters or hooks),
   and without provider keys.
4. **Terminal:** the branch name is cleaned and cut.
5. **Limits:** 2 s, 64 KiB, one read per session at a time and every 2 s
   at most, backing off after timeouts.
6. **Project file:** may only turn it off.

## Spec changes

- `spec/tui.md`, "Layout": the session row's git part.
- `spec/tui-status.md`, "Token counters": the order of leaving parts out;
  "Status box": the Git section.
- `spec/architecture.md`, "Protocol": `SessionInfo.git`, the status's git
  fields.
- `spec/config.md`, "TUI": `git`; "Project files": may only be `false`.
- `spec/command.md`, "codeagent ls": the `GIT` column and `git` in
  `--json`; `spec/command-chat.md`: `/sessions` shows it too.
- `spec/commit.md`, "Git": the runner is shared with the git state.
- `spec/security.md`, "Entry points and guards": a row for the git state.

## Implementation plan

1. **Reading the git state**
   - Status: done
   - Files: `src/git.rs` (new), `src/commit/git.rs`, `spec/commit.md`
   - Result: `git::state(dir)` gives the branch (or the detached commit),
     the upstream counts and the operation in progress; `codeagent commit`
     uses the shared runner unchanged.
   - Tests: in throw-away repositories: a branch without an upstream, one
     ahead and behind a local upstream, a detached head, a repository
     before its first commit, a merge and a rebase in progress, a
     subdirectory of the workspace, not a repository; a `.git/config` with
     `core.fsmonitor` pointing to a script that writes a file: the file is
     never written; the index file is not modified; the commit tests pass
     unchanged.

2. **The state in the session**
   - Status: done
   - Files: `src/session/`, `src/protocol/`, `src/config/`,
     `spec/architecture.md`, `spec/config.md`, `spec/security.md`
   - Result: `SessionInfo.git` and the status's git fields, refreshed by
     the triggers, rate-limited and time-limited; `[tui] git = false`
     stops it; a project file may only turn it off.
   - Tests: server tests with a session in a throw-away repository: the
     state after start; after a `run_command` that switches the branch, the
     new branch; two quick triggers give one read; a `git` stub that sleeps gives a
     timeout and backs off; `false` in the user file or the project file
     runs no `git`; `true` in a project file is refused.

3. **Session row**
   - Status: done
   - Files: `src/tui/view/info.rs`, `spec/tui.md`, `spec/tui-status.md`
   - Result: the git part after the workspace, its colours, ASCII, the
     order of leaving out, the cleaned and cut branch name.
   - Tests: snapshots: a branch, ahead and behind, a rebase in progress,
     detached, no repository, ASCII, 60 and 120 columns; a branch
     name with an escape sequence is shown without it.

4. **Status box, chat and `ls`**
   - Status: done
   - Files: `src/text/status.rs`, `src/tui/view/status_box.rs`,
     `src/text/sessions.rs`, `src/command/ls.rs`, `spec/tui-status.md`,
     `spec/command.md`, `spec/command-chat.md`
   - Result: the Git section in `/status` of the TUI and of `codeagent
     chat`; the `GIT` column of `codeagent ls` and `/sessions`; `git` in
     `codeagent ls --json`.
   - Tests: the section as text for each state; a snapshot of the box; the
     `ls` table with a branch, ahead and behind, a rebase, a detached head,
     a saved session and no repository (empty cell), a branch name with an
     escape sequence; `ls --json` with and without git state; the server
     test of `codeagent ls` in a throw-away repository shows the branch.

5. **Docs**
   - Status: done
   - Files: `readme.md`, `CHANGELOG.md`, `todo.md`, `rfcs/readme.md`
   - Result: the readme's TUI section shows the git part and the setting.
   - Tests: `cargo fmt`, `clippy -D warnings`, `cargo test`, `ci/check.sh`.

## Alternatives

- **Read git in the TUI.** Simpler, but the TUI may not run where the
  workspace is (a remote session, a later web UI), and every client would
  run `git` on its own.
- **A crate (`gix`, `git2`).** No child process, but a large dependency
  (and C code for `git2`) for one call; `codeagent commit` already runs
  `git` safely. The project's rule is an RFC for each new crate.
- **`git status --porcelain=v2 --branch`.** One call that also counts
  staged, changed, untracked and conflicting files, but it scans the work
  tree, which is slow in a large repository; the counts were left out, so
  the cheaper calls are enough.
- **Watch the file system.** Finds outside changes at once, but needs a
  watcher per workspace (inotify limits, network file systems); the 10 s
  refresh is enough for a status line.
- **A `git_changed` event.** Pushes changes at once, but would go into the
  session log or need a new kind of message that is not logged; the 2 s
  `list` refresh the TUI already does is quick enough.

## Open questions

None; see "Decisions".

## Decisions

- No stash count (2026-12-03).
- The setting is `[tui] git`, not a section of its own (2026-12-03).
- The symbols are `↑2 ↓1` (ASCII `^2 v1`), not Starship's `⇡2 ⇣1`
  (2026-12-03).
- The refresh every 10 s while a client is attached stays, without a
  setting of its own (2026-12-03).
- `codeagent ls` gets a `GIT` column; the TUI's session list does not
  (2026-12-03).
- Accepted with these decisions (2026-12-04):
  - The colours as proposed: the branch in `accent`, an operation in
    progress in `warning`, the rest dim.
  - The server reads `[tui] git` when the session starts or is resumed and
    at the end of each turn; a change takes effect then.
  - "The log says why once per session" is the server's log, not the
    session's event log.
- Built (2026-12-04): `for-each-ref` with `%(upstream:short)` and
  `%(upstream:track)` takes the place of `rev-list --left-right --count`;
  one call gives the upstream's name for the status box as well as the
  counts, and it too reads no work tree.
