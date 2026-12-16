//! Reads a line from a daemon of another build: what this build knows of it, the kinds it left
//! out, and a [`Mismatch`] when a kind it knows has a shape it can't read.

use std::collections::BTreeSet;

use serde::de::{Deserialize, Deserializer, Visitor};
use serde_json::{Map, Value};
use temet_work_view::Reply;
use temet_work_view::follow::{Change, Item};
use temet_work_view::ids::IssueId;
use temet_work_view::model::IssueWorkflow;

/// What one reply line holds.
#[derive(Debug)]
pub(super) enum Line {
    /// A reply, and the kinds of item left out of it.
    Reply(Box<Reply>, BTreeSet<String>),
    /// A reply of this kind, which this build can't read.
    Other { kind: String, mismatch: Mismatch },
    /// Text that is no reply of any build, with the parser's message.
    Garbage(String),
}

/// The daemon's data has another shape than this build's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mismatch {
    /// Whether the data lacks what this build needs, as an older daemon's does.
    pub older: bool,
    /// The parser's message.
    pub why: String,
}

impl Mismatch {
    fn new(error: &serde_json::Error) -> Self {
        let why = error.to_string();
        Self {
            older: why.starts_with("missing field"),
            why,
        }
    }
}

/// Reads `text`. In `news`, changes that add to a board sent whole, an item of a known kind that
/// can't be read is left out too.
pub(super) fn line(text: &str, news: bool) -> Line {
    let error = match serde_json::from_str::<Reply>(text) {
        Ok(reply) => return Line::Reply(Box::new(reply), BTreeSet::new()),
        Err(error) => error,
    };
    let mut raw = serde_json::from_str::<Map<String, Value>>(text).unwrap_or_default();
    let Some(kind) = raw.get("reply").and_then(Value::as_str).map(String::from) else {
        return Line::Garbage(error.to_string());
    };
    let mut left_out = BTreeSet::new();
    if kind == "changed"
        && let Some(Value::Array(changes)) = raw.get_mut("changes")
    {
        changes.retain(|change| {
            let left = item_kind(change).filter(|kind| {
                !item_kinds().contains(kind)
                    || (news && serde_json::from_value::<Change>(change.clone()).is_err())
            });
            left_out.extend(left.map(String::from));
            left.is_none()
        });
    }
    let error = if left_out.is_empty() {
        error
    } else {
        match serde_json::from_value::<Reply>(Value::Object(raw)) {
            Ok(reply) => return Line::Reply(Box::new(reply), left_out),
            Err(error) => error,
        }
    };
    Line::Other {
        kind,
        mismatch: Mismatch::new(&error),
    }
}

/// The kind of item `change` puts or removes.
fn item_kind(change: &Value) -> Option<&str> {
    let change = change.as_object().filter(|c| c.len() == 1)?;
    match change.get("put").or_else(|| change.get("gone"))? {
        Value::String(kind) => Some(kind),
        Value::Object(item) if item.len() == 1 => item.keys().next().map(String::as_str),
        _ => None,
    }
}

/// The kinds of item this build has, as the wire names them.
fn item_kinds() -> &'static [&'static str] {
    match Item::deserialize(AskKinds) {
        Err(Kinds(kinds)) => kinds,
        Ok(_) => &[],
    }
}

/// A deserializer with no data, whose error is the variants of the enum it is asked for.
struct AskKinds;

#[derive(Debug)]
struct Kinds(&'static [&'static str]);

impl std::fmt::Display for Kinds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::error::Error for Kinds {}

impl serde::de::Error for Kinds {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self(&[])
    }
}

impl<'de> Deserializer<'de> for AskKinds {
    type Error = Kinds;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Kinds> {
        Err(Kinds(&[]))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        kinds: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Kinds> {
        Err(Kinds(kinds))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct identifier
        ignored_any
    }
}

/// Each workflow `reply`, read from `text`, holds, and whether it lost a field on the way.
pub(super) fn workflows(text: &str, reply: &Reply) -> Vec<(IssueId, bool)> {
    let held: Vec<&IssueWorkflow> = match reply {
        Reply::Workflow { workflows } => workflows.iter().collect(),
        Reply::Changed { changes, .. } => changes
            .iter()
            .filter_map(|change| match change {
                Change::Put(Item::Detail(detail)) => Some(&detail.editor.as_ref()?.workflow),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if held.is_empty() {
        return Vec::new();
    }
    let raw: Value = serde_json::from_str(text).unwrap_or_default();
    let sent: Vec<&Value> = match raw.get("workflows").or_else(|| raw.get("changes")) {
        Some(Value::Array(all)) => all
            .iter()
            .filter_map(|v| {
                if v.get("issue").is_some() {
                    Some(v)
                } else {
                    v.pointer("/put/detail/editor/workflow")
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    held.into_iter()
        .enumerate()
        .map(|(i, workflow)| {
            let kept = serde_json::to_value(workflow).unwrap_or_default();
            let lost = sent.get(i).is_none_or(|sent| loses(sent, &kept));
            (workflow.issue.clone(), lost)
        })
        .collect()
}

/// Whether `sent` holds a value that `kept` does not.
fn loses(sent: &Value, kept: &Value) -> bool {
    match (sent, kept) {
        (Value::Null, _) => false,
        (Value::Object(sent), Value::Object(kept)) => sent.iter().any(|(key, value)| {
            !value.is_null() && kept.get(key).is_none_or(|kept| loses(value, kept))
        }),
        (Value::Array(sent), Value::Array(kept)) => {
            sent.len() != kept.len() || sent.iter().zip(kept).any(|(s, k)| loses(s, k))
        }
        (sent, kept) => sent != kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What a line came to, in a word and what was left out.
    fn read(text: &str) -> (&'static str, Vec<String>) {
        match line(text, false) {
            Line::Reply(reply, left_out) => (
                match *reply {
                    Reply::Changed { ref changes, .. } if changes.len() == 1 => "one change",
                    Reply::Changed { .. } => "changes",
                    _ => "reply",
                },
                left_out.into_iter().collect(),
            ),
            Line::Other { kind, mismatch } => {
                (if mismatch.older { "older" } else { "newer" }, vec![kind])
            }
            Line::Garbage(_) => ("garbage", Vec::new()),
        }
    }

    #[test]
    fn an_unknown_kind_is_left_out_and_a_known_one_that_cannot_be_read_never_is() {
        let problems = r#"{"put":{"problems":{"tracker":"the clacks are down"}}}"#;
        let changed = |more: &str| {
            format!(r#"{{"reply":"changed","version":7,"changes":[{problems}{more}]}}"#)
        };
        for (name, text, want) in [
            ("known", changed(""), ("one change", vec![])),
            (
                "a new kind put",
                changed(r#",{"put":{"semaphore":{"tower":4}}}"#),
                ("one change", vec!["semaphore"]),
            ),
            (
                "new kinds gone, with and without an id",
                changed(r#",{"gone":{"semaphore":"tower-4"}},{"gone":"fog"}"#),
                ("one change", vec!["fog", "semaphore"]),
            ),
            (
                "a known kind in another shape",
                changed(r#",{"put":{"problems":["the clacks are down"]}}"#),
                ("newer", vec!["changed"]),
            ),
            (
                "a known kind without a field this build needs",
                changed(r#",{"put":{"daemon":{"held":false}}}"#),
                ("older", vec!["changed"]),
            ),
            (
                "another way to change",
                changed(r#",{"swap":{"problems":{}}}"#),
                ("newer", vec!["changed"]),
            ),
            (
                "a new kind beside a version this build can't read",
                changed(r#",{"put":{"fog":4}}"#).replace("7", "null"),
                ("newer", vec!["changed"]),
            ),
            (
                "a new kind and no version",
                changed(r#",{"put":{"fog":4}}"#).replace(r#""version":7,"#, ""),
                ("older", vec!["changed"]),
            ),
            (
                "a new reply",
                r#"{"reply":"shrug"}"#.into(),
                ("newer", vec!["shrug"]),
            ),
            ("no reply", r#"{"shrug":1}"#.into(), ("garbage", vec![])),
            ("no json", "shrug".into(), ("garbage", vec![])),
        ] {
            let (came_to, kinds) = read(&text);
            let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
            assert_eq!((came_to, kinds), want, "{name}");
        }
        let news = changed(r#",{"put":{"notice":{"id":4}}}"#);
        let Line::Reply(reply, left_out) = line(&news, true) else {
            panic!("news is read without its unreadable item")
        };
        assert!(matches!(*reply, Reply::Changed { changes, .. } if changes.len() == 1));
        assert_eq!(left_out, ["notice".to_string()].into());
        for kind in ["list", "notice", "detail"] {
            assert!(item_kinds().contains(&kind), "{kind} is known");
        }
    }

    #[test]
    fn a_workflow_that_loses_a_field_is_told_from_one_kept_whole() {
        let reply = |stage: &str| {
            format!(
                r#"{{"reply":"workflow","workflows":[{{"issue":{{"project":"watch","key":"14"}},"stages":[{stage}],"planned":false,"runs":true,"until":null,"at_ms":5}}]}}"#
            )
        };
        let whole = serde_json::to_string(
            &serde_json::from_str::<Reply>(&reply(r#"{"name":"patrol","agent":"author"}"#))
                .expect("a reply"),
        )
        .expect("json");
        let mut more: Value = serde_json::from_str(&whole).expect("json");
        more["workflows"][0]["lantern"] = json!("lit");
        for (name, text, lost) in [
            ("whole", whole.clone(), false),
            ("stages by name", reply(r#""patrol","parade""#), false),
            (
                "stages of an old form",
                reply(r#"{"name":"patrol","lantern":"lit"}"#),
                false,
            ),
            ("a field more", more.to_string(), true),
        ] {
            let Line::Reply(read, _) = line(&text, false) else {
                panic!("{name}: no reply")
            };
            assert_eq!(
                workflows(&text, &read),
                [(IssueId::new("watch", "14"), lost)],
                "{name}"
            );
        }
        assert!(loses(&json!({"a":[{"b":1}]}), &json!({"a":[{}]})));
        assert!(!loses(&json!({"a":null}), &json!({})));
    }
}
