//! What a pull request's change does to its tests, read from its unified diff
//! (`git diff -M`): the Rust and Python tests and test attributes it removes, the assertions it
//! removes in a test file or a removed test, and the skips it adds; a move counts as none.

use std::collections::BTreeSet;

use temet_work_world::ids::ProjectId;
use temet_work_world::tests_changed::{TestChange, TestChangeKind, cut_text, is_test_path};

/// One file's part of a unified diff.
#[derive(Default)]
struct FileDiff {
    /// Its path before the change; none for a file the change adds.
    old: Option<String>,
    /// Its path after the change; none for a file the change removes.
    new: Option<String>,
    /// Its hunk lines in order, each with its first character: `-`, `+` or ` `.
    /// A hunk's header is kept as `@`, so what follows it starts afresh.
    lines: Vec<(char, String)>,
}

impl FileDiff {
    /// The path the list names: the new one, or the old one for a file the
    /// change removes.
    fn path(&self) -> &str {
        self.new.as_deref().or(self.old.as_deref()).unwrap_or("")
    }

    /// Whether it is a Rust or a Python file, before or after the change.
    fn language(&self) -> Option<Language> {
        [self.new.as_deref(), self.old.as_deref()]
            .into_iter()
            .flatten()
            .find_map(|p| {
                if p.ends_with(".rs") {
                    Some(Language::Rust)
                } else if p.ends_with(".py") {
                    Some(Language::Python)
                } else {
                    None
                }
            })
    }

    /// Whether it is a test file, before or after the change.
    fn is_test_file(&self) -> bool {
        [self.new.as_deref(), self.old.as_deref()]
            .into_iter()
            .flatten()
            .any(is_test_path)
    }

    /// The lines it adds, or removes, each trimmed.
    fn trimmed(&self, sign: char) -> BTreeSet<&str> {
        self.lines
            .iter()
            .filter(|(s, _)| *s == sign)
            .map(|(_, l)| l.trim())
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Python,
}

/// The files of a unified diff, `.rs` and `.py` ones only.
fn files(diff: &str) -> Vec<FileDiff> {
    let mut out: Vec<FileDiff> = Vec::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            in_hunk = false;
            let (old, new) = rest.split_once(" b/").unwrap_or((rest, rest));
            out.push(FileDiff {
                old: Some(old.trim_start_matches("a/").to_string()),
                new: Some(new.to_string()),
                ..FileDiff::default()
            });
            continue;
        }
        let Some(file) = out.last_mut() else {
            continue;
        };
        if !in_hunk {
            if let Some(p) = line.strip_prefix("--- ") {
                file.old = path_of(p, "a/");
            } else if let Some(p) = line.strip_prefix("+++ ") {
                file.new = path_of(p, "b/");
            } else if let Some(p) = line.strip_prefix("rename from ") {
                file.old = Some(p.to_string());
            } else if let Some(p) = line.strip_prefix("rename to ") {
                file.new = Some(p.to_string());
            } else if line.starts_with("new file mode") {
                file.old = None;
            } else if line.starts_with("deleted file mode") {
                file.new = None;
            }
        }
        if line.starts_with("@@") {
            in_hunk = true;
            file.lines.push(('@', String::new()));
            continue;
        }
        if !in_hunk {
            continue;
        }
        let mut chars = line.chars();
        if let Some(sign @ ('-' | '+' | ' ')) = chars.next() {
            file.lines.push((sign, chars.as_str().to_string()));
        }
    }
    out.retain(|f| f.language().is_some());
    out
}

/// A path from a `---` or `+++` line: none for `/dev/null`.
fn path_of(text: &str, prefix: &str) -> Option<String> {
    let text = text.trim_end();
    (text != "/dev/null").then(|| text.strip_prefix(prefix).unwrap_or(text).to_string())
}

/// Whether `line`, trimmed, is a Rust attribute that marks a test:
/// `#[test]`, or one whose path ends `::test`, as `#[tokio::test(...)]`.
fn is_test_attribute(line: &str) -> bool {
    let Some(inner) = line.strip_prefix("#[") else {
        return false;
    };
    let path = inner.split(['(', ']']).next().unwrap_or("").trim();
    path == "test" || path.ends_with("::test")
}

/// Follows whether a test attribute stands over the next `fn`, given the next
/// line, trimmed: an attribute sets it, any other line but an attribute, a
/// comment or a blank one clears it.
fn follow_attribute(line: &str, attribute: &mut bool) {
    if is_test_attribute(line) {
        *attribute = true;
    } else if !(line.starts_with("#[") || line.starts_with("//") || line.is_empty()) {
        *attribute = false;
    }
}

/// The name of the function `line`, trimmed, declares in Rust:
/// `fn NAME`, with any of `pub`, `pub(crate)`, `async`, `const` or `unsafe` before it.
fn rust_fn(line: &str) -> Option<&str> {
    let mut rest = line;
    loop {
        if let Some(r) = rest.strip_prefix("fn ") {
            return name(r);
        }
        let word_end = rest.find(' ')?;
        let word = &rest[..word_end];
        if !(word == "pub"
            || word.starts_with("pub(")
            || matches!(word, "async" | "const" | "unsafe"))
        {
            return None;
        }
        rest = rest[word_end..].trim_start();
    }
}

/// The name of the test function `line`, trimmed, declares in Python:
/// `def test_NAME(` or `async def test_NAME(`.
fn python_test(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("async ").unwrap_or(line);
    let n = name(rest.strip_prefix("def ")?)?;
    n.starts_with("test").then_some(n)
}

/// The identifier `text` starts with.
fn name(text: &str) -> Option<&str> {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

/// Whether `line`, trimmed, is an assertion in `language`. `debug_assert!`
/// is never one.
fn is_assertion(line: &str, language: Language) -> bool {
    match language {
        Language::Rust => ["assert!(", "assert_eq!(", "assert_ne!(", "assert_matches!("]
            .iter()
            .any(|m| {
                line.match_indices(m).any(|(at, _)| {
                    !line[..at]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            }),
        Language::Python => {
            line.starts_with("assert ")
                || line.starts_with("assert(")
                || line.contains("self.assert")
        }
    }
}

/// Whether `line`, trimmed and added, skips a test: it starts `#[ignore`, `@pytest.mark.skip` or
/// `@unittest.skip`, or holds `pytest.skip(`.
fn is_skip(line: &str) -> bool {
    line.starts_with("#[ignore")
        || line.starts_with("@pytest.mark.skip")
        || line.starts_with("@unittest.skip")
        || line.contains("pytest.skip(")
}

/// The names of the tests a file of the diff adds: a removed test of one of
/// these names was moved, not removed.
fn added_tests(file: &FileDiff, language: Language) -> Vec<String> {
    let mut names = Vec::new();
    let mut attribute = false;
    for (sign, line) in &file.lines {
        if *sign == '-' {
            continue;
        }
        if *sign == '@' {
            attribute = false;
            continue;
        }
        let t = line.trim();
        match language {
            Language::Rust => {
                if let Some(n) = rust_fn(t)
                    && attribute
                    && *sign == '+'
                {
                    names.push(n.to_string());
                }
                follow_attribute(t, &mut attribute);
            }
            Language::Python => {
                if *sign == '+'
                    && let Some(n) = python_test(t)
                {
                    names.push(n.to_string());
                }
            }
        }
    }
    names
}

/// Where the walk of a file's old side is: outside any test the diff removes,
/// or inside the body of one that is removed or moved to a test of the same
/// name; only assertions inside a removed test are listed.
#[derive(Clone, Copy)]
enum Body {
    /// Not inside a removed or moved test.
    Outside,
    /// Inside a Rust test, which ends at a line `}` at this indentation;
    /// whether it was moved.
    Rust(usize, bool),
    /// Inside a Python test, whose lines are indented deeper than this;
    /// whether it was moved.
    Python(usize, bool),
}

/// The tests the change of `repo` in `diff` removes or skips, and the
/// assertions it removes, in the order the diff gives them.
pub fn test_changes(repo: &ProjectId, diff: &str) -> Vec<TestChange> {
    let files = files(diff);
    let added: BTreeSet<String> = files
        .iter()
        .flat_map(|f| added_tests(f, f.language().unwrap_or(Language::Rust)))
        .collect();
    let mut out = Vec::new();
    for file in &files {
        let Some(language) = file.language() else {
            continue;
        };
        let change = |kind, text: &str| TestChange {
            repo: repo.clone(),
            kind,
            path: file.path().to_string(),
            text: cut_text(text),
        };
        let test_file = file.is_test_file();
        let added_lines = file.trimmed('+');
        let removed_lines = file.trimmed('-');
        let mut attribute = false;
        let mut new_attribute = false;
        let mut body = Body::Outside;
        for (sign, line) in &file.lines {
            if *sign == '@' {
                attribute = false;
                new_attribute = false;
                body = Body::Outside;
                continue;
            }
            let was_new_attribute = new_attribute;
            if language == Language::Rust && *sign != '-' {
                follow_attribute(line.trim(), &mut new_attribute);
            }
            if *sign == '+' {
                let t = line.trim();
                if is_skip(t) && !removed_lines.contains(t) {
                    out.push(change(TestChangeKind::TestSkipped, t));
                }
                continue;
            }
            let removed = *sign == '-';
            let t = line.trim();
            let indent = line.len() - line.trim_start().len();
            match body {
                Body::Rust(at, _) if indent == at && t.starts_with('}') => {
                    body = Body::Outside;
                    continue;
                }
                Body::Python(at, _) if !t.is_empty() && indent <= at => body = Body::Outside,
                _ => {}
            }
            let (inside, moved) = match body {
                Body::Outside => (false, false),
                Body::Rust(_, moved) | Body::Python(_, moved) => (true, moved),
            };
            if removed && is_assertion(t, language) {
                if !moved && (test_file || inside) && !added_lines.contains(t) {
                    out.push(change(TestChangeKind::AssertionRemoved, t));
                }
                continue;
            }
            match language {
                Language::Rust => {
                    if let Some(n) = rust_fn(t) {
                        if attribute && removed && !inside {
                            let moved = added.contains(n);
                            if !moved {
                                out.push(change(TestChangeKind::TestRemoved, n));
                            }
                            if !t.ends_with('}') {
                                body = Body::Rust(indent, moved);
                            }
                        } else if attribute
                            && !removed
                            && !was_new_attribute
                            && !inside
                            && !added.contains(n)
                        {
                            out.push(change(TestChangeKind::TestRemoved, n));
                        }
                    }
                    follow_attribute(t, &mut attribute);
                }
                Language::Python => {
                    if removed
                        && !inside
                        && let Some(n) = python_test(t)
                    {
                        let moved = added.contains(n);
                        if !moved {
                            out.push(change(TestChangeKind::TestRemoved, n));
                        }
                        body = Body::Python(indent, moved);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "tests_diff_tests.rs"]
mod tests;
