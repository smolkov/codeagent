# Tools

Tools are the actions the model may ask `codeagent` to run: read, list and
search files, change files, run commands, ask a language server. The model sends a tool call with
JSON arguments; `codeagent` checks the permission (see [`config.md`](config.md),
"Permissions"), runs the tool, and sends the result back to the model.

| Tool | Does | Default permission |
|------|------|--------------------|
| [`read_file`](tools-files.md#read_file) | Read lines of a text file. | `allow` |
| [`list_files`](tools-files.md#list_files) | List files and directories by glob. | `allow` |
| [`search_files`](tools-files.md#search_files) | Search file contents by regex. | `allow` |
| [`edit_file`](tools-files.md#edit_file) | Replace exact text in a file, once or several times in one call. | `ask` |
| [`write_file`](tools-files.md#write_file) | Create a file, or replace one. | `ask` |
| [`move_file`](tools-files.md#move_file) | Move or rename a file, link or directory. | `ask` |
| [`delete_file`](tools-files.md#delete_file) | Delete a file, link or directory. | `ask` |
| [`fetch_url`](tools-web.md#fetch_url) | Read a web page or a raw file as text. | `ask`; left out without network |
| [`generate_image`](tools-images.md#generate_image) | Make images from a prompt with the image model, or edit reference images, and save them. | `ask`; only offered with `[tools] image_model` |
| [`run_command`](tools-run.md#run_command) | Run a shell command in the workspace, or start one in the background. | `ask` |
| [`command_output`](tools-run.md#command_output) | Read or stop a background command. | not checked |
| [`lsp`](tools-lsp.md#lsp) | Ask a language server: definitions, references, types, callers, symbols, errors. | `allow`; starting a server asks; only offered when a server is configured or found |
| [`ask_user`](tools-model.md#ask_user) | Ask the user questions with options. | `allow`; only offered when someone can answer |
| [`todo`](tools-model.md#todo) | Keep a task list the user sees. | not checked; `[permissions] todo = "deny"` leaves it out |
| [`report`](tools-model.md#report) | Hand in the result of `codeagent run --report`. | not checked; only offered in `codeagent run --report` |

Statements marked **(assumption)** need a decision from the user.

The tools are specified in parts:

| File | Tools |
|------|-------|
| [`tools-files.md`](tools-files.md) | `read_file`, `list_files`, `search_files`, `edit_file`, `write_file`, `move_file`, `delete_file` |
| [`tools-run.md`](tools-run.md) | `run_command`, background commands, `command_output` |
| [`tools-lsp.md`](tools-lsp.md) | `lsp` |
| [`tools-web.md`](tools-web.md) | `fetch_url` |
| [`tools-images.md`](tools-images.md) | `generate_image`, `/image-gen` |
| [`tools-model.md`](tools-model.md) | `ask_user`, `todo`, `report` |

## Common rules

### Calls and results

- Every tool call gets exactly one result: text for the model, and a flag
  whether it is an error (`is_error`, see [`providers.md`](providers.md)).
- A tool never ends the turn or the session. Anything that goes wrong is an
  error result whose message says what was wrong and, where it helps, what
  to do instead, so the model can correct the call.
- Arguments are checked against the tool's schema first. Missing or wrong
  arguments, unknown argument names, and arguments that were not valid JSON
  are an error result that names the problem; the tool does not run.
- An unknown tool name is an error result that lists the tools.
- Several tool calls in one answer run one after another, in the order the
  model sent them (see [`agent-loop.md`](agent-loop.md), "Tool calls").
  **(assumption)**

### Paths

- A path is relative to the workspace, or absolute. `~` is not expanded.
- Before anything is read or written, the path is resolved: `.` and `..`
  are removed and symbolic links are followed (for a file that does not
  exist yet, its nearest existing parent directory is resolved).
- The resolved path must lie inside the workspace, one of the
  `extra_dirs` or the session's scratch directory (see
  [`sessions.md`](sessions.md), "Scratch directory"); otherwise the call is denied without asking, whatever the
  rules say (see [`config.md`](config.md), "Checking order").
- Results show paths relative to the workspace when they are inside it,
  otherwise absolute.
- Permission patterns of the file tools match the resolved path (see
  [`config.md`](config.md), "Path patterns").

### Text files

- Files are read as UTF-8. Bytes that are not valid UTF-8 are shown as `�`;
  such a file can be read and searched, but `edit_file` refuses it, because
  it could not write the other bytes back unchanged. **(assumption)**
- A file with a NUL byte in its first 8 KiB counts as binary. `read_file`
  and `edit_file` refuse it; `search_files` skips it. **(assumption)**
- Written files are UTF-8. `edit_file` keeps all text outside the replaced
  part byte for byte, including line endings and a missing final newline.

### Secrets in results

Results reach the model, the clients and the saved session with their
secrets replaced by placeholders (RFC 0030; see
[`agent-loop.md`](agent-loop.md), "Secrets"). The tool line says how many:
`✓ read_file config.toml (lines 1–40) — 40 lines, 1 secret hidden`.
`edit_file` and `write_file` put the values of known placeholders back;
`run_command` does not.

### Result size

At most 30 000 characters of a result go to the model. A longer result keeps
its first 20 000 and last 10 000 characters, with a line
`… 12 345 characters cut …` in between. For `run_command` the cut applies
after the output is cleaned (see "run_command"). Results of older answers
may go to the model as placeholders (see [`agent-loop.md`](agent-loop.md),
"Trimmed results"). The TUI shows the full result, kept
up to 1 MiB per call. **(assumption)**

### Permissions

Before a tool runs, its call is checked as described in
[`config.md`](config.md), "Permissions". This table says what each tool
checks, and which rule `a` ("always") proposes in the TUI prompt.

| Tool | Checked before it runs | Checked while it runs | `a` proposes, then wider |
|------|------------------------|-----------------------|--------------------------|
| `read_file` | `path` | — | `read_file(PATH)`, `read_file(DIR/**)` |
| `list_files` | `path` | each entry, with the `list_files` rules | `list_files(PATH/**)` |
| `search_files` | `path` | each file, with the `read_file` rules | `search_files(PATH/**)` |
| `edit_file` | `path` | — | `edit_file(PATH)`, `edit_file(DIR/**)`, `edit(DIR/**)` |
| `write_file` | `path` | — | `write_file(PATH)`, `write_file(DIR/**)`, `edit(DIR/**)` |
| `move_file` | `from` and `to`; below a directory, each entry and where it lands; the moved paths also with the `read_file` rules | — | `move_file(FROM)` with `move_file(TO)` (a directory as `DIR/**`), then `move_file(DIR/**)` for the directory both lie in, `edit(DIR/**)`, wider |
| `delete_file` | `path`; below a directory, each entry; all also with the `read_file` rules | — | `delete_file(PATH)`, `delete_file(DIR/**)`, `edit(DIR/**)` |
| `fetch_url` | the host of the URL; a local or private address needs a rule naming the host | each redirect target on another host; every address the host resolves to | `fetch_url(HOST)` |
| `generate_image` | each file it writes; reference images and the mask with the `read_file` rules | — | `generate_image(PATH)`, `generate_image(DIR/**)`, wider; never `edit(…)` |
| `run_command` | each part of the command; redirection targets as `write_file` / `read_file` | — | each part not yet allowed, with all its words; then fewer words, down to the first word, e.g. `run_command(cargo test parse)`, `run_command(cargo test)`, `run_command(cargo)` |
| `lsp` | `path` (the workspace for `workspace_symbols` without one) | each location in the result, with the `read_file` rules | `lsp(PATH)`, `lsp(DIR/**)` |

`DIR` is the directory of `PATH`, and wider steps go up one directory at a
time, up to the workspace (`./**`); a file in the workspace itself is
proposed as `./NAME`, so the rule does not match that name in other
directories. A path in an extra directory is proposed as an absolute
pattern, up to that directory. Glob characters in names are put in brackets
(`a[*]b.rs`), so a proposed rule matches only what it names. `a` never
proposes a bare tool rule (`run_command`); the user may type one.

For `run_command`, one proposal is a set of rules added together: one for
each part that asks, and a `write_file` or `read_file` rule for each
redirection that asks. There is no proposal when an `ask` rule decided or a
part cannot be checked (see [`config.md`](config.md), "Commands with
several parts"), because no allow rule would change the answer.
**(assumption)**

Checks while a tool runs keep a listing or search from showing what reading
would not:

- `list_files` leaves out entries a `deny` rule of `list_files` (or the
  `read` group) matches, and does not descend into such directories. Entries
  that would ask are listed.
- `search_files` skips files whose `read_file` check is `deny` or `ask`, and
  does not ask for each of them. The result ends with a line
  `(3 files skipped by permission rules; read them with read_file to be asked)`,
  also when nothing matched. Directories that a `read_file` `deny` rule
  matches are not entered; their files are not counted. A symbolic link
  to a file is checked where it points, including the workspace boundary.
- `lsp` leaves out locations, callers and symbols in files whose
  `read_file` check is `deny` or `ask`, and counts them:
  `(2 locations skipped by permission rules)`.
- Entries left out this way are not counted in the 1000-entry and 200-match
  limits.

A call that asks opens a permission question in the session (see below).

### Questions

When a call asks, the tool prepares the `details` of the permission question
(see [`sessions.md`](sessions.md), "Questions") before anything is changed or
run. The details are the same for every client: the TUI, `codeagent chat`,
`codeagent run` on a terminal, or a web UI.

Every question about a file tool has, for each path: the path as the model
wrote it, the resolved path (relative to the workspace, or absolute), and
whether it is in the workspace or in an `extra_dirs` entry.

| Tool | Details |
|------|---------|
| `read_file` | Line range to be read; file size and number of lines. |
| `list_files` | Start directory, glob. |
| `search_files` | Regular expression, `ignore_case`, start path, glob. |
| `edit_file` | Unified diff with 3 lines of context, changed line range, number of occurrences replaced; file size and modification time, used to check again before writing. |
| `write_file` | Whether the file exists; for a new file the full content and its line count, for `overwrite` a unified diff against the old content; directories that will be created. |
| `run_command` | The command line exactly as it will run; working directory; `timeout_s`; the environment variables `codeagent` adds; the parts of the command, each with its own decision (`allow`, `ask`, `deny`) and the rule that decided; redirection targets with their resolved paths. |
| `lsp` | The path (none for `workspace_symbols` without one), the operation, the server's name and its project root. |
| `lsp_start` (starting a language server, see [lsp](tools-lsp.md#lsp)) | The server's name, its command, its project root (the working directory, with `~`), and its extra environment variables. |

For `run_command`, the parts that ask are marked, so the user sees which part
of `cargo build && ./deploy.sh` needs the answer. The proposals for "always"
cover only those parts.

The question is built from the state at the moment it opens. A file that
does not exist or cannot be read gives an error result at once, without a
question; a file that is too large for a diff shows its size and the changed
line range instead. **(assumption)**

### Denied and cancelled calls

| Case | Result for the model (error) |
|------|------------------------------|
| Denied by a `deny` rule | `denied by permission rule: deny run_command(git push --force)`; with the rule's `message`: `denied by permission rule: deny read(.env*): Secrets are not shown …` |
| Denied by a built-in rule (see [`config.md`](config.md), "Built-in rules") | `denied by permission rule: deny read(.env, .env.*): this file usually holds secrets and is not shown to the model. …` |
| Denied by a tool default | `denied: run_command is not allowed` |
| One part of a command denied | `denied by permission rule: deny run_command(rm), for the part "rm -rf target"` |
| Path outside the workspace | `denied: /etc/passwd is outside the workspace` |
| Write into a read-only extra directory | `denied: ~/ws/docs is read-only` |
| Denied by the user (`n`) | `denied by the user` |
| Denied with a message (`e`) | `denied by the user: <message>` |
| `ask` without a client that can answer (`codeagent run` without a terminal) | `denied: needs permission, and no one can answer` |
| Turn cancelled before or while the call ran | `cancelled by the user` (with the output so far, for `run_command`, `list_files` and `search_files`) |

### Cancellation

`run_command` stops as described below. `list_files` and `search_files`
check for cancellation between files and return what they found so far
with `cancelled by the user`. `read_file`, `edit_file` and `write_file` are
short and finish; their result is still recorded. **(assumption)**

### Display

Each call is one line in the TUI conversation (see [`tui-conversation.md`](tui-conversation.md),
"Conversation entries"): marker, tool name, main argument, state. The
"Shown" line of each tool below says what the main argument and the expanded
details are.

The TUI shows the built-in tools by short names; the model, the
configuration and the permission rules keep the real ones:

| Tool | Shown as |
|------|----------|
| `read_file` | `read` |
| `list_files` | `ls` |
| `search_files` | `search` |
| `edit_file` | `edit` |
| `write_file` | `write` |
| `run_command` | `run` |
| others (`lsp`, `ask_user`) | their own name |

The short name is used on the call's summary line, in the prompt bar of a
permission question and in the title of the details view. The rule text of
a question (`asks: default for edit_file`), the rules `a` proposes
(`edit_file(src/**)`), the status box, the settings, configuration errors
and the output of `codeagent chat` and `codeagent run` keep the real name.

## Open questions

1. Should `read_file` also show images (screenshots) to models that accept
   them? See [`providers.md`](providers.md), open question 2.
2. Should `run_command` keep a shell across calls, so `cd` and exported
   variables carry over?
3. Should commands run in a sandbox (no network, writes only inside the
   workspace)? See open question 5 in [`readme.md`](readme.md).
4. ~~Is a tool for fetching web pages wanted?~~ Yes: `fetch_url` (RFC
   0046, see [`tools-web.md`](tools-web.md)).
5. Should rules be able to look at more than the path or command, e.g.
   allow `write_file` only for new files (`overwrite = false`), or limit
   `timeout_s`?
