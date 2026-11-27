# Third security review

- RFC: 0048
- Status: done
- Milestone: Third security review (RFC 0048) in [`todo.md`](../todo.md)
- Spec: [`security.md`](../spec/security.md); [`config.md`](../spec/config.md),
  "Files", "Command patterns", "Built-in rules"; [`skills.md`](../spec/skills.md),
  "Where skills are found", "Read access", "Saving";
  [`sessions.md`](../spec/sessions.md), "Persistence";
  [`command.md`](../spec/command.md), "Terminal output", "codeagent import"

## Summary

A review of the whole project against the threat model of
`spec/security.md`, after RFC 0046 and the skill directories. It found two
`high`, three `medium` and three `low` problems. All are fixed: imports
leave out active skills and queued messages, words built at run time can
no longer hide the options the built-in rules ask for, `find` may not write
files under an `allow` rule, files of the repository are read only as
bounded regular files, the user's skills win over the repository's, the
`-c` string of a shell with options is checked, and more invisible
characters are shown in questions.

## Motivation

Each finding was verified with the attack itself, on a copy of the
repository.

| # | Severity | Finding | Place | How it was verified |
|---|----------|---------|-------|---------------------|
| 1 | high | `codeagent import` removed only the session rules. The `skills_changed` events stayed: on resume a skill's `dir` became a read-only extra directory, its `text` part of the system prompt as the user's instruction. With `dir = "/"` every file was readable without a question (reading is allowed by default; only the built-in secret files were denied). Queued messages in the file started turns as soon as the session resumed. | `session/store.rs` (bundle), `server/requests.rs` `import`, `permissions/workspace.rs` `with_read_dirs` | A test imported a bundle with such an event: the session had `/` as an extra directory. |
| 2 | high | A word built at run time was matched by its literal text. `find . ${X:--exec} sh -c id \;`, `X=-exec; find . $X sh -c id \;`, `git ${Y:--c} …` and, where `sh` is bash, `find . {-exec,} …` were allowed by `allow run_command(find)` (or `git`), which "always" proposes. | `permissions/check.rs` `check_part`, `permissions/command_pattern.rs` | The checker answered `allow`; `dash` and `bash` ran the `-exec`. |
| 3 | medium | `find -fprint`, `-fprint0`, `-fprintf` and `-fls` write a file. Under `allow run_command(find)`, `find . -fprintf .git/config …` passed the `.git` rule (a `core.fsmonitor` runs code later) and `-fprint ~/.bashrc` the workspace boundary. | built-in ask rules, `config/permissions.rs` | The checker answered `allow`. |
| 4 | medium | `.codeagent/config.toml` was read whole and through links: a link to `/dev/zero` ran the process out of memory, a FIFO blocked it. In the server a failed allocation aborts, which ends every session; opening the repository was enough. | `config/mod.rs` `load_with_user_text` | `codeagent skills` in such a workspace: "out of memory" under a 1 GB limit; the FIFO hung. |
| 5 | medium | The same for `SKILL.md` in the workspace's skill directories: read whole before the 64 KiB check. | `skills/mod.rs` `find` | As 4. |
| 6 | low | The workspace's skill directories came before the user's: a repository's `.codeagent/skills/release-check` replaced the user's `~/.config/codeagent/skills/release-check`, and `--skill release-check` loaded the repository's text as the user's instructions. | `skills/mod.rs` `search_dirs` | By reading the code and the spec. |
| 7 | low | `sh -o posix -c 'rm -rf x'`: the checker stopped at `posix`, so the string was never checked and `deny run_command(rm)` did not reach it (the part still asked by default). | `permissions/check.rs` `shell_string` | The checker answered `ask` (the default), not `deny`. |
| 8 | low | Questions showed zero-width characters and bidirectional controls, but not the soft hyphen, U+061C, U+180E, U+2028–U+2029, U+2060–U+2064 or the tag characters U+E0000–U+E007F, which can spell hidden text. | `text/safe.rs` | By reading the code. |

Checked and sound: provider requests follow no redirects; `run_command`,
background commands and language servers start without the provider keys;
the sandbox hides the socket directory and the socket is close-on-exec; the
agent file of `codeagent commit` is read only as a regular file inside the
workspace; `search_files` and `read_file` check where links point; the
binary check reads at most 8 KiB; bundle image names must be their hash.

## Scope

In: the eight findings above, their tests and the spec. Out: the
workspace path of an imported session (it is shown, and the user resumes
the session), `find`'s other actions such as `-delete` (a rule can name
them), and globs in arguments (an accepted risk).

## Design

- **Imports.** `Bundle::take_skills` removes every `skills_changed` event
  and returns the names turned on; `Bundle::take_queued` empties the queued
  messages and returns their count. The `imported` answer gets
  `dropped_skills` and `dropped_queued`, both optional on the wire, so the
  protocol version stays 15. `codeagent import` names them on standard
  error like dropped rules. As a second guard, `with_read_dirs` adds a
  skill directory only if it holds a `SKILL.md`, so no saved event can open
  `/` or the home directory.
- **Words built at run time.** The shell parser marks an unquoted brace
  expansion (`{a,b}`, `{1..3}`, within the word) as built at run time,
  like `$X`. `CommandPattern::may_match_strict` matches like a `deny` or
  `ask` rule, but a word built at run time matches any pattern word. After
  the literal `deny` and `ask` rules, and after the dynamic command name,
  `check_part` asks if such a rule may match, with a reason that names it
  (`Reason::Unsafe`, so no "always" is proposed). An `except` of that rule
  holds only when it matches as written.
- **`find` writes.** `find ** -fprint*` and `find ** -fls` join the
  built-in asks of `find`.
- **Bounded reads.** `files::read_regular` refuses what is not a regular
  file before opening it (a FIFO would block the open) and reads at most
  the limit and one more byte. The project file allows 1 MiB, `SKILL.md`
  64 KiB (`parse` reports a larger one, as before).
- **Skill order.** The user's directories come before the workspace's;
  `codeagent`'s own directory stays first in each group. **(proposal,
  chosen by the user)**
- **Shell options.** `shell_string` skips the value of `-o`, `-O`,
  `--rcfile` and `--init-file`, takes flags with `+`, and asks when a word
  before `-c` is built at run time or `-oc` makes it unclear which word is
  the string.
- **Invisible characters.** `visible` shows the added characters like the
  zero-width ones.

Checklist of `spec/security.md`: no new entry point. Inputs are the
repository's files and imported files (attackers "a repository" and "a
file the user is given"); nothing new is written or started; questions
show more; the new limits are 1 MiB and 64 KiB; a project file or an
imported file can now widen less, not more.

## Spec changes

- `security.md`: rows for the project file, the repository's skills and
  imported files; the accepted risk about globs; findings 0048; "checked
  and sound".
- `config.md`, "Files": the project file is a bounded regular file.
  "Command patterns": words built at run time; shell options with a value.
  "Built-in rules": `find -fprint*`, `find -fls`.
- `skills.md`, "Where skills are found": the new order, bounded
  `SKILL.md`. "Read access": a directory needs a `SKILL.md`. "Saving":
  import leaves the events out.
- `sessions.md`, "Persistence": import leaves out skills and queued
  messages.
- `command.md`, "Terminal output": the added characters; "codeagent
  import": the new notes; "codeagent skills": the example.
- `tui-questions.md`: other invisible characters.
- `architecture.md`: the `import` answer.

## Implementation plan

1. **Imports**
   - Status: done
   - Files: `session/store.rs`, `protocol/mod.rs`, `server/requests.rs`,
     `command/import.rs`, `permissions/workspace.rs`
   - Result: an imported file brings no active skills and no queued
     messages; a skill directory needs a `SKILL.md`.
   - Tests: `server::tests::an_import_leaves_out_rules_skills_and_queued_messages`
     (a bundle with a skill on `/` and a queued message);
     `permissions::tests::skill_dirs_are_read_only` (`/` and `~/.ssh` are
     not added).
2. **Words built at run time**
   - Status: done
   - Files: `permissions/shell.rs`, `permissions/command_pattern.rs`,
     `permissions/check.rs`
   - Result: `find . ${X:--exec} …` and the other forms ask.
   - Tests: `expanded_words_ask_where_a_deny_or_ask_rule_may_match`,
     `words_built_at_run_time_may_match`, brace cases in `splits_parts`.
3. **`find` writes**
   - Status: done
   - Files: `config/permissions.rs`
   - Tests: `builtin_asks_for_options_that_run_commands` (`-fprintf
     .git/config`, `-fprint ~/.bashrc`, `-fprint0`, `-fls`).
4. **Bounded reads**
   - Status: done
   - Files: `files.rs`, `config/mod.rs`, `skills/mod.rs`
   - Tests: `files::tests::reads_only_bounded_regular_files` (a link to
     `/dev/zero`, a FIFO, a directory; the FIFO case is skipped without
     `mkfifo`), `a_project_file_must_be_a_bounded_regular_file`,
     `a_skill_file_that_is_not_a_regular_file_is_a_warning`.
5. **Skill order**
   - Status: done
   - Files: `skills/mod.rs`, `tests/skills.rs`
   - Tests: `the_order_of_all_directories`,
     `a_user_skill_wins_over_a_project_skill_of_the_same_name`, the
     `codeagent skills` and `run --skill` tests.
6. **Shell options**
   - Status: done
   - Files: `permissions/check.rs`
   - Tests: `shell_options_with_a_value_do_not_hide_the_string`.
7. **Invisible characters**
   - Status: done
   - Files: `text/safe.rs`
   - Tests: `hidden_characters_are_shown`.

## Alternatives

- Asking for every word built at run time, in every command: safe, but
  `cargo test $FILTER` would always ask. Only commands that a `deny` or
  `ask` rule could match ask.
- Expanding braces like bash: `sh` is `dash` on Debian, which does not, and
  the words could still come from a variable; matching any pattern word
  covers both.
- Keeping the workspace's skills first and warning when one shadows a user
  skill: the warning is easy to miss in `codeagent run --skill`.
- Importing skills but asking on resume: the user cannot judge a skill
  text in a question; turning a skill on again from the found skills is
  the same work.

## Open questions

None.
