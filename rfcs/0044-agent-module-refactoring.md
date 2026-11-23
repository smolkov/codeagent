# Refactoring the agent module

- RFC: 0044
- Status: draft
- Milestone: none; it prepares the ground for RFC 0036 (agents)
- Spec: [`spec/architecture.md`](../spec/architecture.md), "Components",
  "Layers", "Project tree"; [`spec/agent-loop.md`](../spec/agent-loop.md)
  (no change of behaviour)

## Summary

`src/agent/` is reordered without any change of behaviour:

- **Name:** the loop moves to `src/turn/`, and its struct `Agent` becomes
  `Runner` **(proposal)**. The word "agent" is left to RFC 0036, where it
  means a role the user picks.
- **Shared types:** session events and questions move to a new module
  `src/events/`. Clients, the protocol and the session then use them without
  depending on the loop.
- **Smaller files:** `mod.rs` (about 1400 lines) and `tests.rs` (about 1900
  lines) are split by topic, so that no file is longer than about 800
  lines.

Every event, question, message, saved record and protocol message stays the
same, both on the wire and on disk.

## Motivation

- **Two meanings of "agent".** RFC 0036 adds `src/agents/` (roles: prompt,
  model, permissions) and step 3 changes `src/agent/`. Then `agent::Agent` and
  `agents::Agent` would be different things one letter apart. The spec
  already calls the loop the "agent loop" and its unit a "turn".
- **Clients depend on the loop.** About 45 files in `tui/`, `text/`,
  `protocol/`, `session/`, `server/`, `report/` and `command/` import from
  `crate::agent`. Most of them only need `SessionEvent`, `State`, `Question`,
  `Answer`, `Choice` and similar types. In the layers of
  `spec/architecture.md`, the protocol sits above the loop, yet the wire
  format is defined inside the loop module.
- **Files too large to read in parts.** `mod.rs` holds the shared handles,
  the turn, tool calls, three kinds of questions, `ask_user`, `report`,
  secrets and the text of provider errors. `tests.rs` is more than twice the
  limit in `AGENTS.md`. RFC 0036 adds the agent's prompt, temperature, step
  limit and tools to this module, so it would grow further.

## Scope

In:

- moving and renaming modules and types;
- splitting files;
- updating imports everywhere;
- updating the module table and tree in `spec/architecture.md`.

Out:

- any change of behaviour;
- changes to the format of events, the protocol or the saved session;
- the "Context" component (`src/context/`, planned);
- RFC 0036 itself.

## Design

### `src/events/` (new)

The types that leave the loop and go out to sessions, the protocol and
clients:

| File | From | Holds |
|------|------|-------|
| `mod.rs` | `agent/events.rs` | `SessionEvent`, `State`, `CallState`, `CallResult`, `ToolCallEvent`, `EndReason`, `TurnEnd`, `EventSink`, `retry_text`, `active_skills` |
| `question.rs` | `agent/question.rs` | `Question`, `QuestionKind`, `Permission`, `AskUser`, `AskCall`, `Limit`, `CallInfo`, `SessionRef`, `TurnInfo`, `Answer`, `Choice`, the `*_CHOICES`, `Reply`, `Closed` |

The `Asker` trait and `PolicyAsker` stay in the loop **(proposal)**. They are
how a turn asks a question, and the only things outside the loop that use
them are the parts that drive a turn (`session/`, `text/asker.rs`).

Layer: `events` sits next to `provider` and `tools`, below the loop. The loop,
the session, the protocol and the clients all use it, and it uses none of
them.

### `src/clock.rs` (new)

`today`, `now_secs`, `now_ms` and `date_of` move here from `agent/prompt.rs`
**(proposal)**. They are used by the session, the TUI, `text/status.rs` and
`command/`, and they have nothing to do with prompts.

### `src/turn/`

| File | Holds |
|------|-------|
| `mod.rs` | `Runner` (formerly `Agent`), `Setup`, construction, restore and repair, accessors, `run_turn`; module docs |
| `handles.rs` | `ModelHandle`, `SkillsHandle`, `CancelReason` |
| `run.rs` | `turn`: requests, `Budget`, `Stop`, the limit question, images that were refused |
| `calls.rs` | `CallIn`, `calls_of`, `run_calls`, `one_call`, `emit_call`, the permission and LSP-start questions, `wait`, `Decided` |
| `ask.rs` | `ask_user`, `report_call`, `offers_ask_user`, `tool_specs` |
| `secrets.rs` | `with_secrets`, `hide_in_details`, `hide_in_message`, `restore_secrets` |
| `errors.rs` | `error_message`, `refuses_images`, `refused_images_hint`, `has_images` |
| `asker.rs` | `Asker`, `PolicyAsker` |
| `history.rs`, `input.rs`, `stream.rs`, `prompt.rs`, `system_prompt.md` | unchanged apart from moving |

The methods stay on `Runner`. They are split across files with one `impl
Runner` block in each file, which keeps private fields private. File sizes
are a guide: if a file goes past about 500 lines, it is split again by the
same rule.

### Tests

`turn/tests.rs` becomes `turn/tests/`:

| Module | Tests |
|--------|-------|
| `mod.rs` | `Fixture`, `TestAsker`, `ScriptedProvider`, script helpers, `check_history`, `check_request` |
| `basic.rs` | plain answer, tool round trip, `end_turn` with calls, full output |
| `permissions.rs` | denied and wrong calls, permission answers, allow always, no one to answer |
| `cancel.rs` | cancelling while streaming, waiting, or running a command; command output |
| `limits.rs` | request and tool-call limits, the budget of a new turn |
| `errors.rs` | provider errors, a stream that ends early, context too long, `max_tokens`, busy provider |
| `ask_user.rs` | the `ask_user` tests |
| `lsp.rs` | the `lsp` module |
| `requests.rs` | shared prefix, cleaned output, unchanged reads, trimming, signatures, scratch |
| `secrets.rs` | the secrets tests |
| `images.rs` | the `refused_images` module |

Test names stay unchanged, so that a diff of `cargo test -- --list`, with
module paths removed, shows the same set.

### Re-exports

The old paths are not kept as aliases: every import is changed in the same
step. A `pub use` from `turn` of the event types would bring back the
dependency this RFC removes.

## Spec changes

- `spec/architecture.md`, "Components": a row for "Events" (session events and
  questions); "Agent loop" names `src/turn/`.
- `spec/architecture.md`, "Layers": `events` sits next to `provider` and
  `tools`.
- `spec/architecture.md`, "Project tree": `events/`, `clock.rs`, and `turn/`
  with its files in place of `agent/`.
- `spec/agent-loop.md`: no change; it describes behaviour, not modules.
- `rfcs/0036-agents.md`, "Code" and step 3: `src/turn/` in place of
  `src/agent/`.

## Implementation plan

1. **Events and clock out of the loop**
   - Status: todo
   - Files: `src/events/`, `src/clock.rs`, `src/agent/` (fewer modules),
     `src/lib.rs`, every importer, `spec/architecture.md`
   - Result: clients, the protocol, the session and reports import from
     `events` and `clock`; `agent` no longer re-exports them.
   - Tests: all tests unchanged and passing; the protocol tests show that
     the JSON is unchanged.

2. **Rename to `turn`**
   - Status: todo
   - Files: `src/agent/` → `src/turn/`, `Agent` → `Runner`, `asker.rs`,
     importers, `spec/architecture.md`, `rfcs/0036-agents.md`
   - Result: no `crate::agent` remains.
   - Tests: `cargo test`; `grep -rn 'crate::agent' src tests` is empty.

3. **Split `mod.rs`**
   - Status: todo
   - Files: `src/turn/{mod,handles,run,calls,ask,secrets,errors}.rs`
   - Result: each file has one topic; `mod.rs` is less than 400 lines.
   - Tests: `cargo test` unchanged.

4. **Split the tests**
   - Status: todo
   - Files: `src/turn/tests/`
   - Result: no test file is longer than 800 lines.
   - Tests: the same test names as before (see "Tests").

5. **Wrap up**
   - Status: todo
   - Files: `rfcs/readme.md`, `todo.md`
   - Result: the RFC is `done`.
   - Tests: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings`,
     `cargo test`, `ci/check.sh`.

Each step is one commit, made with the code and nothing else changed, so that
the moves show up as renames in `git log --follow`.

## Alternatives

- **Keep `src/agent/` and only split the files.** This is the smallest change,
  but `agent` and `agents` would then sit side by side with different
  meanings. That costs every later session that reads the code.
- **Name it `src/agent_loop/`.** It matches `spec/agent-loop.md`, but it still
  uses "agent", and the type `AgentLoop` would be confused with the agents of
  RFC 0036.
- **Put the events into `src/protocol/`.** The loop would then depend on the
  transport layer, which the layers forbid, and `codeagent run` uses events
  without a protocol.

## Open questions

- The name of the struct: `Runner`, `Conversation` or `Turns`.
- Should `Asker` move to `events` too, so that `text/asker.rs` depends only on
  `events`?
- Should this RFC come before step 3 of RFC 0036, or should 0036 build on
  `src/agent/` and leave the rename until later?
