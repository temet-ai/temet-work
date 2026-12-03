//! Each family's committed schema, `schema/<family>/v<major>.json`, is the one
//! its wire types make, and its wire names every trait method that crosses a
//! process boundary. After a change to a family's types, write the schema
//! again with
//!
//! ```sh
//! TEMET_WORK_WRITE_SCHEMA=1 cargo nextest run -p temet-work-conformance -E 'binary(schema)'
//! ```
//!
//! which writes it only when the family's version follows the rule in
//! `temet_work_conformance::schema` (`docs/extensions.md`, "The contracts").

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;
use temet_work_conformance::schema::{Change, compare, may_write, methods};

/// A family: its crate's name, its versions, the methods it keeps in
/// process, its schema, and the traits whose methods it carries.
struct Family {
    name: &'static str,
    major: u32,
    in_process: &'static [&'static str],
    schema: fn() -> Value,
    traits: &'static [&'static str],
}

fn families() -> [Family; 4] {
    [
        Family {
            name: ::tracker::wire::FAMILY,
            major: ::tracker::wire::MAJOR,
            in_process: ::tracker::wire::IN_PROCESS,
            schema: ::tracker::wire::schema,
            traits: &["Tracker"],
        },
        Family {
            name: ::codehost::wire::FAMILY,
            major: ::codehost::wire::MAJOR,
            in_process: ::codehost::wire::IN_PROCESS,
            schema: ::codehost::wire::schema,
            traits: &["CodeHost"],
        },
        Family {
            name: ::runner::wire::FAMILY,
            major: ::runner::wire::MAJOR,
            in_process: ::runner::wire::IN_PROCESS,
            schema: ::runner::wire::schema,
            traits: &["Runner", "Feed"],
        },
        Family {
            name: ::harness::wire::FAMILY,
            major: ::harness::wire::MAJOR,
            in_process: ::harness::wire::IN_PROCESS,
            schema: ::harness::wire::schema,
            traits: &["Harness"],
        },
    ]
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn folder(family: &str) -> PathBuf {
    root().join("schema").join(family)
}

/// The committed document of the highest major version, if there is one.
fn latest(family: &str) -> Option<Value> {
    let found = std::fs::read_dir(folder(family)).ok()?;
    let highest = found
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_prefix('v')?
                .strip_suffix(".json")?
                .parse::<u32>()
                .ok()
        })
        .max()?;
    read(&folder(family).join(format!("v{highest}.json")))
}

fn read(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(serde_json::from_str(&text).expect("a committed schema is JSON"))
}

#[test]
fn the_committed_schemas_are_current() {
    let write = std::env::var_os("TEMET_WORK_WRITE_SCHEMA").is_some_and(|v| !v.is_empty());
    let mut found = Vec::new();
    for family in families() {
        let made = (family.schema)();
        let path = folder(family.name).join(format!("v{}.json", family.major));
        if write {
            if let Err(why) = may_write(latest(family.name).as_ref(), &made) {
                found.push(why);
                continue;
            }
            std::fs::create_dir_all(folder(family.name)).expect("the schema folder");
            let text = serde_json::to_string_pretty(&made).expect("json") + "\n";
            std::fs::write(&path, text).expect("the schema is written");
            continue;
        }
        let rel = path
            .strip_prefix(root())
            .unwrap_or(&path)
            .display()
            .to_string();
        match read(&path) {
            None => found.push(format!("{rel} is not committed")),
            Some(committed) if committed == made => {}
            Some(committed) => found.push(match compare(&committed, &made) {
                Change::Major(reasons) => format!(
                    "{rel} is stale, and the change is major: {}",
                    reasons.join("; ")
                ),
                _ => format!("{rel} is stale, and the change is minor"),
            }),
        }
    }
    assert!(
        found.is_empty(),
        "{}\nWrite the schemas again with TEMET_WORK_WRITE_SCHEMA=1 cargo nextest run -p \
         temet-work-conformance -E 'binary(schema)'",
        found.join("\n")
    );
}

#[test]
fn a_changed_type_makes_the_committed_schema_stale() {
    let made = ::tracker::wire::schema();
    let mut changed = made.clone();
    let issue = &mut changed["$defs"]["TrackedIssue"];
    issue["properties"]
        .as_object_mut()
        .expect("TrackedIssue has properties")
        .remove("title")
        .expect("TrackedIssue has a title");
    issue["required"]
        .as_array_mut()
        .expect("TrackedIssue has required fields")
        .retain(|r| r != "title");
    assert_ne!(changed, made, "the committed copy no longer matches");
    match compare(&made, &changed) {
        Change::Major(reasons) => assert!(
            reasons.iter().any(|r| r.contains("title was removed")),
            "{reasons:?}"
        ),
        other => panic!("removing a field is major, not {other:?}"),
    }
    assert!(may_write(Some(&made), &changed).is_err());
}

/// The `fn` names inside `pub trait <name>` in `source`.
fn trait_methods(source: &str, name: &str) -> Vec<String> {
    let mut lines = source
        .lines()
        .skip_while(|l| !l.starts_with(&format!("pub trait {name}")));
    let mut found = Vec::new();
    lines.next();
    for line in lines.take_while(|l| *l != "}") {
        if let Some(rest) = line.trim_start().strip_prefix("fn ") {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            found.push(name);
        }
    }
    found
}

#[test]
fn every_trait_method_is_on_the_wire_or_in_process() {
    let mut found = Vec::new();
    for family in families() {
        let lib = root().join(format!("crates/parts/{}/src/lib.rs", family.name));
        let source = std::fs::read_to_string(&lib).expect("the family's lib.rs");
        let wire = methods(&(family.schema)(), "request");
        let mut declared = BTreeSet::new();
        for name in family.traits {
            let listed = trait_methods(&source, name);
            assert!(!listed.is_empty(), "{}: no pub trait {name}", family.name);
            declared.extend(listed);
        }
        for m in &declared {
            if !wire.contains(m) && !family.in_process.contains(&m.as_str()) {
                found.push(format!(
                    "{}: {m} is neither a Request nor in IN_PROCESS",
                    family.name
                ));
            }
        }
        for m in wire.iter().filter(|m| !declared.contains(*m)) {
            found.push(format!(
                "{}: the request {m} is no trait method",
                family.name
            ));
        }
        for m in family.in_process.iter().filter(|m| !declared.contains(**m)) {
            found.push(format!(
                "{}: IN_PROCESS names {m}, no trait method",
                family.name
            ));
        }
    }
    assert!(
        found.is_empty(),
        "a family's wire names each method of its traits, or keeps it in process \
         (<family>::wire::IN_PROCESS):\n{}",
        found.join("\n")
    );
}

#[test]
fn request_and_reply_name_the_same_methods() {
    for family in families() {
        let doc = (family.schema)();
        assert_eq!(
            methods(&doc, "request"),
            methods(&doc, "reply"),
            "{}",
            family.name
        );
        assert!(!methods(&doc, "request").is_empty(), "{}", family.name);
    }
}
