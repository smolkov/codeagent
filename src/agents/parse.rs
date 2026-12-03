//! The keys of an agent file (see `spec/agents.md`, "Format").

use std::path::Path;

use super::{Agent, Context, MAX_DESCRIPTION, Mode, Model, Source, permissions};
use crate::config::ModelRef;
use crate::frontmatter::{self, Entry, Frontmatter, Problem};

/// The agent of a file read by the frontmatter reader; `Ok(None)` when it
/// is disabled. `shown` is the file as warnings name it.
pub(super) fn agent(
    name: &str,
    file: &Path,
    source: Source,
    front: &Frontmatter,
    ctx: &Context<'_>,
    shown: &str,
) -> Result<Option<Agent>, Problem> {
    let entries = &front.entries;
    let get = |key: &str| frontmatter::get(entries, key);
    let text = |key: &str| get(key).and_then(|e| e.value.text());
    let mut warnings = Vec::new();
    let mut warn = |entry: &Entry, message: String| {
        warnings.push(format!("{shown}:{}: {message}", entry.line));
    };
    for key in ["disable", "disabled"] {
        if let Some(entry) = get(key)
            && boolean(entry, &mut warn) == Some(true)
        {
            return Ok(None);
        }
    }
    let description = text("description")
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|d| !d.is_empty())
        .ok_or_else(|| Problem::file("no description"))?;
    if description.chars().count() > MAX_DESCRIPTION {
        return Err(Problem::file(format!(
            "the description is longer than {MAX_DESCRIPTION} characters"
        )));
    }
    let mut agent = Agent::plain(name, &description, source, &front.body);
    agent.file = Some(file.to_path_buf());

    if let Some(entry) = get("mode") {
        match entry.value.text().map(str::trim) {
            Some("primary") => agent.mode = Mode::Primary,
            Some("subagent") => agent.mode = Mode::Subagent,
            Some("all") => agent.mode = Mode::All,
            _ => warn(
                entry,
                "mode: use primary, subagent or all; primary is used".into(),
            ),
        }
    }
    if let Some(entry) = get("model") {
        let wanted = entry.value.text().unwrap_or_default();
        match model_ref(wanted, ctx.models) {
            Some(model) => agent.model = Some(model),
            None => warn(
                entry,
                format!(
                    "model `{}` is not in your config file; the agent runs on the session's model",
                    wanted.trim()
                ),
            ),
        }
    }
    if let Some(entry) = get("temperature") {
        match entry
            .value
            .text()
            .and_then(|t| t.trim().parse::<f64>().ok())
        {
            Some(t) if (0.0..=2.0).contains(&t) => agent.temperature = Some(t),
            _ => warn(entry, "temperature: use a number from 0 to 2".into()),
        }
    }
    // `steps` is OpenCode's current key and wins over `maxSteps`.
    if let Some(entry) = get("steps").or_else(|| get("maxSteps")) {
        match entry
            .value
            .text()
            .and_then(|t| t.trim().parse::<u32>().ok())
        {
            Some(n) if n >= 1 => agent.steps = Some(n),
            _ => warn(
                entry,
                format!("{}: use a whole number of at least 1", entry.key),
            ),
        }
    }
    if let Some(entry) = get("hidden") {
        agent.hidden = boolean(entry, &mut warn) == Some(true);
    }
    if let Some(entry) = get("color") {
        match entry.value.text().map(str::trim) {
            Some(c) if is_color(c) => agent.color = Some(c.to_owned()),
            _ => warn(entry, "color: use #rrggbb".into()),
        }
    }
    let built = permissions::read(entries, &agent.name, file, source, ctx, shown);
    warnings.extend(built.warnings);
    agent.tools_off = built.tools_off;
    agent.defaults = built.defaults;
    agent.rules = built.rules;
    agent.widens = built.widens;
    agent.warnings = warnings;
    Ok(Some(agent))
}

/// `true` or `false`; anything else is a warning and `None`.
fn boolean(entry: &Entry, warn: &mut impl FnMut(&Entry, String)) -> Option<bool> {
    match entry.value.text().map(str::trim) {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => {
            warn(entry, format!("{}: use true or false", entry.key));
            None
        }
    }
}

fn is_color(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The model `text` names: `provider/name` of the user file, `provider/id`
/// as OpenCode writes it, or a name only one provider has. A `#variant`
/// suffix is ignored. Only models of the user file are found.
pub(super) fn model_ref(text: &str, models: &[Model]) -> Option<ModelRef> {
    let text = text.split('#').next().unwrap_or_default().trim();
    let found = |m: &Model| ModelRef {
        provider: m.provider.clone(),
        model: m.name.clone(),
    };
    if let Some((provider, model)) = text.split_once('/') {
        let of_provider = || models.iter().filter(|m| m.provider == provider);
        return of_provider()
            .find(|m| m.name == model)
            .or_else(|| of_provider().find(|m| m.id == model))
            .map(found);
    }
    let mut named = models.iter().filter(|m| m.name == text);
    match (named.next(), named.next()) {
        (Some(m), None) => Some(found(m)),
        _ => None,
    }
}
