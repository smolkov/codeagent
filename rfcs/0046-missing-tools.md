# Missing tools: task list, several edits, move and delete, fetch, background commands

- RFC: 0046
- Status: done
- Spec: [`spec/tools.md`](../spec/tools.md), the tool table, "Permissions",
  "edit_file", "run_command", "Open questions" 2 and 4;
  [`spec/config.md`](../spec/config.md), "Tool defaults", "Tool groups",
  "Sandbox"; [`spec/tui-conversation.md`](../spec/tui-conversation.md),
  "Conversation entries", "Activity line";
  [`spec/security.md`](../spec/security.md), "Entry points and guards"

## Summary

Five things other coding agents offer and `codeagent` does not, in the
order they pay off. Each is a step of its own and can be dropped alone.

1. **`edits` for `edit_file`:** several replacements in one file in one
   call, applied together or not at all.
2. **`todo`:** the model keeps a short task list for the turn; the TUI shows
   it.
3. **`move_file` and `delete_file`:** with path rules, instead of `mv` and
   `rm` through `run_command`.
4. **`fetch_url`:** read a web page or a raw file as text (open question 4
   of `tools.md`).
5. **Background commands:** `run_command` with `background: true`, and
   `command_output` to read and stop them (a dev server, a watcher).

## Motivation

- Changing a function in three places today takes three `edit_file` calls,
  three questions and three round-trips; the file is in a broken state
  between them.
- On long tasks the model loses track of what is left. A list it writes and
  rewrites keeps the plan in the context and shows the user where it is.
- `rm` and `mv` go through `run_command`: the question shows a command, the
  rules are command rules (`run_command(rm)` allows deleting anything), and
  RFC 0045 cannot undo them. A file tool gets path rules and snapshots.
- The model cannot read the docs of a crate version or an issue the user
  names; it guesses or runs `curl`, which asks as a command and returns raw
  HTML.
- A server started with `&` is stopped when the call ends (`tools-run.md`,
  "run_command"), so the model cannot start one and test against it.

## Scope

In: the five tools and arguments, their permissions and groups, their
display in the TUI, the tool descriptions and spec sections.

Out:

- Web search: needs a search API and a key; see open question 2.
- Sub-agents (a `task` tool): follows RFC 0036.
- Images in `read_file`: `providers.md`, open question 2.
- A shell that keeps state across calls (`tools.md`, open question 2).

## Design

### Several edits

`edit_file` takes `edits: [{old_text, new_text, replace_all}]` in place of
the three single fields (one form or the other; both is a usage error). The
edits apply in order to the text as the edits before them left it. If one
fails, nothing is written and the error names it (`edit 2 of 3: old_text
not found …`). One question shows one diff of the whole change. At most 50
edits **(proposal)**. Result: `edited src/a.rs: 3 edits (lines 12, 40–44,
90)`.

### Task list

`todo` takes the whole list each time: `items: [{text, state}]`, `state` one
of `pending`, `active`, `done`; at most 30 items, one `active`. Not checked
by permissions, like `ask_user`; `[permissions] todo = "deny"` leaves it out
**(proposal)**. The result is `ok` and the counts, not the list again, to
save tokens.

- The list belongs to the session and is replaced by each call. It is in
  the event log (`todo_changed`), so a resumed or late client shows it.
- The TUI shows the list above the activity line while a turn runs, with
  `✓` for done and the active item bold; at most 8 rows, the active one
  visible. After the turn it folds to `3/5 done`, until all items are
  done. No key shows or hides it: `Ctrl-T` is taken by the tool previews
  (changed after acceptance, by the user's decision in step 2).
- `codeagent run` prints nothing for it; `--report` gets the last list.
- `codeagent chat` prints one line for each change, `tasks 2/5 done · now:
  Fix the parser` (open question 3).

### Move and delete

- `move_file {from, to, overwrite}` renames a file or directory inside the
  workspace; parent directories of `to` are created. Without `overwrite` an
  existing `to` is an error.
- `delete_file {path, recursive}` removes a file, or with `recursive` a
  directory and what is below it. It never follows links: a link is removed,
  not its target.
- Both are in the `edit` group, default `ask`, checked by path: `from` and
  `to` both as `edit`, and every file below a directory with the `read`
  rules too, so a `deny` below makes the call fail before anything changes.
  `.git/` and the other built-in denied paths stay denied.
- With RFC 0045, the old content is saved before the change, as for
  `write_file`. A directory with more than 1000 entries is refused already
  now: the limit also bounds the walk for the checks (step 3).
- Decided in step 3: the moved or deleted paths themselves, not only those
  below a directory, are also checked with the `read` rules, so `move_file
  .env a.txt` cannot pass the secret rules; a move across file systems is
  an error, not a copy; the report lists moves and deletes as changes
  (`moved` with `from`, `deleted`).

### Fetching pages

`fetch_url {url, max_chars}`: `GET` of an `http`/`https` URL, with the
same HTTP crate as the providers but a client of its own (no proxy, no
redirects, a resolver that checks addresses; changed in step 4).

- HTML becomes Markdown-like text (headings, lists, code blocks, links);
  other text types are returned as they are; binary types are an error.
- Limits: 10 s timeout, 5 MiB read, `max_chars` default 20 000, cut as in
  "Result size".
- Redirects are followed up to 5 times, each target checked again. Addresses
  on loopback, link-local and private networks are refused unless a rule
  names the host, so a page cannot steer the call into the local network.
- Default `ask`; rules match the host, `fetch_url(docs.rs)`,
  `fetch_url(*.github.com)`; `a` proposes the host. A new group `web`.
- The URL is shown in full in the question: a URL can carry data out (file
  contents in the query string). Secret placeholders in a URL stay
  placeholders; values are never put back into it.
- With `[sandbox] network = false`, `fetch_url` is left out of requests.
- The result is data, like tool output, and the system prompt says so;
  secrets in it are hidden (RFC 0030).
- Decided in step 4, after its security review (`spec/security.md`,
  "Findings", 0046): HTML is converted by our own code on html5ever's
  tokenizer, not `html2text`, which took quadratic time on nested
  elements; no proxy, so the address check holds; the connection's resolver
  checks every address (no DNS rebinding); a redirect to another host that
  asks stops the call and names the target; `max_chars` is at most 30 000,
  what any result can give the model.

### Background commands

- `run_command` with `background: true` starts the command as now, but
  returns at once with an id (`bg1`), the first output of the first 2 s,
  and `running`. Same permission check as a foreground call.
- `command_output {id, stop}` returns the output since the last read and
  the state (`running`, `exit code N`, `killed by signal N`); with `stop`,
  the group gets `SIGTERM`, then `SIGKILL` 2 s later. Not checked by
  permissions: it only touches commands this session started.
- At most 4 per session; the output kept is the last 1 MiB of each. They end
  with the session, with `/clear`, and when the server stops; not when a
  turn ends. The status box lists them, with a key to stop one.
- Sandbox, environment and process group as for any `run_command`.
- Decided in step 5: `command_output` also takes `wait_s` (0–60), so the
  model need not poll; the status box numbers the running commands and a
  digit stops one after a yes, through a new request `stop_command`
  (protocol 15); the 16 newest commands stay readable; ids go on after a
  resume; `timeout_s` with `background` is an error. A command outside the
  sandbox outlives a server killed with `SIGKILL` (an accepted risk in
  `spec/security.md`).

## Dependencies

- `html5ever` (its tokenizer only) for `fetch_url`, and `url` as a direct
  dependency (already used by reqwest), reviewed in step 4. `html2text`
  was proposed first and dropped (see "Fetching pages").

## Spec changes

- `spec/tools.md`: the table; "edit_file" (`edits`); new sections `todo`,
  `move_file`, `delete_file`, `fetch_url`, `command_output`; "run_command"
  (`background`); "Permissions" (rows and proposals); open questions 2 and
  4 answered or narrowed.
- `spec/config.md`, "Tool defaults", "Tool groups", "Rules": the new keys,
  the `web` group, host patterns; "Sandbox": `fetch_url` without network.
- `spec/tui-conversation.md`: the task list, the display of the new tools.
- `spec/tui-status.md`: background commands in the status box.
- `spec/architecture.md`, "Protocol": `todo_changed`, a new version.
- `spec/security.md`: rows for `fetch_url` (web pages, an attacker's page)
  and background commands.
- `readme.md`: the new tools and permission keys.

## Implementation plan

1. **Several edits**
   - Status: done
   - Files: `src/tools/edit_file.rs`, `spec/tools.md`
   - Result: `edits` works; one diff, one question.
   - Tests: unit tests: edits in order, one failing edit writes nothing, both
     forms given, the limit, CRLF; `ci/bench.sh` before and after.
2. **Task list**
   - Status: done
   - Files: `src/tools/todo.rs`, `src/protocol/`, `src/tui/`
   - Result: the tool, the event, the list in the TUI, saved and replayed.
   - Tests: tool tests for the checks; frame snapshots of the list running
     and folded; replay on attach.
3. **Move and delete**
   - Status: done
   - Files: `src/tools/move_file.rs`, `src/tools/delete_file.rs`,
     `src/permissions/`
   - Result: both tools with path rules and the `edit` group.
   - Tests: a `deny` below a directory fails the call before any change; a
     link is removed, not followed; paths outside the workspace; `.git/`.
4. **Fetching pages**
   - Status: done
   - Files: `src/tools/fetch_url.rs`, `src/permissions/`, `Cargo.toml`
   - Result: the tool, host rules, the `web` group.
   - Tests: a local test server: HTML to text, size and time limits,
     redirects into a private address refused, a binary type; `ci/audit.sh`.
5. **Background commands**
   - Status: done
   - Files: `src/tools/run_command.rs`, `src/tools/command_output.rs`,
     `src/session/`, `src/tui/status.rs`
   - Result: start, read, stop; ended with the session and `/clear`.
   - Tests: start `sleep` and a printing loop, read twice, stop, the limit of
     4, the output kept, server stop ends them.

## Alternatives

- **`apply_patch` with a unified diff** in place of `edits`: one call for
  several files, but models get line numbers and context wrong often, and
  exact text already fails safely.
- **Keeping the task list in the system prompt:** it would break the stable
  prefix (RFC 0028) on every change.
- **`fetch_url` through `run_command curl`:** no host rules, raw HTML, and
  the sandbox network setting is all or nothing.

## Open questions

1. ~~Are all five wanted, or only some, and in this order?~~ All five, in
   this order.
2. ~~Is a `web_search` tool wanted, and with which service (it needs a
   key)?~~ Out of scope (see Scope); a later RFC.
3. ~~Should `todo` be shown in `codeagent chat` too?~~ Yes, one line for
   each change (step 2).
4. ~~Should private addresses need a rule (as proposed), or be refused
   always?~~ A rule naming the exact host, without `*.` (step 4).
