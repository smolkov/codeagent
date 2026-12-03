//! The frontmatter of Markdown files with instructions: `SKILL.md`
//! (`spec/skills.md`, "Format") and agent files (`spec/agents.md`,
//! "Format").
//!
//! The file starts with `---`; a line of three or more `-` closes the
//! frontmatter. Between them, `key: value` lines with plain, quoted and
//! block (`>` / `|`) values; indented `key: value` lines below a `key:`
//! line (nested tables, up to [`MAX_DEPTH`] levels); `- item` lists, whose
//! items may be tables; and inline lists of strings (`["a", "b"]`). No YAML
//! crate: the files need no more.
//!
//! A malformed line at the top level is a [`Problem`]. A nested block that
//! cannot be read as a table or a list is kept as plain text, so a file
//! with odd values in keys nobody reads still loads.

/// Levels of keys, the top level included.
pub const MAX_DEPTH: usize = 4;

/// A frontmatter read from a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Frontmatter {
    /// The top-level keys, in order.
    pub entries: Vec<Entry>,
    /// Everything after the frontmatter, without blank lines at the start
    /// and whitespace at the end.
    pub body: String,
}

/// One `key: value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    pub value: Value,
    /// The line of the key in the file, the opening `---` being line 1.
    pub line: usize,
}

/// A value of the frontmatter.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A plain, quoted or block value; also a nested block that could not
    /// be read as a table or list, its lines joined with spaces.
    Text(String),
    /// `- item` lines or `[a, b]`; items are `Text` or `Table`.
    List(Vec<Value>),
    /// Indented `key: value` lines.
    Table(Vec<Entry>),
}

impl Value {
    /// The text of a `Text` value.
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Finds the last entry named `key`: a later key wins, as in YAML readers.
pub fn get<'a>(entries: &'a [Entry], key: &str) -> Option<&'a Entry> {
    entries.iter().rev().find(|e| e.key == key)
}

/// Why a file cannot be read: the message, and the line it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: Option<usize>,
    pub message: String,
}

impl Problem {
    pub fn at(line: usize, message: impl Into<String>) -> Problem {
        Problem {
            line: Some(line),
            message: message.into(),
        }
    }

    pub fn file(message: impl Into<String>) -> Problem {
        Problem {
            line: None,
            message: message.into(),
        }
    }
}

/// Reads the bytes of a file of at most `max` bytes.
pub fn read(bytes: &[u8], max: usize) -> Result<Frontmatter, Problem> {
    if bytes.len() > max {
        return Err(Problem::file(format!("larger than {} KiB", max / 1024)));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Problem::file("not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return Err(Problem::at(
            1,
            "no frontmatter: the file must start with ---",
        ));
    }
    let Some(end) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| is_closing(l))
        .map(|(i, _)| i)
    else {
        return Err(Problem::at(1, "the frontmatter has no closing --- line"));
    };
    let front: Vec<Line> = lines
        .get(1..end)
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .map(|(i, l)| Line::new(i + 2, l))
        .collect();
    let entries = map(&front, 1, true)?;
    let body = lines.get(end + 1..).unwrap_or(&[]).join("\n");
    let body = body.trim_start_matches('\n').trim_end().to_owned();
    Ok(Frontmatter { entries, body })
}

/// A line of three or more `-` at the start of the line.
fn is_closing(line: &str) -> bool {
    let line = line.trim_end();
    line.len() >= 3 && line.chars().all(|c| c == '-')
}

/// A frontmatter line: its number, indentation and text without it.
#[derive(Debug, Clone, Copy)]
struct Line<'a> {
    number: usize,
    indent: usize,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn new(number: usize, raw: &'a str) -> Line<'a> {
        let text = raw.trim_start_matches([' ', '\t']);
        Line {
            number,
            indent: raw.len() - text.len(),
            text: text.trim_end(),
        }
    }

    fn is_blank(&self) -> bool {
        self.text.is_empty()
    }

    fn is_blank_or_comment(&self) -> bool {
        self.text.is_empty() || self.text.starts_with('#')
    }

    fn is_item(&self) -> bool {
        self.text == "-" || self.text.starts_with("- ")
    }
}

/// The `key: value` lines of one level. `top` is the frontmatter itself,
/// where list items without a key are passed over, as before nested
/// values were read.
fn map(lines: &[Line], depth: usize, top: bool) -> Result<Vec<Entry>, Problem> {
    let base = lines
        .iter()
        .find(|l| !l.is_blank_or_comment())
        .map(|l| l.indent)
        .unwrap_or(0);
    let mut entries = Vec::new();
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        i += 1;
        if line.is_blank_or_comment() {
            continue;
        }
        if line.indent != base || (line.is_item() && !top) {
            return Err(Problem::at(line.number, "expected `key: value`"));
        }
        if line.is_item() {
            // An item without its key belongs to nothing that is read.
            while lines
                .get(i)
                .is_some_and(|l| l.is_blank() || l.indent > base)
            {
                i += 1;
            }
            continue;
        }
        let Some((key, rest)) = split_key(line.text) else {
            return Err(Problem::at(line.number, "expected `key: value`"));
        };
        // The lines that follow and belong to this key: indented ones, and
        // `- item` lines at the same indentation after an empty value.
        let start = i;
        while lines.get(i).is_some_and(|l| {
            l.is_blank() || l.indent > base || (rest.is_empty() && l.indent == base && l.is_item())
        }) {
            i += 1;
        }
        let more = lines.get(start..i).unwrap_or(&[]);
        let value = value(rest, more, line.number, depth)?;
        entries.push(Entry {
            key,
            value,
            line: line.number,
        });
    }
    Ok(entries)
}

/// `key: rest` with a plain or quoted key.
fn split_key(text: &str) -> Option<(String, &str)> {
    let quoted = match text.chars().next() {
        Some('"') => Some(double_quoted_prefix(text.get(1..)?)?),
        Some('\'') => Some(single_quoted_prefix(text.get(1..)?)?),
        _ => None,
    };
    if let Some((key, after)) = quoted {
        let rest = after.trim_start().strip_prefix(':')?;
        if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            return None;
        }
        return Some((key, rest.trim()));
    }
    let (key, rest) = text.split_once(':')?;
    Some((key.trim().to_owned(), rest.trim()))
}

/// The value after `key:`, with the lines that belong to it.
fn value(rest: &str, more: &[Line], line: usize, depth: usize) -> Result<Value, Problem> {
    if let Some(indicator) = rest.strip_prefix(['>', '|']) {
        let folded = rest.starts_with('>');
        let indicator = strip_comment(indicator).trim();
        if !indicator
            .chars()
            .all(|c| c == '-' || c == '+' || c.is_ascii_digit())
        {
            return Err(Problem::at(line, format!("unknown block `{rest}`")));
        }
        return Ok(Value::Text(block(more, folded)));
    }
    if let Some(inner) = rest.strip_prefix('"') {
        return double_quoted_prefix(inner)
            .map(|(s, _)| Value::Text(s))
            .ok_or_else(|| Problem::at(line, "unterminated \"string\""));
    }
    if let Some(inner) = rest.strip_prefix('\'') {
        return single_quoted_prefix(inner)
            .map(|(s, _)| Value::Text(s))
            .ok_or_else(|| Problem::at(line, "unterminated 'string'"));
    }
    let plain = strip_comment(rest).trim();
    if let Some(list) = inline_list(plain) {
        return Ok(Value::List(list));
    }
    let content: Vec<Line> = more
        .iter()
        .filter(|l| !l.is_blank_or_comment())
        .copied()
        .collect();
    if plain.is_empty() && !content.is_empty() && depth < MAX_DEPTH {
        if content.first().is_some_and(|l| l.is_item()) {
            if let Some(list) = list(more, depth) {
                return Ok(Value::List(list));
            }
        } else if let Ok(table) = map(more, depth + 1, false) {
            return Ok(Value::Table(table));
        }
    }
    // A plain value goes on over the lines that follow, joined with spaces.
    let mut parts = vec![plain.to_owned()];
    parts.extend(
        more.iter()
            .map(|l| strip_comment(l.text).trim().to_owned())
            .filter(|l| !l.is_empty()),
    );
    Ok(Value::Text(
        parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    ))
}

/// `- item` lines; an item that starts with `key:` is a table, its other
/// keys on the indented lines after it. `None` when a line is not an item.
fn list(lines: &[Line], depth: usize) -> Option<Vec<Value>> {
    let base = lines.iter().find(|l| !l.is_blank_or_comment())?.indent;
    let mut items = Vec::new();
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        i += 1;
        if line.is_blank_or_comment() {
            continue;
        }
        if line.indent != base || !line.is_item() {
            return None;
        }
        let content = line.text.get(1..).unwrap_or("").trim_start();
        let start = i;
        while lines
            .get(i)
            .is_some_and(|l| l.is_blank() || l.indent > base)
        {
            i += 1;
        }
        let rest = lines.get(start..i).unwrap_or(&[]);
        let as_table = split_key(content)
            .filter(|_| depth < MAX_DEPTH)
            .and_then(|_| {
                let mut item = vec![Line {
                    number: line.number,
                    indent: base + (line.text.len() - content.len()),
                    text: content,
                }];
                item.extend_from_slice(rest);
                map(&item, depth + 1, false).ok()
            });
        items.push(match as_table {
            Some(table) => Value::Table(table),
            None => Value::Text(scalar(content)),
        });
    }
    Some(items)
}

/// `[a, "b c", 'd']` on one line; `None` if `text` is not one.
fn inline_list(text: &str) -> Option<Vec<Value>> {
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut items = Vec::new();
    let mut rest = inner.trim_start();
    while !rest.is_empty() {
        let (item, after) = match rest.chars().next() {
            Some('"') => double_quoted_prefix(rest.get(1..)?)?,
            Some('\'') => single_quoted_prefix(rest.get(1..)?)?,
            _ => {
                let end = rest.find(',').unwrap_or(rest.len());
                (
                    rest.get(..end)?.trim().to_owned(),
                    rest.get(end..).unwrap_or(""),
                )
            }
        };
        items.push(Value::Text(item));
        let after = after.trim_start();
        rest = match after.strip_prefix(',') {
            Some(next) => next.trim_start(),
            None if after.is_empty() => after,
            None => return None,
        };
    }
    Some(items)
}

/// A one-line value: quoted, or plain without its comment.
fn scalar(text: &str) -> String {
    let quoted = match text.chars().next() {
        Some('"') => text.get(1..).and_then(double_quoted_prefix),
        Some('\'') => text.get(1..).and_then(single_quoted_prefix),
        _ => None,
    };
    match quoted {
        Some((s, _)) => s,
        None => strip_comment(text).trim().to_owned(),
    }
}

/// A plain value ends before ` #`.
fn strip_comment(text: &str) -> &str {
    if text.trim_start().starts_with('#') {
        return "";
    }
    match text.find(" #") {
        Some(at) => text.get(..at).unwrap_or(text),
        None => text,
    }
}

/// The lines of a `>` or `|` block, without their common indentation.
fn block(lines: &[Line], folded: bool) -> String {
    let indent = lines
        .iter()
        .filter(|l| !l.is_blank())
        .map(|l| l.indent)
        .min()
        .unwrap_or(0);
    let lines: Vec<String> = lines
        .iter()
        .map(|l| {
            if l.is_blank() {
                String::new()
            } else {
                format!("{}{}", " ".repeat(l.indent - indent), l.text)
            }
        })
        .collect();
    let text = if folded {
        let mut out = String::new();
        for line in &lines {
            if line.is_empty() {
                out.push('\n');
            } else {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push(' ');
                }
                out.push_str(line);
            }
        }
        out
    } else {
        lines.join("\n")
    };
    text.trim().to_owned()
}

/// The text of a `"…"` string whose opening quote is cut off, and what
/// follows its closing quote.
fn double_quoted_prefix(inner: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = inner.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((out, inner.get(at + 1..).unwrap_or(""))),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// As [`double_quoted_prefix`] for `'…'`, where `''` is one quote.
fn single_quoted_prefix(inner: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = inner.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\'' {
            if chars.peek().map(|(_, c)| *c) == Some('\'') {
                chars.next();
                out.push('\'');
            } else {
                return Some((out, inner.get(at + 1..).unwrap_or("")));
            }
        } else {
            out.push(c);
        }
    }
    None
}

#[cfg(test)]
mod tests;
