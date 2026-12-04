# Tools: questions, tasks and reports

The tools that talk to the user or to `codeagent` itself instead of the workspace: questions, the task list, reports. Part of the [Tools](tools.md) specification; the rules for all tools are in its "Common rules".

## ask_user

Asks the user one to four questions together and waits for the answer.
It is not a permission-checked tool: it opens a question of the kind
`ask_user` (see [`sessions.md`](sessions.md), "Questions"), and the answer
is the result.

```json
{
  "questions": [
    {
      "question": "Which database should the cache use?",
      "header": "Database",
      "options": [
        {"label": "SQLite (recommended)", "description": "One file next to the binary, no server."},
        {"label": "Postgres", "description": "Shared with the API; needs the server running."}
      ],
      "multiple": false
    }
  ],
  "context": "Both work with the current code; the choice decides the migration."
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `questions` | yes | 1 to 4 questions. |
| `question` | yes | The full question, at most 500 characters. |
| `header` | no | A short label, at most 16 characters. Default: the question's first line, cut to 16 characters with `…`. |
| `options` | yes | 2 to 6 options. |
| `label` | yes | The option, at most 60 characters. Labels of one question differ (ignoring case). |
| `description` | no | What choosing it means, at most 300 characters. |
| `multiple` | no | `true`: the user may choose several options. Default `false`. |
| `context` | no | Markdown shown above the questions, at most 4 000 characters. |

Texts are trimmed; an empty `header` or `description` counts as missing,
an empty `question` or `label` is an error. A wrong call is an error
result naming the problem (`question 1, option 2: label has 61
characters; at most 60`), and no question opens. The user can always type
an answer instead of, or together with, the options, so the model lists
no "Other" option; the tool description tells it so, and to put the
option it recommends first.

**When it is offered.** The tool is in the request only when someone can
answer: in a session on the server (clients may attach later), and in
`codeagent run` when standard input is a terminal and neither `--yes` nor
`--no-ask` is given. `ask_user = "deny"` in `[permissions]` leaves it out
too (see [`config.md`](config.md), "Permissions"). A call where it is not
offered (e.g. from history), or a question no one can answer, gives the
error `ask_user is not available: no one can answer; decide yourself and
say what you chose in your answer`, with the call shown as denied.

It counts as a tool call against the turn's limits. Waiting for the
answer is not working time in `/status`.

**Results.** A `reply` is a result that is not an error, one block per
question:

```
The user answered:

1. Which database should the cache use?
   SQLite (recommended)

2. Which features should the first version have?
   Search, Export
   The user added: keep the old export format too.
```

A typed text without options reads `The user wrote: …`. `decline` gives
`the user declined to answer; decide yourself, or ask in your final
answer`, also not an error. `cancel` cancels the turn, as for other
questions.

Shown: `ask_user` with the headers; when done, the answers
(`SQLite; Search, Export`).

## todo

The model keeps a short task list for work with several steps (RFC 0046).
It is not a permission-checked tool and changes nothing in the workspace:
the list belongs to the session and is shown to the user.

```json
{
  "items": [
    {"text": "Read the parser", "state": "done"},
    {"text": "Fix the off-by-one", "state": "active"},
    {"text": "Run the tests", "state": "pending"}
  ]
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `items` | yes | The whole list, in order, at most 30 items; it replaces the last one. Empty clears it. |
| `text` | yes | The step, at most 200 characters. |
| `state` | yes | `pending`, `active` or `done`; at most one item is `active`. |

- `text` is made one line: runs of whitespace, newlines included, become
  one space, and escape sequences, control and bidirectional characters
  are taken out, as in [`command.md`](command.md), "Terminal output". Empty
  after that is an error.
- A wrong call is an error result naming the item (`item 2: only one item
  may be active; mark the others pending or done`), and the list stays as
  it was.
- The result is the counts, not the list again, to save tokens: `ok: 2
  done, 1 active, 2 pending`, or `ok: the list is empty`.
- A valid call sends `todo_changed` with the list (see
  [`architecture.md`](architecture.md), "Protocol"). The list is in the
  session log, so a client that attaches late, and a resumed session, show
  the last one. The model sees its own calls in the history; the list is
  not put into the system prompt, which would break its stable prefix.
- Offered in every request, also in `codeagent run`, unless `todo =
  "deny"` in `[permissions]` (see [`config.md`](config.md), "Tool
  defaults"). A call then, e.g. from history, is denied with `todo is not
  available; keep track of the steps yourself`.

Shown: `todo` with the count, `todo 2/5 done` (`todo cleared` for an
empty list). The TUI shows the list itself (see
[`tui-conversation.md`](tui-conversation.md), "Task list");
`codeagent chat` shows one line for each change, `tasks 2/5 done · now:
Fix the off-by-one`, in place of the tool line; `codeagent run` shows no
line for it, only for a failed call. `codeagent run --report` has the last
list (see [`command.md`](command.md), "Reports").

## report

Hands in the result of a run with `codeagent run --report` (RFC 0027; see
[`command.md`](command.md), "Reports"). It is not permission-checked and
changes nothing: the agent keeps the report, and the command prints it.

```json
{
  "status": "partly_solved",
  "summary": "Found two problems; fixed the path check, the other needs a decision.",
  "findings": [
    {"severity": "high", "title": "Path check follows links",
     "file": "src/tools/paths.rs", "line": 41,
     "detail": "A link inside the workspace can point outside it; resolve it first."}
  ],
  "follow_ups": ["Decide whether extra_dirs may hold links."]
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `status` | yes | `solved`, `partly_solved` or `not_solved`. |
| `summary` | yes | What was done and the outcome, at most 4 000 characters. |
| `findings` | no | Problems or facts the task asked for, at most 200. |
| `severity` | yes | `critical`, `high`, `medium`, `low` or `info`. |
| `title` | yes | One line, at most 200 characters. |
| `file` | no | Path relative to the workspace, at most 1 000 characters. |
| `line` | no | Line number, from 1. |
| `detail` | no | What it is, why it matters, how to fix it; at most 4 000 characters. |
| `follow_ups` | no | What is left to do, at most 50 items of at most 1 000 characters. |

Texts are trimmed; an empty `file`, `detail` or follow-up counts as
missing, an empty `summary` or `title` is an error. Unknown fields are
ignored.

- A valid call keeps the report and gives the result `saved: 1 finding`.
  The turn ends after the calls of that answer, without another request
  (see [`command.md`](command.md), "Reports"); a valid call later in the
  same answer replaces the report.
- A wrong call (a missing `status`, an unknown status or severity, a text
  too long, line `0`) is an error result naming the problem
  (`finding 1: severity `urgent` is not one of critical, high, medium,
  low, info`), and nothing is kept.
- Where it is not offered, a call is the error `report is not available
  here; answer in text`.

It counts as a tool call against the turn's limits. Shown: `report` with
the status; when done, the number of findings (`✓ report partly solved —
1 finding`). The report leaves its own calls out of its `tool_calls`.
