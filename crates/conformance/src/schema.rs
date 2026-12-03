//! Whether a change to a family's schema is major or minor, and whether a new
//! schema may be written over the committed one at the version it declares.
//!
//! A change is major when it removes or renames a method or a field, makes a
//! field required that was not, or changes a field's type (its JSON type, a
//! constant, or the values an enumeration allows). Adding a method or an
//! optional field, or a value to an enumeration, is minor, and so is any other
//! difference, such as a changed description. A type renamed with no change to
//! its fields is no change, because each `$ref` is followed to what it names.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// How a schema changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// It did not.
    Same,
    /// In a way an adapter of the old version still answers.
    Minor,
    /// In a way that breaks an adapter of the old version, for these reasons.
    Major(Vec<String>),
}

/// How `new` differs from `old`, two documents a family's `wire::schema()`
/// made.
pub fn compare(old: &Value, new: &Value) -> Change {
    if old == new {
        return Change::Same;
    }
    let mut walk = Walk {
        old,
        new,
        reasons: Vec::new(),
        seen: BTreeSet::new(),
    };
    for part in ["request", "reply", "error"] {
        walk.node(&old[part], &new[part], part);
    }
    if walk.reasons.is_empty() {
        Change::Minor
    } else {
        Change::Major(walk.reasons)
    }
}

/// The methods a document's `request` (or `reply`) names, by its tag.
pub fn methods(doc: &Value, part: &str) -> BTreeSet<String> {
    variants(doc, resolve(doc, &doc[part]))
        .into_keys()
        .filter(|k| !k.starts_with('#'))
        .collect()
}

/// A document's `"version"`, as (major, minor).
pub fn version(doc: &Value) -> Option<(u32, u32)> {
    let (major, minor) = doc["version"].as_str()?.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Whether `new` may be written in place of `old`, the latest committed
/// document of its family (none for the first): a major change needs a higher
/// major version, any other change a higher minor one or a higher major.
/// The error names what changed and what to raise.
pub fn may_write(old: Option<&Value>, new: &Value) -> Result<(), String> {
    let Some(old) = old else { return Ok(()) };
    let family = new["family"].as_str().unwrap_or("the family");
    let (Some(was), Some(is)) = (version(old), version(new)) else {
        return Err("a document names its version as MAJOR.MINOR".into());
    };
    match compare(old, new) {
        Change::Same => Ok(()),
        Change::Major(_) if is.0 > was.0 => Ok(()),
        Change::Major(reasons) => Err(format!(
            "{family}'s contract changed in a way that breaks an adapter of version {}.{}: \
             {}. Raise {family}::wire::MAJOR to {}, which writes a new file beside the old one",
            was.0,
            was.1,
            reasons.join("; "),
            was.0 + 1
        )),
        Change::Minor if is.0 > was.0 || (is.0 == was.0 && is.1 > was.1) => Ok(()),
        Change::Minor => Err(format!(
            "{family}'s contract changed in a way an adapter of version {}.{} still answers. \
             Raise {family}::wire::MINOR to {}",
            was.0,
            was.1,
            was.1 + 1
        )),
    }
}

/// `node`, with a `$ref` into the document's `$defs` followed.
fn resolve<'a>(doc: &'a Value, node: &'a Value) -> &'a Value {
    let mut node = node;
    // A definition names another at most a few times; the bound stops a loop.
    for _ in 0..8 {
        let Some(name) = node["$ref"]
            .as_str()
            .and_then(|r| r.strip_prefix("#/$defs/"))
        else {
            break;
        };
        node = &doc["$defs"][name];
    }
    node
}

/// The alternatives of a `oneOf` or `anyOf`, by what tells each apart: the
/// constant of its tag property (a method), its one required property (an
/// externally tagged variant), its constant, or else its place.
fn variants<'a>(doc: &'a Value, node: &'a Value) -> BTreeMap<String, &'a Value> {
    let list = node["oneOf"]
        .as_array()
        .or_else(|| node["anyOf"].as_array());
    let mut found = BTreeMap::new();
    for (i, v) in list.into_iter().flatten().enumerate() {
        let v = resolve(doc, v);
        found.insert(key(v).unwrap_or_else(|| format!("#{i}")), v);
    }
    found
}

fn key(v: &Value) -> Option<String> {
    if let Some(c) = v["const"].as_str() {
        return Some(c.to_string());
    }
    if let Some(props) = v["properties"].as_object() {
        if let Some(c) = props.values().find_map(|p| p["const"].as_str()) {
            return Some(c.to_string());
        }
        if let Some([one]) = v["required"].as_array().map(Vec::as_slice) {
            return one.as_str().map(String::from);
        }
    }
    if v["enum"].is_array() {
        return Some("enum".into());
    }
    v["type"].as_str().map(String::from)
}

struct Walk<'a> {
    old: &'a Value,
    new: &'a Value,
    reasons: Vec<String>,
    /// The definitions compared so far, as (old, new), so a type that holds
    /// itself is walked once.
    seen: BTreeSet<(String, String)>,
}

impl<'a> Walk<'a> {
    fn node(&mut self, old: &'a Value, new: &'a Value, at: &str) {
        if let (Some(o), Some(n)) = (old["$ref"].as_str(), new["$ref"].as_str())
            && !self.seen.insert((o.to_string(), n.to_string()))
        {
            return;
        }
        // Two nodes that read the same can still name definitions that differ,
        // so each is walked to its end.
        let (old, new) = (resolve(self.old, old), resolve(self.new, new));
        for word in ["type", "format", "const"] {
            if old.get(word) != new.get(word) {
                self.reasons.push(format!(
                    "{at}: its {word} changed from {} to {}",
                    old.get(word).unwrap_or(&Value::Null),
                    new.get(word).unwrap_or(&Value::Null)
                ));
            }
        }
        if let (Some(o), Some(n)) = (old["enum"].as_array(), new["enum"].as_array()) {
            for gone in o.iter().filter(|v| !n.contains(v)) {
                self.reasons
                    .push(format!("{at}: the value {gone} was removed"));
            }
        }
        self.properties(old, new, at);
        // A tuple, such as an environment variable's (name, value): each
        // place in turn, and a changed length is a changed type.
        if let (Some(o), Some(n)) = (old["prefixItems"].as_array(), new["prefixItems"].as_array()) {
            if o.len() != n.len() {
                self.reasons.push(format!(
                    "{at}: a tuple of {} became a tuple of {}",
                    o.len(),
                    n.len()
                ));
            }
            for (i, (o, n)) in o.iter().zip(n).enumerate() {
                self.node(o, n, &format!("{at}.{i}"));
            }
        }
        if old.get("items").is_some() && new.get("items").is_some() {
            self.node(&old["items"], &new["items"], &format!("{at}[]"));
        }
        if old["additionalProperties"].is_object() && new["additionalProperties"].is_object() {
            self.node(
                &old["additionalProperties"],
                &new["additionalProperties"],
                &format!("{at}{{}}"),
            );
        }
        let (was, is) = (variants(self.old, old), variants(self.new, new));
        for (name, o) in &was {
            match is.get(name) {
                Some(n) => self.node(o, n, &format!("{at}.{name}")),
                None => self.reasons.push(format!("{at}.{name} was removed")),
            }
        }
    }

    fn properties(&mut self, old: &'a Value, new: &'a Value, at: &str) {
        let required = |v: &Value| -> BTreeSet<String> {
            v["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r.as_str().map(String::from))
                .collect()
        };
        let (was_required, is_required) = (required(old), required(new));
        let was = old["properties"].as_object();
        let is = new["properties"].as_object();
        for (name, o) in was.into_iter().flatten() {
            let path = format!("{at}.{name}");
            match is.and_then(|is| is.get(name)) {
                None => self.reasons.push(format!("{path} was removed")),
                Some(n) => {
                    if is_required.contains(name) && !was_required.contains(name) {
                        self.reasons.push(format!("{path} was made required"));
                    }
                    self.node(o, n, &path);
                }
            }
        }
        let added = is
            .into_iter()
            .flat_map(|is| is.keys())
            .filter(|n| !was.is_some_and(|was| was.contains_key(*n)));
        for name in added {
            if is_required.contains(name) {
                self.reasons
                    .push(format!("{at}.{name} was added, and is required"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A document of one method, `strike`, whose params are `params`.
    fn doc(version: &str, params: Value, defs: Value) -> Value {
        json!({
            "family": "clock",
            "version": version,
            "request": { "$ref": "#/$defs/Request" },
            "reply": { "type": "null" },
            "error": { "type": "string" },
            "$defs": {
                "Request": {
                    "oneOf": [{
                        "type": "object",
                        "properties": {
                            "method": { "type": "string", "const": "strike" },
                            "params": params
                        },
                        "required": ["method", "params"]
                    }]
                }
            }
        })
        .as_object()
        .cloned()
        .map(|mut d| {
            if let Some(extra) = defs.as_object() {
                for (k, v) in extra {
                    d["$defs"][k] = v.clone();
                }
            }
            Value::Object(d)
        })
        .expect("an object")
    }

    fn hours(props: Value, required: &[&str]) -> Value {
        json!({ "type": "object", "properties": props, "required": required })
    }

    fn base() -> Value {
        doc(
            "1.0",
            hours(
                json!({ "hour": { "type": "integer" }, "bell": { "type": "string" } }),
                &["hour"],
            ),
            json!({}),
        )
    }

    fn major(change: Change, naming: &str) {
        match change {
            Change::Major(reasons) => assert!(
                reasons.iter().any(|r| r.contains(naming)),
                "no reason names {naming}: {reasons:?}"
            ),
            other => panic!("{other:?} is not major"),
        }
    }

    #[test]
    fn the_same_document_is_no_change() {
        assert_eq!(compare(&base(), &base()), Change::Same);
    }

    #[test]
    fn a_removed_field_is_major() {
        let new = doc(
            "1.0",
            hours(json!({ "hour": { "type": "integer" } }), &["hour"]),
            json!({}),
        );
        major(compare(&base(), &new), "strike.params.bell was removed");
    }

    #[test]
    fn a_renamed_field_is_major() {
        let new = doc(
            "1.0",
            hours(
                json!({ "hour": { "type": "integer" }, "chime": { "type": "string" } }),
                &["hour"],
            ),
            json!({}),
        );
        major(compare(&base(), &new), "bell was removed");
    }

    #[test]
    fn a_field_made_required_is_major() {
        let new = doc(
            "1.0",
            hours(
                json!({ "hour": { "type": "integer" }, "bell": { "type": "string" } }),
                &["hour", "bell"],
            ),
            json!({}),
        );
        major(compare(&base(), &new), "bell was made required");
    }

    #[test]
    fn a_field_whose_type_changed_is_major() {
        let new = doc(
            "1.0",
            hours(
                json!({ "hour": { "type": "string" }, "bell": { "type": "string" } }),
                &["hour"],
            ),
            json!({}),
        );
        major(compare(&base(), &new), "hour: its type changed");
    }

    #[test]
    fn a_removed_method_is_major_and_an_added_one_minor() {
        let mut more = base();
        let strike = more["$defs"]["Request"]["oneOf"][0].clone();
        let mut toll = strike.clone();
        toll["properties"]["method"]["const"] = "toll".into();
        more["$defs"]["Request"]["oneOf"] = json!([strike, toll]);
        assert_eq!(compare(&base(), &more), Change::Minor);
        major(compare(&more, &base()), "request.toll was removed");
    }

    #[test]
    fn a_renamed_method_is_major() {
        let mut renamed = base();
        renamed["$defs"]["Request"]["oneOf"][0]["properties"]["method"]["const"] = "chime".into();
        major(compare(&base(), &renamed), "request.strike was removed");
    }

    #[test]
    fn an_added_optional_field_is_minor_and_a_required_one_major() {
        let props = json!({
            "hour": { "type": "integer" },
            "bell": { "type": "string" },
            "minute": { "type": "integer" }
        });
        let optional = doc("1.0", hours(props.clone(), &["hour"]), json!({}));
        assert_eq!(compare(&base(), &optional), Change::Minor);
        let required = doc("1.0", hours(props, &["hour", "minute"]), json!({}));
        major(
            compare(&base(), &required),
            "minute was added, and is required",
        );
    }

    #[test]
    fn a_changed_description_is_minor() {
        let mut described = base();
        described["$defs"]["Request"]["description"] = "Strikes the hour.".into();
        assert_eq!(compare(&base(), &described), Change::Minor);
    }

    #[test]
    fn a_renamed_type_with_the_same_fields_is_no_major_change() {
        let by_name = doc(
            "1.0",
            json!({ "$ref": "#/$defs/Hours" }),
            json!({ "Hours": hours(
                json!({ "hour": { "type": "integer" }, "bell": { "type": "string" } }),
                &["hour"],
            ) }),
        );
        let mut renamed = by_name.clone();
        let hours = renamed["$defs"]["Hours"].take();
        renamed["$defs"]
            .as_object_mut()
            .expect("defs")
            .remove("Hours");
        renamed["$defs"]["Chimes"] = hours;
        renamed["$defs"]["Request"]["oneOf"][0]["properties"]["params"]["$ref"] =
            "#/$defs/Chimes".into();
        assert_eq!(compare(&by_name, &renamed), Change::Minor);
    }

    #[test]
    fn a_changed_number_format_is_major() {
        let with = |format: &str| {
            doc(
                "1.0",
                hours(
                    json!({ "hour": { "type": "integer", "format": format } }),
                    &["hour"],
                ),
                json!({}),
            )
        };
        major(
            compare(&with("uint64"), &with("uint32")),
            "hour: its format changed",
        );
    }

    #[test]
    fn a_changed_place_or_length_of_a_tuple_is_major() {
        let pair = |second: Value| {
            let items = json!({ "prefixItems": [{ "type": "string" }, second] });
            doc(
                "1.0",
                hours(
                    json!({ "env": { "type": "array", "items": items } }),
                    &["env"],
                ),
                json!({}),
            )
        };
        let names = pair(json!({ "type": "string" }));
        major(
            compare(&names, &pair(json!({ "type": "integer" }))),
            "env[].1: its type changed",
        );
        let mut longer = names.clone();
        let params = &mut longer["$defs"]["Request"]["oneOf"][0]["properties"]["params"];
        params["properties"]["env"]["items"]["prefixItems"]
            .as_array_mut()
            .expect("a tuple")
            .push(json!({ "type": "string" }));
        major(compare(&names, &longer), "a tuple of 2 became a tuple of 3");
    }

    #[test]
    fn a_removed_enumeration_value_is_major() {
        let with = |values: Value| doc("1.0", json!({ "enum": values }), json!({}));
        let (old, new) = (with(json!(["one", "two"])), with(json!(["one"])));
        major(compare(&old, &new), "the value \"two\" was removed");
        assert_eq!(compare(&new, &old), Change::Minor);
    }

    #[test]
    fn a_first_schema_is_written_at_any_version() {
        assert_eq!(may_write(None, &base()), Ok(()));
    }

    #[test]
    fn a_major_change_is_written_only_with_the_major_version_raised() {
        let mut new = doc(
            "1.0",
            hours(json!({ "hour": { "type": "integer" } }), &["hour"]),
            json!({}),
        );
        let refused = may_write(Some(&base()), &new).expect_err("refused");
        assert!(refused.contains("bell was removed"), "{refused}");
        assert!(
            refused.contains("Raise clock::wire::MAJOR to 2"),
            "{refused}"
        );
        new["version"] = "1.1".into();
        assert!(may_write(Some(&base()), &new).is_err(), "a minor raise");
        new["version"] = "2.0".into();
        assert_eq!(may_write(Some(&base()), &new), Ok(()));
    }

    #[test]
    fn a_minor_change_is_written_only_with_a_version_raised() {
        let mut new = base();
        new["$defs"]["Request"]["description"] = "Strikes the hour.".into();
        let refused = may_write(Some(&base()), &new).expect_err("refused");
        assert!(
            refused.contains("Raise clock::wire::MINOR to 1"),
            "{refused}"
        );
        new["version"] = "1.1".into();
        assert_eq!(may_write(Some(&base()), &new), Ok(()));
    }

    #[test]
    fn the_methods_are_read_from_their_tags() {
        assert_eq!(
            methods(&base(), "request"),
            BTreeSet::from(["strike".to_string()])
        );
    }
}
