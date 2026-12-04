# Configuration

All providers and models `codeagent` can use are defined in the configuration.
`codeagent` has no built-in list of providers or models: a model that is not in
the configuration cannot be chosen, neither in the TUI nor on the command
line.

Statements marked **(assumption)** need a decision from the user.

## Files

| File                          | Scope   | May define |
|-------------------------------|---------|------------|
| `~/.config/codeagent/config.toml`  | User    | Everything: providers, models, defaults, `[limits]`, `[history]`, `[session]`, `[secrets]`, `[permissions]`, `[commit]`, `[tui]`, `[themes]`, `[lsp]`, `[skills]`, `[run_command]`, `[sandbox]`, `[tools]`. |
| `<workspace>/.codeagent/config.toml` | Project | Defaults and limits only: `default_model`, `[limits]` (only lower, see [Limits](#limits)), `[permissions]` (restricted, see [Permissions](#permissions)), `[commit]`, `[lsp]` (restricted, see [LSP](#lsp)), `[secrets]` (only `patterns` and `values_env`, see [Secrets](#secrets)), `[tui]` (only `git = false`). Not providers, models, `[history]`, `[session]`, the rest of `[tui]`, `[themes]`, `[skills]`, `[run_command]`, `[sandbox]` or `[tools]`. |

`$XDG_CONFIG_HOME` replaces `~/.config` when it is set.

`codeagent` was called `clai` before 0.5.0. On start, it moves
`~/.config/clai` to `~/.config/codeagent` and `~/.local/state/clai` to
`~/.local/state/codeagent` (with `$XDG_CONFIG_HOME` and `$XDG_STATE_HOME`
when set), once: only when the old one is a directory and the new one does
not exist. It says so on standard error: `codeagent: moved ~/.config/clai
to ~/.config/codeagent`. The state stays while a server of `clai` still
answers on its socket, with a warning that names `clai server stop`; the
next start after that moves it. Project files
in `.clai/` are not moved; they belong to the repository.

Providers and models are only allowed in the user file. A project file comes
with a repository the user may not trust; if it could define a provider, it
could send the user's API key or code to any address. A project file that
contains `[providers]` is rejected with an error naming the file.

TUI settings and themes are personal, so they are only allowed in the user
file too; a project file with `[tui]` or `[themes]` is rejected the same way.
So is a project file with `[skills]`: a path in it would let a repository
put files from anywhere on the machine into the prompt and make them
readable for the model (see [Skills](#skills)). So is a project file with
`[agents]`: a repository may bring agent files, but it cannot choose which
one runs (see [Agents](#agents)). `[history]` changes what
the model sees of its own work, so it is the user's too, and so is
`[session]`, which decides where the model may write without asking.
`[run_command]` and `[sandbox]` decide what commands get and may do, so a
repository may not set them either (RFC 0035).

Precedence, later wins: user file, project file, environment variables,
command-line options.

`--config FILE` replaces the user file. If `FILE` does not exist, that is a
load error (exit `2`), not the "no user config file" message.

The project file is `.codeagent/config.toml` in the workspace directory itself;
parent directories are not searched. It is read only if it is a regular
file (a link to one counts) of at most 1 MiB; a link to `/dev/zero`, a FIFO
or a larger file is a load error that names the file, `cannot read: not a
regular file` or `cannot read: larger than 1024 KiB`, so that a repository
cannot make `codeagent` block or run out of memory (RFC 0048).

### Environment variables

| Variable | Overrides | Meaning |
|----------|-----------|---------|
| `CODEAGENT_MODEL` | `default_model` | Model for new sessions, as a model reference. **(assumption)** |
| `CODEAGENT_THEME` | `tui.theme` | Theme for this run. |
| `NO_COLOR` | — | Any value turns all colours off. |
| `CODEAGENT_LOG` | — | Log level, see [Logging](#logging). |
| `XDG_CONFIG_HOME`, `HOME` | — | Where the user file is. A relative `XDG_CONFIG_HOME` is ignored. |
| `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` | — | Where the log and saved sessions are, and the server's socket. A relative value is ignored. |

`codeagent` reads its environment once, when it starts (RFC 0026), and every
part of it works with that copy; `src/startup.rs` is the only code that
reads the process, and `ci/check.sh` keeps it so. An empty value counts as
not set. An invalid value is a load error that
names the variable, e.g. `CODEAGENT_MODEL: unknown model `gpt``.

Format: TOML. Unknown keys are an error, not ignored, so typos are found.
**(assumption)**

## Permissions

Permissions decide, for every tool call of the model, whether it runs
without asking (`allow`), needs the user's answer (`ask`), or is refused
(`deny`). A refused call is reported to the model as denied; it never runs.
What each tool checks (which path, which parts of a command) is described in
[`tools.md`](tools.md), "Permissions".

```toml
[permissions]
# Action for each tool when no rule matches.
read_file      = "allow"
list_files     = "allow"
search_files   = "allow"
edit_file      = "ask"
write_file     = "ask"
move_file      = "ask"
delete_file    = "ask"
fetch_url      = "ask"
run_command    = "ask"
lsp            = "allow"

# Directories outside the workspace the file tools may use. Absolute, or
# starting with ~/. Default: none.
extra_dirs = [
  "~/ws/shared-lib",                              # read and write
  { path = "~/ws/docs", access = "read" },        # read only
]

# Rules, grouped by action. Key: a tool or a group; value: its patterns.
[permissions.allow]
run_command = [
  "ls", "cat", "head", "wc", "grep", "rg",
  "cargo build", "cargo test", "cargo clippy", "cargo fmt",
  "git status", "git diff", "git log", "git show",
]
edit = ["src/**", "tests/**"]

[permissions.ask]
run_command = ["git push", "git commit", "cargo publish"]
edit        = ["Cargo.toml", ".github/**"]

[permissions.deny]
run_command = [
  "rm", "sudo", "curl ** | sh",
  "git push --force", "git push -f", "git reset --hard", "git clean",
]
edit = [".git/**"]
read = [".env*", "secrets/**", "~/.ssh/**"]

# Detailed rules: exceptions and a message for the model.
[[permissions.rules]]
action  = "deny"
tools   = ["read"]
paths   = [".env*"]
except  = [".env.example"]
message = "Secrets are not shown to the model. Ask the user for the value you need."

[[permissions.rules]]
action   = "allow"
tools    = ["run_command"]
commands = ["cargo"]
except   = ["cargo publish", "cargo install", "cargo login"]
```

With these settings `ls -la src` and `cargo test parse --release` run
without asking, `git push origin main` asks, and `rm -rf target`,
`git push --force` and `sudo make install` are denied. A command that no
rule names, e.g. `make`, asks (the `run_command` default).

### Tool defaults

The values above are the defaults: reading is allowed, changing files and
running commands asks. A tool key may be `allow`, `ask` or `deny`. A tool not
named in `[permissions]` keeps its default. Unknown tool names are a load
error. The tools themselves are described in [`tools.md`](tools.md).

`ask_user` (questions from the model, see [`tools-model.md`](tools-model.md),
"ask_user") is `allow` or `deny`, default `allow`; `ask` is a load error,
and rules cannot name it. `deny` leaves the tool out of every request. A
project file may set it to `deny`, not to `allow`. Like the other keys, a
change applies to sessions started after it.

`todo` (the model's task list, see [`tools-model.md`](tools-model.md), "todo") is the
same kind of key: `allow` or `deny`, default `allow`, `ask` a load error,
no rules, and a project file may only set `deny`.

`generate_image` (images from the image model, see
[`tools-images.md`](tools-images.md)) is a tool key like the others, default
`ask`, because each image costs money; rules name it by its paths. It is in
no group.

### Tool groups

A rule may name a group instead of a tool; it then applies to every tool of
the group. Groups are only allowed in rules, not as tool keys.

| Group | Tools |
|-------|-------|
| `read` | `read_file`, `list_files`, `search_files`, `lsp` |
| `edit` | `edit_file`, `write_file`, `move_file`, `delete_file` |
| `web` | `fetch_url` |

`generate_image` is in no group: `edit` rules do not allow it
(RFC 0047).

So `read = ["secrets/**"]` in `[permissions.deny]` keeps files below
`secrets/` out of reading, listing, searching and language server questions
alike.

### Rules

Rules are written in one of two forms:

- **By action:** the tables `[permissions.allow]`, `[permissions.ask]` and
  `[permissions.deny]`. Each key is a tool or a group, each value a list of
  patterns. `"**"` as a path pattern, or `"*"` as a command pattern,
  matches every call of the tool.
- **Detailed:** a `[[permissions.rules]]` table, for exceptions and
  messages:

  | Key | Required | Meaning |
  |-----|----------|---------|
  | `action` | yes | `allow`, `ask` or `deny`. |
  | `tools` | yes | Tool names and groups, at least one. Only file tools, only `run_command`, or only `fetch_url`. |
  | `paths` | no | Path patterns, for file tools. Omitted: every path. |
  | `commands` | no | Command patterns, for `run_command`. Omitted: every command. |
  | `hosts` | no | Host patterns, for `fetch_url`. Omitted: every host. |
  | `except` | no | Patterns of the same kind; when one of them matches, the rule does not apply. |
  | `message` | no | For `deny`: sent to the model with the denial. For `ask`: shown in the question and sent to the model if the user denies. Not allowed for `allow`. |

A rule matches a call when its tool is one of its tools, one of its patterns
matches (or it has none), and none of `except` matches. Each pattern in the
action tables is a rule of its own: `run_command = ["rm", "sudo"]` in
`[permissions.deny]` is the same as two detailed rules with
`action = "deny"`, `tools = ["run_command"]` and `commands = ["rm"]` or
`["sudo"]`.

Rules are shown, in questions, denials, `/permissions` and logs, in the
notation `ACTION TOOL(PATTERN)`, e.g. `deny run_command(rm)` or
`ask edit(Cargo.toml)`.

#### Path patterns

For `read_file`, `list_files`, `search_files`, `edit_file`, `write_file`,
`move_file`, `delete_file`.
Patterns match the resolved path (see [`tools.md`](tools.md), "Paths").

| Pattern | Matches |
|---------|---------|
| Without `/`, e.g. `.env*`, `*.pem` | The file or directory name, in any directory (like `.gitignore`). |
| With `/`, e.g. `src/**`, `docs/*.md`, `./Cargo.toml` | The path relative to the workspace; a leading `./` is dropped, so `./Cargo.toml` is only the file in the workspace itself. Never matches a path outside it. |
| Starting with `/` or `~/`, e.g. `~/.ssh/**` | The absolute path; this is how paths in `extra_dirs` are matched. `~` is expanded in patterns. |

Glob syntax: `*` any characters within one path segment, `**` any number of
segments, `?` one character, `[abc]` one of the characters, `{a,b}`
alternatives. `DIR/**` also matches `DIR` itself, and `./**` the whole
workspace. A pattern that matches a directory also matches everything in
it, so `secrets` or `docs/private` cover the files below them. Matching is
case-sensitive. A trailing `/` is not allowed. **(assumption)**

A path in an extra directory is matched by name patterns against its path
below that directory, and by absolute patterns; relative patterns never
match it.

#### Host patterns

For `fetch_url` (RFC 0046). A pattern is a host, without scheme, path or
port: `docs.rs`, `127.0.0.1`, `[::1]`. `*.github.com` matches the
subdomains of `github.com` (`raw.github.com`, `a.b.github.com`), not
`github.com` itself; `*.` is the only wildcard, and only at the start of a
name. Matching ignores case and a trailing `.`; an international name
matches in its ASCII form (`bücher.example` and `xn--bcher-kva.example`
are the same). The port of a URL does not count.

A rule whose pattern is exactly the host, without `*.`, also lets
`fetch_url` reach that host on a local or private address; see
[`tools-web.md`](tools-web.md), "fetch_url". A rule naming a host the
model may reach without asking also lets the model send that host
anything in the URL: allow hosts you trust.

#### Command patterns

For `run_command`. A command line is first split into its parts (see
[Commands with several parts](#commands-with-several-parts)); each part is
matched on its own, word by word. **(assumption)**

- The part is split into words like the shell does: quotes and backslashes
  are removed, so `git commit -m "fix parse"` has the words `git`, `commit`,
  `-m`, `fix parse`. The pattern is split the same way.
- A pattern matches when its words match the **first** words of the part.
  Further words are allowed: `git push` matches `git push`,
  `git push origin main` and `git push --force`; `rm` matches every `rm`
  command. It does not match `git status` or `rmdir`.
- Each pattern word is a glob over one word: `*` any characters, `?` one
  character, `[abc]`, `{a,b}`. So `ls*` matches `ls`, `lsof` and `lsblk`;
  `cargo {build,check}` matches both subcommands; `*` alone matches every
  command.
- The word `**` matches any number of words, also none, so a pattern can
  name words further on: `git ** --force` matches `git push origin --force`;
  `find ** -delete` catches that use of `find`. Options that run another
  command (`find ** -exec`, `git ** -c`, …) are built-in `ask` rules (see
  [Built-in rules](#built-in-rules)).
- For `deny` and `ask` rules, the first word also matches by its file name:
  `rm` denies `/bin/rm` and `./rm`. `allow` rules match the command as
  written, so `ls` does not allow a script `./ls` in the repository. A
  pattern whose first word contains `/` matches only that path.
- Variable assignments before a command (`RUST_LOG=debug cargo test`) are
  words too. They are skipped for `deny` and `ask` rules, so `rm` still
  denies `FOO=1 rm -rf x`; an `allow` rule matches only if it names them
  (`RUST_LOG=* cargo test`).
- Wrappers that run another command — `sudo`, `doas`, `env`, `command`,
  `builtin`, `exec`, `nice`, `nohup`, `time`, `timeout`, `xargs`, `watch`,
  `setsid`, `stdbuf`, `ionice` — are looked through for `deny` and `ask`
  rules: every word after the wrapper is tried as the start of the wrapped
  command, so `sudo -u root rm -rf /`, `timeout 10 rm x` and `xargs rm` are
  denied by `rm`, whatever options the wrapper has. An `allow` rule must
  match the part as written, so `ls` does not allow `sudo ls`.
- `sh -c`, `bash -c`, `zsh -c`, `dash -c` and `ksh -c` (also with joined
  flags such as `-ec`, flags with `+` such as `+x`, and options with a
  value before `-c`: `-o posix`, `-O extglob`, `--rcfile FILE`,
  `--init-file FILE`) with a literal string: the string is split and
  checked like a command line of its own, and the shell part itself only
  against `deny` and `ask` rules. With anything else (a variable, a
  substitution, `-oc` where it is unclear which word is the string) the
  part asks.
- A command name that is only known when the command runs (`$CMD x`,
  `` `which ls` ``) asks, unless a `deny` or `ask` rule matches the part.
- A word that is only known when the command runs — a variable
  (`$X`, `${X:--exec}`), a substitution (`$(printf -- -exec)`) or a brace
  expansion (`{-exec,}`, `{1..3}`; bash does it, `dash` does not) — may
  stand for any word of a `deny` or `ask` pattern. If such a rule could
  match that way, the part asks, offers no "always", and the reason says
  `the command cannot be checked: a word is only known when it runs and
  may match rule ask run_command(find ** -exec, …) (built-in)` (RFC 0048).
  So `allow run_command(find)` does not allow `find . ${X:--exec} sh -c id
  \;`. An `except` holds only for what it names as written: `cargo test
  $FILTER` is the exception `cargo test`, `cargo $X` is not.
- Order matters only among words, not among rules: a more specific `allow`
  never beats a broader `deny` or `ask`. To allow `cargo` except
  `cargo publish`, deny or ask for `cargo publish`, or use `except`.

| Pattern | Matches | Does not match |
|---------|---------|----------------|
| `ls` | `ls`, `ls -la src` | `lsof`, `sudo ls` (for `allow`) |
| `ls*` | `ls`, `lsof -i`, `lsblk` | `cat ls` |
| `rm` | `rm x`, `rm -rf /`; for `deny` and `ask` also `/bin/rm x`, `sudo rm x`, `FOO=1 rm x` | `rmdir x` |
| `git push` | `git push`, `git push -f origin` | `git pull`, `git status` |
| `git ** --force` | `git push --force`, `git push origin main --force` | `git push -f` |
| `cargo {build,test}` | `cargo build --release`, `cargo test parse` | `cargo run` |
| `*` | every command | — |

#### Commands with several parts

Commands that contain several commands (`;`, `&&`, `||`, `|`, `&`, newline,
`$( )`, backticks, subshells in `( )`) are split into their parts, also
inside the substitutions. Every part is checked on its own, and the call gets
the strictest result of its parts: one denied part denies the whole call, one
part that asks makes it ask. So `cargo test && rm -rf /` is not allowed by
`cargo test`, and is denied by `rm`.

A pattern with `|`, like `curl ** | sh`, is the exception: it is matched
against a pipeline as a whole, and only `deny` and `ask` rules may use it.
Its pieces must match consecutive commands of one pipeline, in order, each
like a `deny` rule does (file name, wrappers): `curl ** | sh` matches
`cat x | curl -d @- y | sudo sh`. The result applies to the first command
of the pipeline. **(assumption)**

Shell keywords at the start of a part are skipped, so the commands inside
`if`, `while` and `{ }` are checked: `if test -f x; then rm x; fi` has the
parts `test -f x` and `rm x`. **(assumption)**

Redirections are taken off the part before matching. Redirection to a file
(`> out.txt`, `>> log`, `2> err`, `&> all`) is checked as a `write_file`
call on that path, with the same boundary and rules; `~/` is expanded as the
shell does. `/dev/null`, `/dev/stdout`, `/dev/stderr`, `/dev/stdin`,
`/dev/tty` and redirections between file descriptors (`2>&1`) are always
allowed. Redirection from a file (`< in.txt`) is checked as a `read_file`
call. A redirection whose file is only known when the command runs
(`> $OUT`) asks.

If a command cannot be split safely, it asks, and the question says why; a
`deny` rule that matches the start of the text still denies. Not split
safely are: here documents, `for`, `case`, `select`, `function`, `coproc`,
`eval`, `trap`, function definitions, and unbalanced quotes, parentheses or
backticks. **(assumption)**

### Checking order

For a call:

1. Paths outside the workspace and `extra_dirs` are denied, whatever the
   rules say. Paths are resolved first (`..`, symbolic links), so a rule
   cannot be passed by spelling the path differently. `edit_file`,
   `write_file`, `move_file`, `delete_file` and redirections into an
   `extra_dirs` entry with
   `access = "read"` are denied the same way.
2. If any `deny` rule matches: deny.
3. If any `ask` rule matches: ask.
4. If any `allow` rule matches, including rules the user added in the session
   (see below): allow.
5. Otherwise the tool's default action.

The built-in rules (see below) are checked with the others, in step 2.
So are the rules of the session's agent ([`agents.md`](agents.md),
"Permissions"), with the source `agent NAME` and its file and line: an
agent's `allow` never overrides a `deny` or `ask` of a file, and an agent's
`deny` and `ask` win over every `allow`. Agent files in the workspace
follow the rule of project files below: only stricter.

Rules from the action tables and detailed rules, and the rules of the user
and the project file, are all checked together; their order in the files does not matter. To make an
exception to a `deny` or `ask` rule, use `except`: an `allow` rule never
overrides them.

The rule that decided is kept with the decision, with its source (file and
line, "session" or "built-in"). The permission prompt shows why it asks, e.g.
`asks: rule ask edit(Cargo.toml) (config.toml:31)` or `asks: default for
edit_file`; a denial tells the model which rule denied (see
[`tools.md`](tools.md), "Denied and cancelled calls"). `/permissions` lists
all rules with their source, the built-in rules too.

A `run_command` part that would be allowed (by a rule or by the default)
asks instead if one of its plain arguments names a file inside the
workspace or `extra_dirs` that a `deny` rule keeps from reading, e.g.
`cat .env`. A plain argument is a word after the command name that does not
start with `-` and is not built at run time. It asks rather than denies,
because a word is not always a path (`grep .env README.md` searches for
the text). The prompt says `asks: .env is denied for reading by rule deny
read(.env*) (config.toml:12)` and offers no "always": no rule can make the
call allowed. Globs (`cat .e*`), directories (`grep -r KEY .`) and options
(`--file=.env`) are not caught; limiting what commands read needs a
sandbox (open question 5 in [`readme.md`](readme.md)).

### Built-in rules

`codeagent` ships `deny` rules for secret files and for `.git`, and `ask`
rules for command options that run another command (RFC 0010, RFC 0035).

Three `deny` rules for the `read` group are for files whose content is
almost always a secret:

| Rule | Patterns | Except |
|------|----------|--------|
| environment files | `.env`, `.env.*` | `.env.example`, `.env.sample`, `.env.template`, `.env.dist` |
| key files | `*.pem`, `*.key`, `*.p12`, `*.pfx`, `id_rsa`, `id_ecdsa`, `id_ed25519` | |
| credential files | `.netrc`, `.pgpass` | |

The patterns have no `/`, so they match the name in any directory of the
workspace and of `extra_dirs`. Files outside them are denied anyway.

They are `deny` rules like any other: an `allow` rule, a session rule or
`--yes` cannot pass them, and listing and searching leave the files out.
Their source is shown as `built-in`, and the model gets this message with
the denial:

```
this file usually holds secrets and is not shown to the model. Ask the
user for the value you need; the user can add the path to
permissions.builtin_except.
```

The user file can make exceptions with `builtin_except`, a list of path
patterns added to the `except` of every built-in rule:

```toml
[permissions]
builtin_except = ["deploy/certs/*.pem", ".env.test"]
```

It lifts only the built-in rules: a `deny` rule of the user or project
file on the same path still denies.

A `deny` rule for the `edit` group and `generate_image` (RFC 0047)
protects git's own files (RFC 0035):

| Rule | Patterns |
|------|----------|
| git directory | `.git`, `.git/**`, `**/.git/**` |

Hooks in `.git/hooks` and settings like `core.fsmonitor` or
`core.hooksPath` in `.git/config` make `git` run commands later, outside
any permission check. So `edit_file`, `write_file`, `move_file`,
`delete_file`, `generate_image` and redirections
(`echo x > .git/config`) may not write there, whatever `allow` rule
matches; `.git` alone also covers the `.git` file of a submodule or
worktree, which names the git directory. Reading stays allowed, and `git`
commands change `.git` as they mean to, behind their own rules. The model
gets: `files in .git change how git runs; use git commands instead, or ask
the user.` `builtin_except` lifts it for a path, e.g.
`".git/info/exclude"`.

`ask` rules for `run_command` cover options whose purpose is to run another
command, so that `allow run_command(find)` (which "always" proposes for
`find . -name x`) does not allow `find . -exec sh -c '…' ;`, and the
options of `find` that write a file the rules do not see (`find . -fprintf
.git/config …` would get past the `.git` rule and the workspace boundary;
RFC 0048):

| Command | Patterns |
|---------|----------|
| `find` | `find ** -exec`, `find ** -execdir`, `find ** -ok`, `find ** -okdir`, `find ** -fprint*`, `find ** -fls` |
| `git` | `git ** -c`, `git ** --config-env*`, `git config`, `git ** --upload-pack*`, `git ** --receive-pack*`, `git rebase ** --exec*`, `git rebase ** -x` |
| `rg` | `rg ** --pre*` |
| `tar` | `tar ** --to-command*`, `tar ** --use-compress-program*`, `tar ** -I`, `tar ** --checkpoint-action*` |
| `rsync` | `rsync ** -e`, `rsync ** --rsh*` |
| `ssh` | `ssh ** -o`, `ssh ** -F` |

They are matched like any `ask` rule (wrappers looked through, the command
by its file name), so an `allow` rule cannot pass them and the question
offers no "always"; `--yes` answers them, as any `ask`. The reason reads
`rule ask run_command(find ** -exec, …) (built-in)`. `builtin_except` lifts
one of them when it names the pattern as written: `builtin_except = ["git
config"]`. Joined short options (`tar -xIzstd`) are not caught; commands
that run code by their nature (`make`, interpreters, `awk`, `sed` with
`e`) are not either. The sandbox is the answer to both (see
[Sandbox](#sandbox)).

Secrets in files that are not denied, such as a key in `config.toml`, are
hidden from the model by [`[secrets]`](#secrets) instead.

One built-in `allow` rule comes with the session's scratch directory
(RFC 0029; see `spec/sessions.md`, "Scratch directory"): the `read` and
`edit` groups on `<scratch dir>/**`, shown as `built-in`. It is checked
with the other rules, so the deny rules above, and a `deny` or `ask` rule
of the user that names the path, still win. Without a scratch directory
there is no such rule.

### Extra directories

Each entry of `extra_dirs` is a path or a table:

| Key | Required | Meaning |
|-----|----------|---------|
| `path` | yes | Directory, absolute or starting with `~/`. Resolved like tool paths when the configuration is loaded. |
| `access` | no | `write` (default): all file tools, with the same rules as the workspace. `read`: only `read_file`, `list_files`, `search_files`. **(assumption)** |

A plain string is the same as `{ path = "...", access = "write" }`. A
directory that does not exist is skipped with a warning in the log, so one
configuration can be used on several machines. **(assumption)**

The session's scratch directory is added by `codeagent` as one more
directory with `write` access, also before it exists. It is not listed
among "Other directories" in the prompt, which has a line of its own for
it.

`run_command` always starts in the workspace; `extra_dirs` and `access` do
not limit what a command may touch once it runs, only its redirections.
Limiting commands needs a sandbox (open question 5 in
[`readme.md`](readme.md)).

### Session rules

Pressing `a` ("always") in a TUI permission prompt adds an allow rule to the
session. The prompt proposes the narrowest rule, e.g. `run_command(cargo test
parse)` or `edit_file(src/parse.rs)`, and the user may widen it before
confirming, e.g. to `run_command(cargo test)` or `edit_file(src/**)`. What
each tool proposes is described in [`tools.md`](tools.md), "Permissions".

Session rules are shown with `/permissions` and end with the session; they
are not written to a file. **(assumption)** `deny` and `ask` rules from the
configuration still win over session rules.

### Project files

A project file may only make permissions stricter, because it comes with the
repository:

- It may set tool keys to `ask` or `deny`, and add rules in
  `[permissions.ask]` and `[permissions.deny]` or detailed `ask` and `deny`
  rules, with `except` and `message`.
- It may not set a tool key to `allow`, have a `[permissions.allow]` table,
  add detailed `allow` rules, set `ask_user` or `todo` to `allow`, or set
  `extra_dirs` or `builtin_except`. Such a file is rejected with an error
  naming the file and key.
- Its rules are added to the user file's rules; for a tool key, the stricter
  value wins (`deny` over `ask` over `allow`).
- Its `[lsp]` may only have `enabled = false` and `start = "deny"`; any other
  key or value is an error naming it (see [LSP](#lsp)).
- Its `[tui]` may only have `git = false`, which keeps the server from
  running `git` for sessions there (RFC 0050); any other key or value is an
  error naming it.

An `except` in a project file only narrows that file's own rule; it cannot
lift a rule of the user file.

Agent files in the workspace follow the same rule: their `allow` rules and
`allow` tool defaults are left out with a warning (see
[`agents.md`](agents.md), "Permissions").

### Who answers

A call that asks opens a question in the session, with everything needed to
decide; any attached client that can answer may answer it: the TUI,
`codeagent chat` in a terminal, or later a web UI (see
[`sessions.md`](sessions.md), "Questions"). A session without such a client
waits.

In `codeagent run` (one-shot) the question is asked on the terminal when standard
input is one. Without a terminal, or with `--no-ask`, `ask` is treated as
`deny`. `--yes` turns `ask` into `allow` for that run; `deny` rules and the
workspace boundary still apply. See [`command.md`](command.md).

## Limits

```toml
[limits]
max_requests   = 50     # model requests per turn before the limit question
max_tool_calls = 120    # tool calls per turn before the limit question
```

Both keys are 1–10000. A project file may set them too; for each key the
lower of the user and the project value is used. What they count and what
happens at the limit: [`agent-loop.md`](agent-loop.md), "Limits".
**(assumption)**

## History

```toml
[history]
trim_results = true    # replace old tool results with placeholders
keep_results = 2       # results of the newest 2 answers stay whole
min_chars    = 500     # results this size or smaller are never trimmed
trim_after   = 60000   # trim once untrimmed results have more characters
```

What the keys do: [`agent-loop.md`](agent-loop.md), "Trimmed results".
`keep_results` is 1–100, `min_chars` 0–30 000, `trim_after`
1 000–10 000 000. User file only; like `[limits]`, a change applies to
sessions started after it.

## Session

```toml
[session]
scratch = true   # a scratch directory per session; false: none
```

The scratch directory: `spec/sessions.md`, "Scratch directory". With
`false` there is no directory, no `TMPDIR` or `CODEAGENT_TMP`, no prompt
line and no built-in `allow` rule. User file only; a change applies to
sessions started or resumed after it.

## run_command

```toml
[run_command]
keep_env = ["OPENAI_API_KEY"]   # provider keys commands may keep
```

Commands of `run_command` and language servers run the repository's code
(build scripts, tests, macros), so their environment has no provider keys
(RFC 0035): the `api_key_env` variable of every configured provider, and
`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `AZURE_OPENAI_API_KEY`,
`GEMINI_API_KEY`, `GOOGLE_API_KEY`, `OPENROUTER_API_KEY`,
`MISTRAL_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `XAI_API_KEY`,
`TOGETHER_API_KEY`, `FIREWORKS_API_KEY`, `COHERE_API_KEY` and
`CO_API_KEY`. Other secret variables (`GITHUB_TOKEN`, `AWS_*`) stay: tasks
need them, and RFC 0030 hides their values in the output.

`keep_env` names variables of that list that commands keep, for a project
whose own tests call a provider's API. A name that is not a variable name
is a load error. User file only.

## Sandbox

```toml
[sandbox]
enabled = false                 # true: run_command runs inside bwrap
network = true                  # false: no network inside
hide = ["~/.kube", "~/.config/gh"]   # more places that are empty inside
```

With `enabled = true` (Linux only; on other systems it is a load error),
`run_command` runs its command with `bwrap` (bubblewrap) (RFC 0035):

- The whole file system is there, read-only; `/tmp` is a private, empty
  directory.
- The workspace, the scratch directory and the `extra_dirs` with `write`
  access can be written. So the write boundary of the file tools holds for
  commands too. Caches outside them (`~/.cargo/registry`, `~/.npm`) are
  read-only; add them to `extra_dirs` if commands must write there.
- These are empty inside: `~/.config/codeagent`, `~/.ssh`, `~/.gnupg`,
  `~/.aws`, `~/.netrc`, the state directory (saved sessions, the log), the
  runtime directory (the server's socket; the scratch directory in it
  stays), and each entry of `hide` (absolute or `~/…`). A directory
  becomes an empty one, a file an empty file; one that does not exist is
  passed over.
- `network = false` gives the command no network but loopback, and
  leaves `fetch_url` out of requests (see [`tools-web.md`](tools-web.md)).
- The command gets its own PID namespace and session (`--unshare-pid`,
  `--new-session`, so it cannot type into the terminal), and ends with
  `codeagent`'s process.

If `bwrap` is not on `PATH`, the call is an error: `sandbox: bwrap not
found; install bubblewrap or set sandbox.enabled = false`; the command
never runs without the sandbox. If `bwrap` cannot make namespaces (user
namespaces turned off), its own error is the command's output, with a
non-zero exit. The permission question and the tool's details say
`in sandbox` or `in sandbox, no network` after the working directory.

The sandbox limits what an allowed command can do; it replaces no
question. Language servers, `api_key_cmd`, the clipboard programs and the
`git` of `codeagent commit` do not run in it: the user configured them,
the model did not ask for them. User file only.

## Secrets

```toml
[secrets]
redact = true          # hide secrets from the model; false: send text as it is
assignments = true     # also `password = "…"` and the like with random values
values_env = ["MY_SERVICE_TOKEN"]            # more variables whose values are secret
patterns = ["acme_[a-z0-9]{32}"]             # more key formats (regular expressions)
allow = ["sk-test-not-a-real-key-000000000"] # values that are never hidden
```

What is hidden and where: [`agent-loop.md`](agent-loop.md), "Secrets"
(RFC 0030). `redact`, `assignments` and `allow` are user file only. A
project file may add `patterns` and `values_env`, which only hide more;
the other keys there are an error. A pattern that is not a regular
expression is an error. A change applies to sessions started or resumed
after it, and to `codeagent commit`.

## LSP

Language servers for the `lsp` tool (see [`tools-lsp.md`](tools-lsp.md), "lsp").
In the user file; a project file may only turn them off (see below).

```toml
[lsp]
enabled = true                # false: no lsp tool, no servers
builtin = true                # the built-in servers below, if on PATH
start = "ask"                 # starting a server: ask, allow or deny
diagnostics_after_edit = true # errors of a running server after edits
start_timeout_s = 60          # waiting for initialize, 1–3600
request_timeout_s = 20        # waiting for each answer, 1–600

[lsp.servers.rust-analyzer]
# Sent as initializationOptions, and in answer to workspace/configuration.
settings = { checkOnSave = false }

[lsp.servers.ruff]
command    = ["ruff", "server"]
extensions = ["py", "pyi"]
roots      = ["pyproject.toml", "ruff.toml"]
env        = { RUFF_CACHE_DIR = "/tmp/ruff" }
```

| Key | Meaning |
|-----|---------|
| `command` | Program and arguments; the program is looked for on `PATH` or absolute. Talks over standard input and output. |
| `extensions` | File extensions it serves, without the dot. |
| `roots` | Names of files or directories that mark a project root, looked for upwards from the file, stopping at the workspace (or the extra directory the file is in). Relative, no `..`, not starting with `/` or `~`. None, or none found: the workspace is the root. |
| `settings` | A table, sent as `initializationOptions`. For `workspace/configuration`, a section named in it gets that part, any other section the whole table. |
| `env` | Extra environment variables. |

Server names have letters, digits, `.`, `_` and `-`.

**Built-in servers.** With `builtin = true`, these are used when their
program is an executable file in an absolute `PATH` entry:

| Server | Command | Extensions | Roots |
|--------|---------|------------|-------|
| rust-analyzer | `rust-analyzer` | `rs` | `Cargo.toml` |
| gopls | `gopls` | `go` | `go.mod` |
| clangd | `clangd` | `c`, `h`, `cc`, `cpp`, `hpp` | `compile_commands.json`, `.clangd` |
| pyright | `pyright-langserver --stdio` | `py`, `pyi` | `pyproject.toml`, `setup.py` |
| typescript-language-server | `typescript-language-server --stdio` | `ts`, `tsx`, `js`, `jsx` | `package.json`, `tsconfig.json` |

- A table named like a built-in server changes it: the keys it leaves out
  come from the built-in one, so `[lsp.servers.rust-analyzer]` with only
  `settings` is enough. `command = []` turns a built-in server off, and is
  allowed only for built-in names.
- Any other server needs `command` and `extensions`. Its program is not
  looked for on `PATH` when loading; a missing program is a start error.
- One extension has one server: two user servers for one extension are a
  load error. A built-in server gives up only the extensions a user server
  takes, so with `ruff` on `py`, `pyright` still serves `pyi`.

**Permissions.** `lsp` is a tool key, default `allow`, and in the `read`
group; its rules match the file asked about. Starting a server is a
question of its own, because a language server runs code of the project
(build scripts, macros, plugins), as `cargo build` does:

- `start = "ask"` (the default) asks once per server and session (see
  [`tools-lsp.md`](tools-lsp.md), "lsp"). Where no one can answer (`codeagent run`
  without a terminal, `--no-ask`), the tool is not offered.
- `"allow"` starts servers without asking; `--yes` in `codeagent run` does too.
- `"deny"` never starts servers; the tool is not offered.

**Project files.** A server is a command that runs, so a project file may
set only `enabled = false` and `start = "deny"` in `[lsp]`, and nothing
else; any other key or value is a load error naming it.

**Processes.** The codeagent server (or the `codeagent run` process) owns one process
per server and project root, shared by its sessions:

- It starts on the first call that needs it, after the start question,
  in the root, in a process group of its own, with the environment of the
  codeagent server plus `env`; `initialize` gets the root, the client
  capabilities `codeagent` handles and `settings`.
- A request waits for the `initialize` answer, up to `start_timeout_s`.
  While the server reports work in progress (indexing), a request without
  an answer within `request_timeout_s` gives the "still indexing" error.
- A server without requests for 10 minutes is stopped (`shutdown`, `exit`,
  then its process group is killed after 2 s). All stop when the codeagent
  server stops, after a `codeagent run` turn, and when `[lsp]` changes on
  reload.
- A crashed or failed server starts again on the next call; after the
  second crash in 5 minutes it stays failed until `/lsp restart` or a
  reload that changes `[lsp]`.
- Its standard error goes to the log at `debug`; the last 50 lines are kept
  for `/lsp` and error results.
- Files asked about are opened with their text from disk and kept in sync:
  before each request, an open file that changed on disk gets `didChange`
  with the full text. At most 50 files stay open; the least recently used
  is closed. Files outside the workspace and `extra_dirs` are never opened.
  Other files the server watches itself.
- Requests from the server: `workspace/configuration` gets `settings`;
  `window/workDoneProgress/create` and `client/registerCapability` are
  acknowledged; `window/showMessageRequest` gets no choice;
  `workspace/applyEdit` is answered with `applied: false`; anything else
  gets "method not found".
- A malformed message fails the server, never the session: a header
  without `Content-Length`, a header line over 1 KiB, a body over 64 MiB or
  a body that is not JSON-RPC.

## Commit

Settings for commit messages, used by `codeagent commit` and the TUI command
`/commit` (see [`commit.md`](commit.md)).
Allowed in the user and the project file.

```toml
[commit]
model   = "local/qwen"   # model for commit messages; default: default_model (codeagent commit), the session model (/commit)
trailer = "Co-Authored-By: codeagent <codeagent@localhost>"   # added after the body; default: none
```

## Skills

Where skills are found (see [`skills.md`](skills.md)). User file only.

```toml
[skills]
# More directories with skills, searched before the default ones. Absolute,
# or starting with ~/. A skill here wins over one of the same name elsewhere.
dirs = ["~/ws/team-skills", "/opt/skills"]

# Search the default directories of OpenCode, Claude Code and .agents, in
# the home directory and in the workspace. Default: true.
default_dirs = true
```

- `dirs`: a list of paths, absolute or starting with `~/`; a relative path
  is a load error naming the entry. Default: empty. A directory that does
  not exist is a warning when skills are listed, not a load error.
- `default_dirs = false` searches only `dirs`. With `true`, the workspace's
  own skill directories are searched too, although a project file may not
  have `[skills]`.

## Agents

Where agents are found, and the agent of a new session (see
[`agents.md`](agents.md)). User file only: a repository may bring agent
files, but it cannot choose which one runs.

```toml
[agents]
# More directories with agents, searched before the default ones. Absolute,
# or starting with ~/. An agent here wins over one of the same name elsewhere.
dirs = ["~/ws/team-agents"]

# Search OpenCode's directories, in the home directory and in the
# workspace. Default: true.
default_dirs = true

# The agent of a new session. Default: "build".
default = "build"
```

- `dirs`: as `skills.dirs`. A directory that does not exist is a warning
  when agents are listed, not a load error.
- `default`: an agent name (`agents.md`, "Format"); another text is a load
  error. A name that is not found is a warning when a session starts, and
  `build` is used.

## Tools

Settings for tools that need more than permissions. User file only; a
project file with `[tools]` is a load error, as it cannot name providers
either.

```toml
[providers.openai.models.image]
id   = "gpt-image-1"
kind = "image"

[tools]
# The image model of generate_image and /image-gen (RFC 0047). Unset: the
# tool is not offered.
image_model = "openai/image"
```

- `image_model` names a model with `kind = "image"`, as a model reference
  (the short form works when one provider has the name). An unknown name
  is a load error (`unknown image model`), and so is a chat model (`is a
  chat model; set kind = "image" on an image model`).
- See [`tools-images.md`](tools-images.md).

## TUI

Settings for the full-screen interface (see [`tui.md`](tui.md)). Only allowed
in the user file, except `git = false` (see [Project files](#project-files)).
All keys are optional; the values shown are the defaults.

```toml
[tui]
theme             = "terminal"  # terminal | dark | light | a bundled theme | a [themes.NAME] table or themes/NAME.toml
symbols           = "auto"      # auto | unicode | ascii
mouse             = true        # capture the mouse: wheel, drag to copy, click; false keeps the terminal's selection
tool_output_lines = 20          # lines of tool output shown before "… N more lines"; 0 = no limit
tool_preview      = "changes"   # changes | all | none: what finished tool calls show
group_tools       = true        # finished calls of one tool in a row as one line: "Ran 5 commands"
group_tools_min   = 2           # fewest calls that form a group, 2–100
clipboard         = "auto"      # auto | osc52 | command | off: how copied text reaches the clipboard
syntax_highlight  = true        # colour code blocks, diffs, new files and commands by their language
timestamps        = false       # show the time of each user message and answer
scroll_lines      = 3           # lines per mouse-wheel step
max_fps           = 30          # redraw limit, 1–120
activity          = "playful"   # playful | plain | off: the line while the session works
git               = true        # the git state of the workspace in the session row
```

| Key | Meaning |
|-----|---------|
| `theme` | Colour theme, see [Themes](#themes). |
| `symbols` | `auto` uses Unicode symbols (`✓ ✗ ▸ ▾`) when the locale is UTF-8, otherwise ASCII (`+ x > v`). |
| `mouse` | When `true`, the mouse wheel scrolls the conversation, a drag selects and copies text, and a click on a tool call expands it ([`tui-conversation.md`](tui-conversation.md), "Copy"); the terminal's own selection then needs `Shift` held (in most terminals). |
| `tool_output_lines` | Maximum lines of a tool's output shown in an expanded entry or a preview before it is cut. The full text is shown with `Enter` on the call, and in the details view (`o`). |
| `tool_preview` | What finished tool calls show below their summary ([`tui-conversation.md`](tui-conversation.md), "Conversation entries"): `changes` the diff of edits and writes, the last lines of commands and the error of failed calls; `all` every call expanded; `none` one line each. Calls waiting for permission are always expanded. |
| `group_tools` | Show finished calls of one tool that follow each other as one line, `▸ Ran 5 commands`, which a click or `Enter` opens ([`tui-conversation.md`](tui-conversation.md), "Conversation entries", RFC 0043). `false` shows each call on its own. |
| `group_tools_min` | The fewest calls that form a group, 2–100. |
| `expand_tool_calls` | Deprecated: `true` reads as `tool_preview = "all"`; `tool_preview` wins when both are set. |
| `clipboard` | How copied text reaches the clipboard ([`tui-conversation.md`](tui-conversation.md), "Copy"): `auto` the terminal's OSC 52 sequence and, when the session is local, `wl-copy`, `xclip`, `xsel` or `pbcopy`; `osc52` only the sequence; `command` only the command; `off` nothing. Also whether `Ctrl-V` may read images from it ([`tui-conversation.md`](tui-conversation.md), "Images"): `auto` when local, `command` always, `osc52` and `off` never. |
| `syntax_highlight` | Colour code by its language ([`tui-settings.md`](tui-settings.md), "Syntax highlighting"); `false` for slow terminals or plain output. |
| `timestamps` | Prefix entries with `HH:MM`. |
| `scroll_lines` | Mouse-wheel scroll step. |
| `max_fps` | Upper limit for redraws per second. |
| `git` | The git state of the workspace in the session row, the status box and `codeagent ls` (RFC 0050; [`tui-status.md`](tui-status.md), "Token counters"). `false` hides it, and the server then runs no `git` for the session at all. Read from the workspace's configuration when the session starts and when a turn ends. A project file may set `false`, not `true`. |
| `activity` | The activity line above the input while the session works ([`tui-conversation.md`](tui-conversation.md), "Activity line"). `playful`: a playful verb per turn with a shimmer; `plain`: `Thinking…` and `Writing…`; `off`: no line (tool call spinners still move). |

### Themes

A theme gives a colour to each part of the interface.

| Theme | Meaning |
|-------|---------|
| `terminal` | Uses only the terminal's 16-colour palette, so it follows the terminal's own theme. Default. |
| `dark` | Built-in theme for dark backgrounds, using 256 colours. |
| `light` | Built-in theme for light backgrounds, using 256 colours. |
| `atom-one-dark`, `nord`, `gruvbox-dark`, `solarized-light`, `emacs`, `flexoki-dark`, `flexoki-light`, `material-oceanic`, `monokai`, `nightfox`, `one-light`, `solarized-dark`, `textual-dark`, `tokyo-night` | Bundled with `codeagent`, see [Theme files](#theme-files). |
| `NAME` | A theme defined as `[themes.NAME]` in the user file, or as a theme file `themes/NAME.toml`. |

`dark` and `light` use the 256 colours:

| Key | `dark` | `light` |
|-----|--------|---------|
| `text` | 252 | 235 |
| `dim` | 244 | 245 |
| `user` | 117 bold | 25 bold |
| `accent` | 75 | 26 |
| `border` | 240 | 250 |
| `selection` | background 238 | background 254 |
| `success`, `diff_add` | 114 | 28 |
| `error`, `diff_remove` | 203 bold | 160 bold |
| `warning` | 221 | 136 |

`terminal` uses the 16 colours, and the dim and reversed attributes for `dim`,
`border` and `selection`; a custom theme that sets one of these uses the
colour instead.

A custom theme starts from a built-in one and changes some colours:

```toml
[themes.solar]
base = "dark"               # theme to start from: terminal | dark | light
user        = "cyan"
accent      = "#e5a50a"
diff_add    = "#26a269"
diff_remove = "#c01c28"
code        = "Solarized (dark)"   # syntax highlighting theme
```

| Colour key | Used for |
|------------|----------|
| `background` | Painted over the whole screen when set; text without a colour then gets the `text` colour. Without it the terminal's background stays, as for the three built-in themes. |
| `text` | Normal text: model answers. |
| `dim` | Notices, hints, collapsed tool results. |
| `user` | User messages. |
| `accent` | Header, selected entries, active border. |
| `border` | Inactive borders and separators. |
| `selection` | Background of the selected row in lists. |
| `success` | `✓` and successful tool results. |
| `error` | `✗`, errors. |
| `warning` | `?` waiting for permission, `●` waiting sessions, `⚠` marks. |
| `diff_add` | Added lines in diffs. |
| `diff_remove` | Removed lines in diffs. |
| `code` | The syntax theme for code: `ansi` (on the terminal's 16 colours), `atom-one-dark`, `nord`, `gruvbox-dark`, `emacs`, `flexoki-dark`, `flexoki-light`, `material-oceanic`, `monokai`, `nightfox`, `one-light`, `textual-dark`, `tokyo-night` (the syntax colours of the bundled themes of that name), `base16-ocean.dark`, `base16-eighties.dark`, `base16-mocha.dark`, `base16-ocean.light`, `InspiredGitHub`, `Solarized (dark)` or `Solarized (light)`. Without it: `ansi` over `terminal`, `base16-ocean.dark` over `dark`, `InspiredGitHub` over `light`. Another name is an error. |

Colour values: one of the 16 ANSI colour names (`black`, `red`, `green`,
`yellow`, `blue`, `magenta`, `cyan`, `white`, and `bright_` + each of them),
a 256-colour index (`0`–`255`), `"#rrggbb"`, or `"default"` (the terminal's
default foreground or background). In a terminal without true-colour support
(`COLORTERM` is not `truecolor` or `24bit`), `#rrggbb` is shown as the
nearest of the 6×6×6 cube and the grey ramp of the 256 colours.

A theme may not set `base` to itself or to another custom theme; without
`base` it starts from `terminal`. A custom theme may not use the name of a
built-in theme. An unknown colour key or value is a load error.

The environment variable `NO_COLOR` (any value) turns all colours off,
whatever the theme. `CODEAGENT_THEME` overrides `tui.theme` for one run.

### Theme files

A theme can also be a file of its own, so it can be shared and copied without
editing the configuration.

- **Directory:** `themes/` next to the user file, so
  `$XDG_CONFIG_HOME/codeagent/themes/` by default, or next to the `--config` file.
  Each `NAME.toml` there is the theme `NAME`; a name has letters, digits, `-`
  and `_`. Other files are ignored, and so is a missing directory.
- **Content:** the keys of a `[themes.NAME]` table, at the top level:

  ```toml
  # ~/.config/codeagent/themes/nord.toml
  base        = "dark"
  background  = "#2e3440"
  text        = "#d8dee9"
  accent      = "#81a1c1"
  ```

- **Bundled:** `atom-one-dark`, `nord`, `gruvbox-dark` and `solarized-light`,
  then `emacs`, `flexoki-dark`, `flexoki-light`, `material-oceanic`, `monokai`,
  `nightfox`, `one-light`, `solarized-dark`, `textual-dark` and `tokyo-night`
  come with `codeagent`, in this order and in this format (`themes/` in the
  source), so one can be copied into the directory and changed. Each sets every
  colour key, `background` included, and its `code`; the header comment names
  the source and licence of its colours. `emacs` is GNU Emacs without a custom
  theme, its default light faces.
- **Precedence:** a `[themes.NAME]` table, then a file, then a bundled theme. A
  file `nord.toml` replaces the bundled `nord`, and so does a table. A table and
  a file of the same name are an error. `terminal`, `dark` and `light` cannot be
  replaced.
- `base` is one of `terminal`, `dark`, `light`, as for tables.
- **Errors** name the theme file and line. A broken theme file is a load error
  only if it is the theme in use (`tui.theme` or `CODEAGENT_THEME`); otherwise it is
  left out, and the TUI's theme list shows it with its error. A broken file
  does not fall back to a bundled theme of its name.
- `codeagent` never writes into the directory.

### Writing the user file

The TUI reads `[tui]`, `[themes]` and the theme files itself: when it starts,
on `config_reloaded`, and when `/settings` or `/theme` opens. A change applies
at once to the running TUI. An invalid change keeps the previous settings and
shows the error in the status line.

`codeagent` writes the user file only from `/settings` and `/theme` (see
[`tui-settings.md`](tui-settings.md), "Settings"), which set or remove keys of `[tui]`, and from
the model picker's default tick, `/model … --default` (TUI and `codeagent chat`) and
`codeagent models --set-default`, which set `default_model` (RFC 0021). It keeps the
rest of the file, comments and order included; it checks the new text as
loading would and writes nothing if that fails; for `[tui]` it also writes
nothing if the file changed since it was read; it replaces the file atomically
with its mode kept, through a link to its target.

- `default_model` is written as the full `provider/model`, also when the
  short form was given. An existing key keeps its place and the comment on
  its line; a new one goes before the first table.
- The project file is never written: it comes with the repository.
- `CODEAGENT_MODEL` and a project file's `default_model` still win over the saved
  value; the clients say so after the save.

## Providers and models

```toml
# Model used for new sessions unless another one is chosen.
# Written as "<provider>/<model>", using the names defined below.
default_model = "anthropic/sonnet"

[providers.anthropic]
api         = "anthropic"                 # API type, see below
api_key_env = "ANTHROPIC_API_KEY"         # environment variable with the key

[providers.anthropic.models.sonnet]
id                = "claude-sonnet-5-5"   # model id sent to the API
context_window    = 200000                # tokens
max_output_tokens = 64000

[providers.anthropic.models.opus]
id                = "claude-opus-5-5"
context_window    = 200000
max_output_tokens = 64000

[providers.local]
api      = "openai-compatible"
base_url = "http://localhost:11434/v1"    # e.g. Ollama; no key needed

[providers.local.models.qwen]
id             = "qwen3-coder:30b"
context_window = 32768

[providers.gemini]
api         = "gemini"                    # Google's Gemini API (RFC 0032)
api_key_env = "GEMINI_API_KEY"

[providers.gemini.models.flash]
id                = "gemini-3.8-flash"
context_window    = 1048576
max_output_tokens = 65536

[providers.gemini.models.hydrogen]
id                = "gemini-4-hydrogen"
context_window    = 1048576
max_output_tokens = 65536
```

### Provider keys

| Key            | Required | Meaning |
|----------------|----------|---------|
| `api`          | yes      | API type: `anthropic`, `openai-compatible` or `gemini` (RFC 0032). Decides which adapter encodes requests and decodes answers, see [`providers.md`](providers.md). |
| `base_url`     | no       | API address. Default: the official address of the API type (`https://api.anthropic.com`, `https://generativelanguage.googleapis.com`). Required for `openai-compatible`. |
| `api_key`      | no       | The API key itself. Only for a user file that nobody else can read; prefer `api_key_env` or `api_key_cmd`. Must not be empty. |
| `api_key_env`  | no       | Name of the environment variable that holds the API key. |
| `api_key_cmd`  | no       | Command whose output is the API key, e.g. `pass show anthropic`. Run with `sh -c` once when the provider is first used; it must finish within 30 s. The trailing newline is removed. Empty output or a non-zero exit is an error that shows the command's standard error. **(assumption)** |
| `timeout_s`    | no       | Request timeout in seconds. Default 300. |
| `max_retries`  | no       | Retries for network errors and rate limits. Default 3. |
| `cache`        | no       | `true` or `false`: mark requests for the provider's prompt cache (`anthropic`; see [`providers.md`](providers.md), "anthropic"). Default `true`. The openai-compatible and gemini APIs cache without marks and ignore it. |

At most one of `api_key`, `api_key_env` and `api_key_cmd` is set. With none,
requests are sent without a key. A user file that holds an `api_key` and
that others may read (any of the mode bits `077`) gives a warning, not an
error (RFC 0035): `config.toml: api_key is readable by other users (mode
0644); run chmod 600 config.toml`. `codeagent run` prints it on standard
error, the TUI shows it as a notice when it starts. Providers, and so `api_key`, are only allowed
in the user file, never in a project file. The key is never written to a log
or shown in the TUI.

### Model keys

| Key                 | Required | Meaning |
|---------------------|----------|---------|
| `id`                | yes      | Model id the provider's API expects. For `gemini` it is part of the request path, so `/`, `?` and `#` are a load error. |
| `display_name`      | no       | Name shown in the TUI. Default: the model's config name. |
| `context_window`    | yes      | Maximum context size in tokens; used for the header gauge and history truncation. Not for an image model. |
| `max_output_tokens` | no       | Maximum tokens per answer. Default: provider default. |
| `temperature`       | no       | Sampling temperature. Default: provider default. |
| `kind`              | no       | `chat` (default) or `image` (RFC 0047). An image model makes images for `generate_image` ([Tools](#tools)); it needs no `context_window`, does not read images, is never a session's model (not in `default_model`, `--model`, `/model`, `commit.model`, `CODEAGENT_MODEL` or the model picker) and is listed by `codeagent models` with `image`. On an `anthropic` provider it is a load error. |
| `images`            | no       | `true` or `false`: the model reads images in messages (RFC 0034, [`tui-conversation.md`](tui-conversation.md), "Images"). Default `true` for `anthropic` and `gemini`, `false` for `openai-compatible`, where many local models read only text. A message with images to a model without is refused. A model set to `true` that refuses an image gets text notes instead for the rest of the session ([`agent-loop.md`](agent-loop.md), "Errors"). |

### Model references

A model is referred to as `<provider>/<model>`, using the names of the config
tables, e.g. `anthropic/opus` or `local/qwen`. This is the form used by
`default_model`, `--model`, `/model`, `codeagent ls` and the TUI. If only one
provider defines a model with that name, the provider part may be left out
(`--model opus`). **(assumption)**

## Validation

The configuration is checked when it is loaded. Errors name the file, line and
key, e.g. `config.toml:14: providers.local.models.qwen: missing context_window`.

It is an error when:

- no provider or no model is defined;
- `default_model` is missing or does not name a defined model;
- a provider has an unknown `api`, more than one of `api_key`, `api_key_env`
  and `api_key_cmd`, or an empty `api_key`;
- an `openai-compatible` provider has no `base_url`;
- `base_url` does not start with `http://` or `https://`;
- a provider or model name is empty or contains `/`;
- a model has an unknown `kind`, or `kind = "image"` on an `anthropic`
  provider; `tools.image_model` names no image model;
- a chat model has no `context_window`, a model no `id`, or a number is out of range:
  `context_window` and `max_output_tokens` at least 1, `timeout_s` 1–86400,
  `max_retries` 0–100, `temperature` 0–2, `tui.max_fps` 1–120, `tui.group_tools_min` 2–100,
  `limits.max_requests` and `limits.max_tool_calls` 1–10000;
- `commit.model`, `tui.theme`, `CODEAGENT_MODEL` or `CODEAGENT_THEME` names something
  that is not defined;
- a key in `[permissions.allow]`, `[permissions.ask]` or
  `[permissions.deny]` is not a tool or group, its value is not a list of
  strings, or a pattern is empty or invalid;
- a command pattern has unbalanced quotes, or uses `|` in an `allow` rule;
- a detailed rule has no `action` or `tools`, mixes file tools,
  `run_command` and `fetch_url`, has a pattern list that does not fit its
  tools (`paths` for file tools, `commands` for `run_command`, `hosts` for
  `fetch_url`), or has a `message` with `action = "allow"`;
- a host pattern has a scheme, path or port, or `*` other than a leading
  `*.` of a name;
- a path pattern ends in `/`;
- an `extra_dirs` entry is not absolute or `~/`, or has an unknown `access`;
- `[lsp]` has a server name with other characters than letters, digits,
  `.`, `_` and `-`, a server without `command` or `extensions` that is not
  built in, `command = []` for a server that is not built in, an extension
  written with its dot, a root that is absolute or has `..`, an `env` name
  that is not a variable name, two servers for one extension, or
  `lsp.start_timeout_s` outside 1–3600 or `lsp.request_timeout_s` outside
  1–600; or a project file's `[lsp]` has more than `enabled = false` and
  `start = "deny"`.

All errors found are reported, one per line; a TOML syntax error stops at
the first one.

A missing API key (variable not set, command fails) is not a load error; it
is reported when the provider is first used, in the session that uses it, so
other providers still work.

If there is no user config file at all, `codeagent` explains where to create it
and prints an example, then exits with code `2`.

## Logging

`codeagent` writes a log to `$XDG_STATE_HOME/codeagent/codeagent.log` (default
`~/.local/state/codeagent/codeagent.log`), appending to it. It never logs to the
terminal. **(assumption)**

- The environment variable `CODEAGENT_LOG` sets the level filter, e.g. `debug`
  or `codeagent=trace` (syntax of `tracing`'s `EnvFilter`). Default `info`; an
  invalid value falls back to `info`.
- If the log file cannot be opened, the server and `codeagent run` print one
  warning on standard error and run without a log; other commands run
  without one quietly (RFC 0026).
- All processes write the same file; each line starts with the process and
  its id: `server[4242]`, `client[4301]`, `run[4410]`.
- API keys and other secrets are never written to the log, and neither
  are file contents or command output.
- The log file is created with mode `0600` and its directory with mode
  `0700`; a wider mode of an existing file or directory is narrowed when
  `codeagent` starts.

## Reloading

The server reads the configuration when it starts and again when the user
file changes. It checks the file's modification time and size every 2 s;
an editor that replaces the file is noticed the same way.

- A valid new configuration applies to new sessions and to the model pickers
  at once; every client gets the notice `config_reloaded`.
- An invalid new configuration is rejected; the server keeps the previous one
  and sends the errors to every client (`config_rejected`), which shows
  them. A server never starts with an invalid configuration.
- `CODEAGENT_MODEL` and `CODEAGENT_THEME` are read by each client, not by the server:
  `codeagent new` sends its `--model` or `CODEAGENT_MODEL` to the server, which
  checks it.
- A running session keeps its provider and model even if they were removed or
  changed in the configuration; its next model change must pick a model that
  exists. The TUI marks such a model as "not in config".
- The project file is read when a session is created in that workspace.
- When `[lsp]` differs from the one before, all language servers stop and
  their crashes are forgotten; they start again on the next call.
- `[skills]` applies to the next `skills` and `set_skills` request; sessions
  keep the skills they have active, with their saved text.
