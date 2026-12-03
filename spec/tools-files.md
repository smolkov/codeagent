# Tools: files

Reading, listing, searching, changing, moving and deleting files. Part of the [Tools](tools.md) specification; the rules for all tools are in its "Common rules".

## read_file

Reads lines of a text file.

```json
{
  "path":   "src/parse.rs",
  "offset": 1,
  "limit":  2000
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `path` | yes | File to read. |
| `offset` | no | First line, counted from 1. Default 1. |
| `limit` | no | Most lines to return, 1–2000. Default 2000. |

Result: the lines, each with its number, right-aligned to six places, and an
arrow:

```
     1→use std::fs;
     2→
     3→fn parse(input: &str) -> Vec<Line> {
```

- Lines longer than 2000 characters are cut, with `… (line cut)` at the end.
- If the file has more lines after the returned ones, a last line says
  `… 1 234 more lines; use offset 2001 to read on`.
- An empty file gives `(empty file)`; an offset after the last line gives
  `(file has 120 lines)`.
- A call with the same `path`, `offset` and `limit` (defaults filled in) as
  an earlier call of the session, whose result is exactly the same and is
  still sent whole, gives the model `unchanged since your read_file call
  c1; the content above is current` instead (RFC 0028). Only a result that
  will stay whole in the next request counts (see
  [`agent-loop.md`](agent-loop.md), "Trimmed results"). The TUI shows the
  content.

Errors: file not found (with up to three similar names in the same
directory: the same name ignoring case, or at most two letters different,
added or missing; closest first), path is a directory (use `list_files`),
binary file, permission denied by the operating system.

Shown: path and line range; expanded: the returned lines.

Permission: the path (see [Permissions](tools.md#permissions)).

## list_files

Lists files and directories that match a glob.

```json
{
  "path":    "src",
  "pattern": "**/*.rs"
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `path` | no | Directory to start in. Default: the workspace. |
| `pattern` | no | Glob, relative to `path`: `*` within one directory, `**` across directories, `?` one character, `{a,b}` alternatives. Default `*`: the entries of `path` itself. |

Result: matching paths, relative to the workspace, one per line, sorted;
directories end with `/`.

- Entries ignored by `.gitignore`, `.ignore` and the global git excludes
  are left out, also outside git repositories. `.git` is never listed.
  Other hidden files are listed. **(assumption)**
- Symbolic links are listed but not followed into directories.
- At most 1000 entries; if there are more, a last line says
  `… 4 321 more entries; use a narrower path or pattern`.
- No match gives `(no files match)`.

Errors: `path` not found or not a directory, invalid glob.

Shown: path and pattern; expanded: the list.

Permission: `path`, then each entry (see [Permissions](tools.md#permissions)).

## search_files

Searches the contents of text files for a regular expression.

```json
{
  "pattern":     "fn parse\\(",
  "path":        "src",
  "glob":        "*.rs",
  "ignore_case": false
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `pattern` | yes | Regular expression (Rust `regex` syntax), matched per line. |
| `path` | no | File or directory to search. Default: the workspace. |
| `glob` | no | Only files whose name or path below `path` matches this glob. |
| `ignore_case` | no | Case-insensitive search. Default `false`. |

Result: one line per matching line, `path:line: text`, files in sorted
order:

```
src/parse.rs:3: fn parse(input: &str) -> Vec<Line> {
src/main.rs:17:     let lines = parse(&text);
```

- The same files are searched as `list_files` would list: `.gitignore` is
  respected, `.git` is skipped. Binary files are skipped.
- Matching lines are cut to 300 characters around the match.
- At most 200 matches; if there are more, a last line says
  `… more matches in 12 files; use a narrower pattern, path or glob`.
- No match gives `(no matches)`.

Errors: invalid regular expression (with the parser's message), `path` not
found, invalid glob.

Shown: pattern and path; expanded: the matches.

Permission: `path`, then each file with the `read_file` rules (see
[Permissions](tools.md#permissions)).

## edit_file

Replaces exact text in an existing file.

```json
{
  "path":        "src/parse.rs",
  "old_text":    "for i in 0..lines.len() - 1 {",
  "new_text":    "for i in 0..lines.len() {",
  "replace_all": false
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `path` | yes | File to change. It must exist. |
| `old_text` | yes | Text to replace, exactly as in the file, including indentation. Not empty. |
| `new_text` | yes | Replacement; may be empty to delete `old_text`. Must differ from `old_text`. |
| `replace_all` | no | Replace every occurrence. Default `false`: `old_text` must occur exactly once. |
| `edits` | no | Several replacements, `[{old_text, new_text, replace_all}]`, in place of the three fields above. |

`edits` takes one form or the other: with `edits`, none of `old_text`,
`new_text` and `replace_all` may be given; without it, `old_text` and
`new_text` are required.

- The edits apply in order, each to the text the edits before it left,
  with the same rules as a single replacement. If one fails, nothing is
  written and the error names it: `edit 2 of 3: old_text not found in
  src/a.rs`. The checks of empty and unchanged text run before the file is
  read.
- One question shows one diff of the whole change. At most 50 edits in one
  call.
- Edits that together leave the file as it was are an error.

- Matching is exact: no trimming, no case or whitespace folding. Line
  numbers from `read_file` (`  12→`) are not part of the text.
- In a file with CRLF line endings, `\n` in `old_text` and `new_text`
  stands for `\r\n`, so the model does not need to know the line endings.
  **(assumption)**
- The file does not need to be read first; the exact match already fails
  if the file changed in that place. **(assumption)**
- The permission question shows the change as a unified diff. The file is
  checked again just before writing; if it changed since the question was
  opened, the call fails with "file changed while waiting for permission".
- The file is written to a temporary file in the same directory and then
  renamed over the original, so it is never left half written. Its
  permissions are kept.

Result: `edited src/parse.rs: replaced 1 occurrence (line 12)`, or with
`replace_all`, `replaced 3 occurrences (lines 12, 40, 41)`. With `edits`:
`edited src/a.rs: 3 edits (lines 12, 40–44, 90)`; the line ranges are the
changed lines of the new file, from the diff, so edits next to each other
share a range and a deletion counts as the line after it. When a
language server reports errors for the file, they follow (see
[Errors after an edit](tools-lsp.md#errors-after-an-edit)).

Errors:

| Case | Message |
|------|---------|
| `old_text` not found | `old_text not found in src/parse.rs`; if a match that differs only in whitespace exists, it is quoted with its line number: the first place where the same number of lines, with runs of whitespace taken as one space, equals `old_text` (or, for one line, contains it). |
| Found more than once, without `replace_all` | `old_text occurs 3 times (lines 12, 40, 41); add surrounding text to make it unique, or set replace_all` |
| `old_text` empty, or equal to `new_text` | says so; to create a file, use `write_file` |
| Both forms given, or neither | `give either edits or old_text and new_text, not both`; `old_text and new_text are required unless edits is given` |
| `edits` empty, or more than 50 | `edits is empty; give at least one edit`; `51 edits; at most 50 in one call` |
| File not found, binary, or not valid UTF-8 | says so |

Shown: path and changed line range; expanded: the diff.

Permission: the path (see [Permissions](tools.md#permissions)).

## write_file

Creates a file, or replaces one completely.

```json
{
  "path":      "tests/parse_single_line.rs",
  "content":   "#[test]\nfn single_line() { … }\n",
  "overwrite": false
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `path` | yes | File to write. |
| `content` | yes | The whole new content. |
| `overwrite` | no | Allow replacing an existing file. Default `false`. **(assumption)** |

- Missing parent directories are created.
- Without `overwrite`, an existing file is an error: `src/a.rs exists; use
  edit_file to change it, or set overwrite`.
- The permission question shows the new content, or for `overwrite` a unified
  diff against the old content.
- Written like `edit_file`: temporary file, then rename; the permissions of
  a replaced file are kept, a new file gets the default permissions.

Result: `created tests/parse_single_line.rs (12 lines)` or
`replaced src/a.rs (40 lines, was 38)`, and the errors a language server
reports, as for `edit_file`.

Errors: path is a directory, existing file without `overwrite`, a parent
path is a file (`src is a file, not a directory`), permission denied by the
operating system.

Shown: path and line count; expanded: content or diff.

Permission: the path (see [Permissions](tools.md#permissions)).

## move_file

Moves or renames a file, a link or a directory inside the workspace, an
extra directory or the scratch directory (RFC 0046).

```json
{"from": "src/parse.rs", "to": "src/parse/mod.rs", "overwrite": false}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `from` | yes | What to move. |
| `to` | yes | The new path, with the name; not a directory to move into. |
| `overwrite` | no | Replace a file or link at `to`. Default `false`. |

- A link at the end of `from` or `to` is not followed: the link itself is
  moved, and `to` names the new link. The directories before it are
  resolved as in [Paths](tools.md#paths).
- Missing parent directories of `to` are created.
- An existing `to` is an error without `overwrite`: `src/b.rs exists; set
  overwrite to replace it`. A directory at `to` is always an error (`src is
  a directory; to is the new path, e.g. src/parse.rs`), and so is a file
  at `to` when `from` is a directory.
- A directory with more than 1000 entries below it is refused, so are
  the root of the workspace, of an extra directory and of the scratch
  directory, a directory moved into itself, `from` equal to `to`, and a
  move across file systems (`cannot move across file systems; copy with
  run_command`): a move is one rename, never a copy.
- The permission question shows both paths, the kind, for a directory the
  number of entries and the first 20 of them, the directories it creates
  and whether it replaces a file. Just before the rename, `from` is walked
  again and `to` looked at again; if either changed since the question,
  the call fails with `src/old changed while waiting for permission`.

Result: `moved src/parse.rs to src/parse/mod.rs`, `moved link a to b`,
`moved directory src/old to src/new (12 entries)`; with `overwrite`,
`, replacing the old src/b.rs` follows.

Shown: `move src/a.rs → src/b.rs`, a directory with `(12 entries)`;
expanded: the kind, both paths and the entries.

Permission: `from` and `to` with the `move_file` rules (`move_file` is in
the `edit` group), and for a directory each entry below `from` and the
path it would get below `to`. `from` and the entries below it are also
checked with the `read_file` rules: a file the model may not read could
otherwise be moved to a name it may read. Any `deny` fails the call before
anything changes, naming the path when it is an entry; any `ask` makes the
call ask. The built-in `.git` rule keeps files from being moved into or out
of `.git/`.

## delete_file

Deletes a file, a link or a directory (RFC 0046).

```json
{"path": "build/old", "recursive": true}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `path` | yes | What to delete. |
| `recursive` | no | Delete a directory with everything below it. Default `false`. |

- A link is deleted, not what it points to; a link inside a directory is
  an entry like a file, and nothing behind it is touched.
- Without `recursive`, a file, a link or an empty directory is deleted; a
  directory with entries is an error: `build is a directory with 340
  entries; set recursive to delete it with all of them`.
- Refused like `move_file`: the roots, more than 1000 entries, a path that
  is not found (`not found: build`). The question shows the path, the kind,
  the number of entries and the first 20. Just before deleting, the path is
  walked again; a change since the question fails the call.

Result: `deleted src/a.rs`, `deleted link x`, `deleted directory build (340
entries)`.

Shown: `delete build (340 entries)`; expanded: the kind, the path and the
entries.

Permission: `path` and each entry below it, with the `delete_file` rules
(in the `edit` group) and the `read_file` rules; any `deny` fails the call
before anything is deleted.
