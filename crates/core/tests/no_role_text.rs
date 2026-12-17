//! No role instruction is in the core's code: a stage's instructions come from the
//! project's stage file. The sentences listed here were taken out of the core's crates.

use std::path::Path;

const REMOVED: &[&str] = &[
    "not only the plan's checks",
    "even when the plan sanctions it",
    "the fix you have in mind",
    "confirm that the test or evidence named under",
    "A plan that leaves it out does not excuse it.",
    "The author shows that evidence and you judge it.",
    "Work your points through with the author before you block.",
    "judge the new head then, never waiting for a new round.",
    "Block only with the points still open after the author has answered each one",
    "Ask the one who knows instead of guessing",
    "Answer a question from another agent of this issue before you go on with your own work.",
    "Offer what helps, such as the fix a reviewer has in mind",
    "tell it before it asks: what you changed, by file and function",
    "ask it before you take a default.",
    "A decision may not depart from a point the issue states",
    "Where a point cannot be met, say so in the pull request.",
    "Review the whole change again, not only the new commits.",
    "The issue's text may have changed since the last round, so read it again.",
    "Read the whole change, not only the last commit",
    "one the change does not meet is a point to block on",
    "never raise them ahead of time",
    "Only where every check is mechanical, self-contained and unambiguous",
    "Where none does, take the default you would defend",
];

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read the folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The folder that holds the core's crates.
fn crates() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates")
}

/// Whether `file` is its crate's `src/fixture.rs` or in its `src/fixture/`.
fn is_fixture(file: &Path) -> bool {
    let inside = file.strip_prefix(crates()).expect("in a core crate");
    let mut parts = inside.components().skip(1).map(|c| c.as_os_str());
    parts.next().is_some_and(|src| src == "src")
        && match (parts.next(), parts.next()) {
            (Some(file), None) => file == "fixture.rs",
            (Some(folder), Some(_)) => folder == "fixture",
            (None, _) => false,
        }
}

/// Every `.rs` file in the `src` of each crate the root `Cargo.toml` lists as the core's.
fn core_files() -> Vec<std::path::PathBuf> {
    let top = crates().join("..");
    let text = std::fs::read_to_string(top.join("Cargo.toml")).expect("the root Cargo.toml");
    let manifest: toml::Table = text.parse().expect("the root Cargo.toml is TOML");
    let core = manifest["workspace"]["metadata"]["core"]
        .as_table()
        .expect("[workspace.metadata.core] is a table");
    let mut files = Vec::new();
    for name in core.keys() {
        let folder = name
            .strip_prefix("temet-work-")
            .expect("a core crate's name");
        let before = files.len();
        rust_files(&crates().join(folder).join("src"), &mut files);
        assert!(files.len() > before, "{name} has sources");
    }
    assert!(files.len() > 10, "{files:?}");
    files
}

#[test]
fn no_removed_role_sentence_is_in_the_cores_code() {
    for file in core_files() {
        let text = std::fs::read_to_string(&file).expect("read a source file");
        let flat = text
            .lines()
            .map(|l| l.trim().trim_end_matches('\\').trim())
            .collect::<Vec<_>>()
            .join(" ");
        for sentence in REMOVED {
            assert!(
                !flat.contains(sentence),
                "{} still holds {sentence:?}",
                file.display()
            );
        }
    }
}

#[test]
fn no_issue_format_headings_are_in_the_cores_code() {
    for (file, fixture) in [
        ("world/src/fixture.rs", true),
        ("world/src/fixture/flow.rs", true),
        ("world/src/fixture/flow/stages.rs", true),
        ("world/src/fixtures.rs", false),
        ("world/src/fixture_flow.rs", false),
        ("world/src/fixtures/flow.rs", false),
        ("world/src/flow/fixture.rs", false),
        ("world/src/flow/fixture/stages.rs", false),
        ("src/fixture/lib.rs", false),
    ] {
        assert_eq!(is_fixture(&crates().join(file)), fixture, "{file}");
    }
    let headings = [
        "What it is for",
        "What changes",
        "Done when",
        "Out of scope",
    ];
    let types = ["fix", "feat", "perf", "refactor", "docs", "test", "chore"];
    for text in [
        temet_work_core::flow::DEFAULT_FLOW,
        include_str!("../../../.temet/flow.toml"),
    ] {
        let facts = temet_work_core::flow::parse(text).unwrap().facts;
        assert_eq!(facts.issue_sections, headings);
        assert_eq!(facts.issue_types, types);
        assert!(facts.filed_by);
    }
    let tests=regex::Regex::new(r"(?ms)^([ \t]*)#\[cfg\(test\)\]\s*(?:#\[[^\n]+\]\s*)*(?:pub(?:\(crate\))?\s+)?mod\s+\w+\s*\{").unwrap();
    let continuation = regex::Regex::new(r"\\\r?\n\s*").unwrap();
    for path in core_files() {
        if path.to_string_lossy().ends_with("_tests.rs") || is_fixture(&path) {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let mut rest = source.as_str();
        let mut code = String::new();
        while let Some(module) = tests.captures(rest) {
            let matched = module.get(0).unwrap();
            code.push_str(&rest[..matched.start()]);
            let end = format!("\n{}}}", &module[1]);
            rest = rest[matched.end()..]
                .split_once(&end)
                .expect("end of test module")
                .1;
        }
        code.push_str(rest);
        let code = code
            .lines()
            .filter(|l| !l.trim_start().starts_with("///") && !l.trim_start().starts_with("//!"))
            .collect::<Vec<_>>()
            .join("\n");
        let flat = continuation.replace_all(&code, "");
        for heading in headings {
            assert!(
                !flat.contains(heading),
                "{} still names {heading}",
                path.display()
            );
        }
    }
}
