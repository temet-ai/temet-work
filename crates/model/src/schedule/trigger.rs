use crate::repository_change::{Change, Kind};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use toml::Table;

thread_local! {
    static COMPILED: std::cell::RefCell<BTreeMap<String, Weak<Regex>>> = const { std::cell::RefCell::new(BTreeMap::new()) };
    #[cfg(any(test, feature = "fixture"))]
    pub static COMPILATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub kind: Kind,
    filters: BTreeMap<String, Vec<Pattern>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    pub event: Change,
    pub captures: BTreeMap<String, String>,
}

/// Why a change does not start a schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    Kind(Kind),
    Missing(String),
    Excluded { field: String, value: String },
    Other { field: String, value: String },
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Kind(kind) => write!(f, "it starts on {}", kind.name()),
            Self::Missing(field) => write!(f, "the change has no {field}"),
            Self::Excluded { field, value } => write!(f, "{field} {value} is excluded"),
            Self::Other { field, value } => write!(f, "{field} {value} matches no pattern"),
        }
    }
}

impl Payload {
    pub fn lookup(&self, key: &str) -> Option<String> {
        if let Some(name) = key.strip_prefix("match.") {
            return self.captures.get(name).cloned();
        }
        let field = key.strip_prefix("event.")?;
        let event = serde_json::to_value(&self.event).ok()?;
        match event.get(field)? {
            serde_json::Value::Null => None,
            serde_json::Value::String(s) => Some(s.clone()),
            value => Some(value.to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Pattern {
    source: String,
    veto: bool,
    regex: Arc<Regex>,
}

impl Pattern {
    pub(super) fn source(&self) -> &str {
        &self.source
    }

    pub(super) fn accepts(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}
impl Eq for Pattern {}

impl From<Pattern> for String {
    fn from(pattern: Pattern) -> Self {
        pattern.source
    }
}

impl TryFrom<String> for Pattern {
    type Error = String;

    fn try_from(source: String) -> Result<Self, String> {
        let veto = source.starts_with('!');
        let body = source.strip_prefix('!').unwrap_or(&source);
        if body.is_empty() || body.len() > 4096 {
            return Err("each pattern needs 1 to 4096 bytes".into());
        }
        let regex = COMPILED.with_borrow_mut(|compiled| -> Result<_, String> {
            if let Some(regex) = compiled.get(body).and_then(Weak::upgrade) {
                return Ok(regex);
            }
            #[cfg(any(test, feature = "fixture"))]
            COMPILATIONS.set(COMPILATIONS.get() + 1);
            let expression = match body.strip_prefix("re:") {
                Some("") => return Err("re: needs an expression".into()),
                Some(s) => s.to_owned(),
                None => glob(body)?,
            };
            let regex = RegexBuilder::new(&expression)
                .size_limit(1 << 20)
                .dfa_size_limit(1 << 20)
                .build()
                .map_err(|e| e.to_string())?;
            let regex = Arc::new(regex);
            compiled.retain(|_, r| r.strong_count() > 0);
            compiled.insert(body.to_owned(), Arc::downgrade(&regex));
            Ok(regex)
        })?;
        Ok(Self {
            source,
            veto,
            regex,
        })
    }
}

fn glob(s: &str) -> Result<String, String> {
    let mut out = String::from(r"\A");
    let mut chars = s.chars().peekable();
    let mut depth = 0;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str(&regex::escape(
                &chars.next().ok_or("trailing escape")?.to_string(),
            )),
            '?' => out.push_str("[^/]"),
            '*' if chars.next_if_eq(&'*').is_some() => {
                if chars.next_if_eq(&'/').is_some() {
                    out.push_str("(?s:.*/)?");
                } else {
                    out.push_str("(?s:.*)");
                }
            }
            '*' => out.push_str("[^/]*"),
            '[' => {
                out.push_str("[[");
                if chars.next_if(|c| matches!(c, '^' | '!')).is_some() {
                    out.push('^');
                }
                loop {
                    match chars.next().ok_or("unclosed character class")? {
                        ']' => break,
                        '\\' => out.push_str(&regex::escape(
                            &chars.next().ok_or("trailing escape")?.to_string(),
                        )),
                        '-' => out.push('-'),
                        c => out.push_str(&regex::escape(&c.to_string())),
                    }
                }
                out.push_str("]&&[^/]]");
            }
            '{' => {
                depth += 1;
                out.push_str("(?:");
            }
            '}' if depth > 0 => {
                depth -= 1;
                out.push(')');
            }
            '}' => return Err("unmatched closing brace".into()),
            ',' if depth > 0 => out.push('|'),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    if depth != 0 {
        return Err("unclosed alternatives".into());
    }
    out.push_str(r"\z");
    Ok(out)
}

fn valid(kind: Kind, key: &str) -> bool {
    if matches!(key, "id" | "at_ms" | "source" | "project" | "kind") {
        return true;
    }
    match kind {
        Kind::Opened | Kind::Reopened | Kind::Closed => matches!(key, "number" | "milestone"),
        Kind::Labelled => matches!(key, "number" | "milestone" | "label"),
        Kind::Merged => matches!(key, "number" | "branch"),
        Kind::PullClosed | Kind::PullOpened => key == "number",
        Kind::Push => matches!(key, "before" | "after" | "branch" | "commits" | "complete"),
        Kind::CheckPassed | Kind::CheckFailed => matches!(key, "branch" | "head" | "name" | "run"),
        Kind::LowDisk => matches!(key, "machine" | "free_bytes" | "disk_free_min"),
    }
}

fn patterns(value: &toml::Value) -> Result<Vec<Pattern>, String> {
    let list = value
        .as_array()
        .map_or_else(|| std::slice::from_ref(value), Vec::as_slice);
    if list.is_empty() || list.len() > 64 {
        return Err("expected 1 to 64 patterns".into());
    }
    list.iter()
        .map(|v| Pattern::try_from(v.as_str().ok_or("expected a text pattern")?.to_owned()))
        .collect()
}

impl Trigger {
    pub(super) fn parse(on: &str, t: &mut Table) -> Result<Self, String> {
        let kind = Kind::parse(on).map_err(|e| format!("on {e}"))?;
        let mut fields = match t.remove("filters") {
            Some(toml::Value::Table(fields)) => fields,
            Some(_) => return Err("filters needs a table".into()),
            None => Table::new(),
        };
        let keys: Vec<_> = t
            .keys()
            .filter(|key| {
                valid(kind, key)
                    && !matches!(key.as_str(), "project" | "name" | "after" | "run")
                    && !(key.as_str() == "milestone"
                        && (t.contains_key("workflow")
                            || t["milestone"].is_table()
                            || t.get("issue").is_some_and(toml::Value::is_str)))
            })
            .cloned()
            .collect();
        for key in keys {
            if fields
                .insert(key.clone(), t.remove(&key).unwrap())
                .is_some()
            {
                return Err(format!("two filters for {key}"));
            }
        }
        let mut filters = BTreeMap::new();
        for (key, value) in fields {
            if !valid(kind, &key) {
                return Err(format!("on {on} has no field {key}"));
            }
            let accepted = patterns(&value).map_err(|e| format!("{key} {e}"))?;
            filters.insert(key, accepted);
        }
        Ok(Self { kind, filters })
    }

    /// Whether a positive pattern has the named group `name`.
    pub(super) fn captures(&self, name: &str) -> bool {
        self.filters
            .values()
            .flatten()
            .filter(|p| !p.veto)
            .any(|p| p.regex.capture_names().flatten().any(|n| n == name))
    }

    /// Whether a change it starts on has the field `name`.
    pub(super) fn carries(&self, name: &str) -> bool {
        valid(self.kind, name)
    }

    /// One filter on a change of `kind`, from text or a list of patterns.
    pub fn of(kind: Kind, key: &str, accepted: &[String]) -> Result<Self, String> {
        if !valid(kind, key) {
            return Err(format!("{} has no field {key}", kind.name()));
        }
        let list = accepted.iter().cloned().map(toml::Value::String).collect();
        let accepted = patterns(&toml::Value::Array(list)).map_err(|e| format!("{key} {e}"))?;
        Ok(Self {
            kind,
            filters: BTreeMap::from([(key.to_owned(), accepted)]),
        })
    }

    /// The filters as their files write them, in field order.
    pub fn filters(&self) -> impl Iterator<Item = (&str, Vec<&str>)> {
        self.filters.iter().map(|(key, patterns)| {
            let sources = patterns.iter().map(|p| p.source.as_str()).collect();
            (key.as_str(), sources)
        })
    }

    pub fn matches(&self, event: &Change) -> Option<Payload> {
        self.check(event).ok()
    }

    /// The payload of a change that starts this trigger, or why it does not.
    pub fn check(&self, event: &Change) -> Result<Payload, Mismatch> {
        if event.detail.kind() != self.kind {
            return Err(Mismatch::Kind(self.kind));
        }
        let fields = serde_json::to_value(event).unwrap_or_default();
        let mut captures = BTreeMap::new();
        for (key, patterns) in &self.filters {
            let mut seen = None;
            let mut positive = !patterns.iter().any(|p| !p.veto);
            for value in fields.get(key).into_iter().flat_map(|v| match v {
                serde_json::Value::Array(a) => a.as_slice(),
                serde_json::Value::Null => &[],
                v => std::slice::from_ref(v),
            }) {
                let scalar;
                let text = match value.as_str() {
                    Some(s) => s,
                    None => {
                        scalar = value.to_string();
                        &scalar
                    }
                };
                for pattern in patterns {
                    if pattern.veto {
                        if pattern.regex.is_match(text) {
                            return Err(Mismatch::Excluded {
                                field: key.clone(),
                                value: text.to_owned(),
                            });
                        }
                    } else if !positive && let Some(found) = pattern.regex.captures(text) {
                        positive = true;
                        for name in pattern.regex.capture_names().flatten() {
                            if let Some(m) = found.name(name) {
                                captures
                                    .entry(name.to_owned())
                                    .or_insert_with(|| m.as_str().to_owned());
                            }
                        }
                    }
                }
                if !positive {
                    seen = Some(text.to_owned());
                }
            }
            if !positive {
                return Err(match seen {
                    Some(value) => Mismatch::Other {
                        field: key.clone(),
                        value,
                    },
                    None => Mismatch::Missing(key.clone()),
                });
            }
        }
        Ok(Payload {
            event: event.clone(),
            captures,
        })
    }
}
