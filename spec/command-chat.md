# codeagent chat

The `codeagent chat` command, split from [`command.md`](command.md), which
holds the other commands, the conventions, the terminal output rules and the
exit codes. The tool lines, notices and question keys are those of
[`codeagent run`](command.md#codeagent-run).

```sh
codeagent chat [NAME]
codeagent chat [--model PROVIDER/MODEL] [--agent NAME] NAME
codeagent chat --new [--name NAME] [--model PROVIDER/MODEL] [--agent NAME] [DIR]
codeagent chat --continue [--model PROVIDER/MODEL] [--agent NAME]
codeagent chat --questions [NAME...]
codeagent chat --list [--json] [NAME...]
codeagent chat NAME CHOICE [--id ID]
```

Talks to sessions in the terminal with lines of text, without the TUI:
a conversation with one session, or only its questions (see
[`sessions.md`](sessions.md), "Questions"). Useful over a plain SSH
connection, in a second terminal, or from a script.

**Conversation** (`codeagent chat [NAME]`): attaches to session `NAME` as an
answering client named `codeagent chat`. Without `NAME`, or with `--new`, it
first creates a session like `codeagent new -d` (workspace `DIR` or the current
directory, `--name`, `--model` or `CODEAGENT_MODEL`), then attaches. With
`--continue` (`-c`) it attaches to the last session of the current
directory, as `codeagent --continue` does, or creates one with the same note;
`--continue` with a `NAME`, `--new`, `--name`, `--questions`, `--list` or
`--id` is an error (exit `2`).

```
codeagent: attached to codeagent (~/ws/rust/codeagent, anthropic/sonnet); /help lists commands, Ctrl-D detaches
> fix the failing test in tests/parse.rs
Let me look at the test first.
✓ read_file tests/parse.rs (lines 1–80) — 80 lines
── codeagent · ~/ws/rust/codeagent · q4 ──
run_command: cargo test parse
  in       ~/ws/rust/codeagent, timeout 120 s
  part 1   cargo test parse  ask    default for run_command
[y] allow  [a] always  [n] deny  [e] deny with message  [c] cancel turn
? y
✓ run_command cargo test parse — test result: ok. 12 passed
The test passes now.
>
```

- On attach it shows the session's history first: user messages after
  `> `, model text, tool lines, notices and errors. Then it shows what
  happens as it happens; model text appears as it streams.
- The prompt `> ` shows that the session waits for a message. A line typed
  is sent as a message; while a turn runs it is queued by the session. The
  user's own messages are not shown again; messages from other clients are.
- Tool lines, notices and errors are those of `codeagent run`, on standard
  output, coloured when it is a terminal and `NO_COLOR` is not set.
- A change of the model's task list is one dim line in place of the
  `todo` tool line: `tasks 2/5 done · now: Fix the parser`, `tasks 5/5
  done`, `tasks cleared` (see [`tools-model.md`](tools-model.md), "todo").
- A question of the session (permission or limit) is shown like below, in
  "Questions", with the prompt `? `; the next line answers it, with the
  keys of `codeagent run` and `v` for the pager. An answer the server does not
  accept is shown as `not accepted: …` and asked again. A question answered
  elsewhere closes with `answered in tui pts/3: allow`.
- Commands: `/cancel` cancels the running turn, `/model [PROVIDER/MODEL]`
  shows or changes the model (`--default` also saves it, or with no model the
  current one, as `default_model`, as in the TUI), `/usage` prints the tokens used
  (`tokens: in 45.1k, out 3.2k; context 12.3k`), `/status [NAME]` prints the
  status and statistics of the attached session or of session `NAME` as the
  TUI's status box shows them (see [`tui-status.md`](tui-status.md), "Status box"), as text,
  `/stats [7d|30d|all]` prints the statistics over all sessions of the TUI's
  Global tab as text: Totals, Models, and one line per day with its tokens and
  a bar (see [`tui-status.md`](tui-status.md), "Global tab"),
  `/lsp` lists the language servers of the server (name, root, state, the
  sessions that use them, and for a failed one its last stderr line),
  `/lsp restart NAME` and `/lsp stop NAME` restart or stop one (see
  [`tui-boxes.md`](tui-boxes.md), "Language servers"),
  `/skills` prints the skills found for the session's workspace, one per
  line: `*` before an active one, its name, its directory, and its
  description, `shadowed by …`, `changed on disk; …` or `not found any
  more`, then the warnings; `/skills NAME` turns that skill on or off, and
  the change prints as `codeagent: skills: + NAME` (see [`skills.md`](skills.md)),
  `/agent` (alias `/agents`) prints the agents as `codeagent agents` does,
  `*` before the session's, with `changed on disk; …`, or the session's
  agent first with `not found any more`, then the warnings; `/agent NAME`
  sets that agent, and the change prints as `codeagent: agent: plan (was
  build)` (see [`agents.md`](agents.md), "Switching"); `/agents running`
  prints the running sessions once, as the TUI's Running tab shows them
  (see [`tui-boxes.md`](tui-boxes.md), "Running tab"): name, with `*`
  before the attached one, agent, model, state, what it does now (`asks:
  …` for an open question, `-` when idle), how long its turn has run and
  its tokens,
  `/detach` leaves, `/kill` ends the session and leaves, `/help` lists them.
  A `retry` event prints `codeagent: retrying (1/3): …`.
- Sessions: `/sessions` prints the table of `codeagent ls`, with its git
  column (RFC 0050), the attached session marked `*`. `/attach NAME` attaches to another session and shows its history.
  `/new [NAME] [PROVIDER/MODEL]` creates a session in the attached session's
  workspace, with the note of `codeagent new`, and attaches to it; a word with a `/`
  is the model, and without one it is `default_model`. `/models` lists the
  server's models as `codeagent models` does. The session left keeps running, and a
  question open there stays open for other clients; the line on leaving names
  the session attached last.
- `Ctrl-C` cancels the running turn. With no running turn it prints a hint;
  a second `Ctrl-C` within 1 s detaches.
- `Ctrl-D` (end of input) detaches; the session keeps running and `codeagent
  chat NAME` returns to it. When the session ends, `codeagent chat` ends too.
  Exit `0`; `1` if `NAME` is not a session; `2` for more than one `NAME`.

**Questions** (`codeagent chat --questions [NAME...]`): attaches as an answering client
(named `codeagent chat`) to the named sessions, or to all sessions, including
ones created later. It prints each open question and each new one as it
opens, on standard output, reads the answer as a line on standard input,
and keeps running until `Ctrl-C` or end of input (exit `0`). It does not
show the conversation. The keys are those of `codeagent run`; an answer the
server does not accept is shown as `not accepted: …` and asked again.

```
── codeagent · ~/ws/rust/codeagent · q17 · 12:04 ──────────────────────────────────
run_command: cargo build && ./deploy.sh staging
  in       ~/ws/rust/codeagent, timeout 120 s
  part 1   cargo build          allow  allow run_command(cargo build)  config.toml:28
  part 2   ./deploy.sh staging  ask    default for run_command
  model    "Build passes; deploying to staging now."
[y] allow  [a] always  [n] deny  [e] deny with message  [c] cancel turn
> a
  1  run_command(./deploy.sh staging)
  2  run_command(./deploy.sh)
rule [1]>
```

- Diffs are shown in full, with colour when standard output is a terminal
  and `NO_COLOR` is not set; new file content is shown up to 40 lines,
  then `… N more lines, [v] view all`. `v` shows everything through
  `$PAGER` (default `less`), then asks again.
- With several sessions, questions are shown one at a time, oldest first.
- A question answered elsewhere (TUI, other `codeagent chat`) while shown is
  replaced by `answered in tui pts/3: allow`.
- With no open question, it prints `waiting for questions (Ctrl-C to stop)`
  on standard error.

**Questions from the model** (`ask_user`), in the conversation, with
`--questions` and in `codeagent run`, one question after another:

```
── codeagent · ~/ws/rust/codeagent · q18 ──
  Both work with the current code; the choice decides the migration.
? Question from the model (1/2): Which database should the cache use?
  1) SQLite (recommended) — One file next to the binary, no server.
  2) Postgres — Shared with the API; needs the server running.
Answer: a number, or text of your own; "s" skips, "c" cancels the turn
>
```

- A number chooses an option; with `multiple`, several: `1,3` or `1 3`.
  Text after the numbers and a `:` is added (`1,3: keep the old format`).
- A line that is not numbers is a typed answer. `s` declines, `c` cancels
  the turn. A number out of range, or several without `multiple`, asks
  again.
- After the last of several questions the answers are listed and
  `send [y/n]>` asks; `n` starts again at the first question.

**List** (`--list`): prints the open questions, one per line: session, id,
age, summary. `--json` prints the full questions, with all fields of
[`sessions.md`](sessions.md), "Content". Exit `0`, also when there are none.

**Script** (`codeagent chat NAME CHOICE`): answers the open question of
session `NAME` and exits. The form is chosen by the second word: if it is
one of the choices below, this is the script form, otherwise the words are
session names.

| `CHOICE` | Answer |
|----------|--------|
| `allow` | Allow once. |
| `always RULE` | Allow and add `RULE` to the session; must be a rule the server accepts for this call. The words after `always` are joined with spaces. |
| `deny [MESSAGE...]` | Deny, with an optional message for the model. |
| `cancel` | Deny and cancel the turn. |
| `continue`, `stop` | Answer a limit question. |
| `decline` | Decline a question from the model. |

| Option | Meaning |
|--------|---------|
| `--new` | Start a new session and chat with it; takes `DIR` instead of `NAME`. |
| `--name` | With `--new`: as for `codeagent new`. |
| `--model` | The model of a new session; with `NAME`, switch the session to it first. This also resumes a saved session whose model is no longer configured. |
| `--agent` | The agent of a new session (default: `agents.default`); with `NAME` or `--continue`, switch the session to it first. With `--model` too, the model is set first and wins over the agent's. |
| `--questions` | Only answer questions, of the named sessions or all, without their conversations. |
| `--list` | List open questions and exit. |
| `--json` | With `--list`: print JSON. |
| `--id ID` | Answer only if `ID` is still the open question; protects a script from answering a newer question it has not seen. |

Exit codes: `1` if the session has no open question, the id does not match,
the choice does not fit the question, or it was already answered; the
message says which. `2` for a choice that lacks or has extra words, and
for `--id` without `NAME CHOICE`.
