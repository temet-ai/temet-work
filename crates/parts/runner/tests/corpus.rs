//! The config half of a corpus manifest, read by the program in
//! `runner::corpus` with a real `sh` against a fixture tree in a temporary
//! folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use runner::Runners;
use runner::corpus::{self, Found};
use temet_work_core::corpus::{Dir, Rule, Side, Subject, hash_of, matches};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{AgentId, MachineId, ProjectId};
use temet_work_core::records::{TEXT_BYTES, key_of};
use temet_work_core::world::LOCAL;
use temet_work_core::{Effect, Event, Outcome, World};

mod local;

use local::{Local, Scratch, part};

/// A folder of the test's own, removed when the test ends.
struct Tree {
    root: PathBuf,
    _scratch: Scratch,
}

impl Tree {
    fn new(case: &str) -> Self {
        let scratch = Scratch::new("corpus", case);
        Self {
            root: scratch.0.clone(),
            _scratch: scratch,
        }
    }

    /// The config folder, `ankh-config`, under the test's folder.
    fn config(&self) -> PathBuf {
        self.root.join("ankh-config")
    }

    /// The config folder as the script is given it.
    fn dir(&self) -> Dir {
        Dir::Path(self.config().display().to_string())
    }

    /// Writes `bytes` at `path` under the config folder.
    fn put(&self, path: &str, bytes: &[u8]) {
        local::put(&self.config(), path, bytes);
    }
}

/// What the runtime of these tests loads from its config folder.
fn rules() -> Vec<Rule> {
    vec![
        Rule::at("", "CLAUDE.md"),
        Rule::below("rules", "*.md"),
        Rule::below("skills", "SKILL.md"),
        Rule::at("projects/-srv-ankh-f1/memory", "*.md"),
    ]
}

/// Runs `script` with `sh` where `path` is on PATH and `home` is HOME; its
/// standard output.
fn sh(script: &str, path: &str, home: &Path) -> Vec<u8> {
    let sh = on_path("sh", &system_path()).expect("sh");
    let out = Command::new(sh)
        .arg("-c")
        .arg(script)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .output()
        .expect("sh runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// The system's PATH, for a script that needs every tool.
fn system_path() -> String {
    std::env::var("PATH").expect("PATH")
}

/// Where `tool` is, on the `:`-separated `path`.
fn on_path(tool: &str, path: &str) -> Option<PathBuf> {
    path.split(':')
        .map(|d| Path::new(d).join(tool))
        .find(|p| p.is_file())
}

/// Runs the script for `dir` and `rules` with every tool, and reads it.
fn listed(dir: &Dir, rules: &[Rule], home: &Path) -> Result<Vec<Found>, String> {
    corpus::parse(&sh(&corpus::script(dir, rules), &system_path(), home))
}

fn paths(found: &[Found]) -> BTreeSet<String> {
    found.iter().map(|f| f.path.clone()).collect()
}

#[test]
fn the_script_lists_the_files_the_rules_decide_with_their_hash_size_and_whole_path() {
    let paths_in_tree = [
        "CLAUDE.md",
        "sub/CLAUDE.md",
        "history.jsonl",
        "rules/style.md",
        "rules/notes.txt",
        "rules/deep/er/x.md",
        "rules/deep/er/x.txt",
        "rulesx/a.md",
        "skills/SKILL.md",
        "skills/dig/SKILL.md",
        "skills/dig/other.md",
        "projects/-srv-ankh-f1/memory/MEMORY.md",
        "projects/-srv-ankh-f1/memory/sub/deep.md",
        "projects/-srv-ankh-f1/memory/notes.txt",
        "projects/-srv-ankh-f1/other/MEMORY.md",
        "projects/-srv-ankh-f2/memory/MEMORY.md",
    ];
    let t = Tree::new("same-rules");
    for p in paths_in_tree {
        t.put(p, format!("{p}: Sam Vimes walks the Watch\n").as_bytes());
    }
    let rules = rules();
    let expected: BTreeSet<String> = paths_in_tree
        .iter()
        .filter(|p| matches(&rules, p))
        .map(|p| p.to_string())
        .collect();
    assert_eq!(
        expected,
        BTreeSet::from(
            [
                "CLAUDE.md",
                "rules/style.md",
                "rules/deep/er/x.md",
                "skills/SKILL.md",
                "skills/dig/SKILL.md",
                "projects/-srv-ankh-f1/memory/MEMORY.md",
            ]
            .map(String::from)
        )
    );
    let found = listed(&t.dir(), &rules, &t.root).expect("a listing");
    assert_eq!(
        paths(&found),
        expected,
        "the script and the code host's rules"
    );
    for f in &found {
        let want = format!("{}: Sam Vimes walks the Watch\n", f.path);
        assert_eq!(f.text.as_deref(), Some(want.as_bytes()), "{}", f.path);
    }

    let t = Tree::new("hash");
    let text = "Commander Vimes — 'the Watch' needs a new boot\n".as_bytes();
    t.put("CLAUDE.md", text);
    t.put("rules/the Watch's rules.md", b"one\n");
    let found = listed(&t.dir(), &rules, &t.root).expect("a listing");
    assert_eq!(
        found,
        vec![
            Found {
                path: "CLAUDE.md".into(),
                sha256: hash_of(text),
                size: text.len() as u64,
                text: Some(text.to_vec()),
            },
            Found {
                path: "rules/the Watch's rules.md".into(),
                sha256: hash_of(b"one\n"),
                size: 4,
                text: Some(b"one\n".to_vec()),
            },
        ]
    );
}

/// A tool in the repository that prints a path and fails.
const FAILS_AFTER_A_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/tools/fails-after-a-path"
);

/// A folder `bin` under the tree's folder with `tools` linked from the
/// system's PATH.
fn bin_of(t: &Tree, tools: &[&str]) -> PathBuf {
    let bin = t.root.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let path = system_path();
    for tool in tools {
        let real = on_path(tool, &path).unwrap_or_else(|| panic!("{tool} is on PATH"));
        std::os::unix::fs::symlink(real, bin.join(tool)).expect("link");
    }
    bin
}

#[test]
fn failed_listing_hashing_sizing_or_reading_never_reports_a_complete_corpus() {
    for (tool, why) in [
        ("find", "cannot list"),
        ("wc", "cannot size"),
        ("shasum", "cannot hash"),
        ("base64", "cannot read"),
    ] {
        let t = Tree::new(&format!("failed-{tool}"));
        t.put("CLAUDE.md", b"Sam Vimes walks the beat\n");
        let linked: Vec<&str> = ["find", "sort", "wc", "tr", "cut", "base64", "sha256sum"]
            .into_iter()
            .filter(|l| *l != tool && !(*l == "sha256sum" && tool == "shasum"))
            .collect();
        let bin = bin_of(&t, &linked);
        std::os::unix::fs::symlink(FAILS_AFTER_A_PATH, bin.join(tool)).expect("failing tool");
        let dir = t.dir();
        let out = sh(
            &corpus::script(&dir, &rules()),
            &bin.display().to_string(),
            &t.root,
        );
        let read = corpus::read(&dir, "", Ok(&String::from_utf8_lossy(&out)), TEXT_BYTES);
        assert!(read.half.files.is_empty(), "{tool}: partial files escaped");
        assert!(read.texts.is_empty(), "{tool}: partial texts escaped");
        assert!(read.half.why.expect("the failure is visible").contains(why));
    }
}

#[test]
fn without_sha256sum_the_script_hashes_with_shasum_and_without_either_lists_nothing() {
    for with_shasum in [true, false] {
        let case = if with_shasum { "shasum" } else { "no-sum" };
        let t = Tree::new(case);
        t.put("CLAUDE.md", b"The Librarian says ook\n");
        let bin = bin_of(&t, &["find", "sort", "wc", "tr", "cut", "base64"]);
        let log = t.root.join("shasum-args");
        if with_shasum {
            let real = on_path("sha256sum", &system_path()).expect("sha256sum is on PATH");
            let shim = format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\nexec '{}'\n",
                log.display(),
                real.display()
            );
            std::fs::write(bin.join("shasum"), shim).expect("shim");
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(bin.join("shasum"), std::fs::Permissions::from_mode(0o755))
                .expect("mode");
        }
        let bin = bin.to_str().expect("utf-8");
        assert!(on_path("sha256sum", bin).is_none(), "{case}");
        let dir = t.dir();
        let out = sh(&corpus::script(&dir, &rules()), bin, &t.root);
        if with_shasum {
            let found = corpus::parse(&out).expect("a listing");
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].sha256, hash_of(b"The Librarian says ook\n"));
            assert_eq!(
                found[0].text.as_deref(),
                Some(&b"The Librarian says ook\n"[..])
            );
            assert_eq!(std::fs::read_to_string(&log).expect("log"), "-a 256\n");
        } else {
            let why = corpus::parse(&out).expect_err("no listing");
            assert!(why.contains("sha256sum"), "{why}");
            let read = corpus::read(&dir, "", Ok(&String::from_utf8_lossy(&out)), TEXT_BYTES);
            assert!(read.half.files.is_empty());
            assert!(read.half.why.expect("a reason").contains("sha256sum"));
        }
    }
}

#[test]
fn a_file_not_utf_8_over_the_limit_or_not_matching_its_hash_is_listed_and_not_kept() {
    let t = Tree::new("unkept");
    t.put("CLAUDE.md", b"Ook\n");
    t.put("rules/a-bin.md", &[0xff, 0xfe, 0x00, b'x']);
    t.put("rules/b-big.md", b"The Patrician sees all of it, always");
    t.put("rules/c-empty.md", b"");
    let dir = t.dir();
    let out = sh(
        &corpus::script_limited(&dir, &rules(), 10),
        &system_path(),
        &t.root,
    );
    let big = b"The Patrician sees all of it, always";
    let bin = [0xff, 0xfe, 0x00, b'x'];
    let found = corpus::parse(&out).expect("a listing");
    assert_eq!(
        found.iter().map(|f| f.text.is_some()).collect::<Vec<_>>(),
        [true, true, false, true]
    );
    let read = corpus::read(&dir, "", Ok(&String::from_utf8_lossy(&out)), 10);
    let files: Vec<_> = read
        .half
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.clone(), f.size, f.kept))
        .collect();
    assert_eq!(
        files,
        [
            ("CLAUDE.md", hash_of(b"Ook\n"), 4, true),
            ("rules/a-bin.md", hash_of(&bin), 4, false),
            ("rules/b-big.md", hash_of(big), big.len() as u64, false),
            ("rules/c-empty.md", hash_of(b""), 0, true),
        ]
    );
    assert_eq!(read.half.from, dir.to_string());
    assert_eq!(read.half.why, None);
    assert_eq!(
        read.texts.keys().map(String::as_str).collect::<Vec<_>>(),
        ["CLAUDE.md", "rules/c-empty.md"]
    );

    let good = hash_of(b"abc");
    let wrong = hash_of(b"abd");
    let out = format!(
        "F {good} 3 a.md\nT YWJj\nF {wrong} 3 b.md\nT YWJj\nF {good} 4 c.md\nT YWJj\nend\n"
    );
    let found = corpus::parse(out.as_bytes()).expect("a listing");
    assert_eq!(
        found
            .iter()
            .map(|f| (f.path.as_str(), f.text.is_some()))
            .collect::<Vec<_>>(),
        [("a.md", true), ("b.md", false), ("c.md", false)],
        "bytes that do not hash to the listed hash"
    );
    let read = corpus::read(&Dir::Home(".claude".into()), "", Ok(&out), TEXT_BYTES);
    assert_eq!(
        read.half.files.iter().map(|f| f.kept).collect::<Vec<_>>(),
        [true, false, false]
    );
}

#[test]
fn a_missing_folder_a_failed_read_and_a_listing_that_ends_early_keep_their_reason() {
    let t = Tree::new("why");
    let missing = Dir::Path(t.root.join("nowhere").display().to_string());
    let out = sh(&corpus::script(&missing, &rules()), &system_path(), &t.root);
    assert_eq!(out, b"gone\n");
    let read = corpus::read(
        &missing,
        " on mac",
        Ok(&String::from_utf8_lossy(&out)),
        TEXT_BYTES,
    );
    assert!(read.half.files.is_empty());
    assert_eq!(
        read.half.why,
        Some(format!("{missing} on mac is not there"))
    );
    assert_eq!(read.half.from, missing.to_string());

    t.put("CLAUDE.md", b"Ook\n");
    let home = t.root.clone();
    let there = Dir::Home("ankh-config".into());
    assert_eq!(
        paths(&listed(&there, &rules(), &home).expect("a listing")),
        BTreeSet::from(["CLAUDE.md".to_string()])
    );
    assert_eq!(
        listed(&Dir::Home("nowhere".into()), &rules(), &home),
        Err("gone".into())
    );

    for (result, said) in [
        (
            Err("sh exited Some(127): not found".to_string()),
            "sh exited",
        ),
        (
            Ok(String::from("Welcome to Ankh-Morpork\n")),
            "not a listing",
        ),
        (Ok(String::from("F 1 1 a\n")), "not a SHA-256"),
        (Ok(String::from("")), "printed nothing"),
        (
            Ok(format!("F {} 1 a.md\nT YQ==\n", hash_of(b"a"))),
            "ended early",
        ),
    ] {
        let read = corpus::read(
            &there,
            "",
            result.as_deref().map_err(Clone::clone),
            TEXT_BYTES,
        );
        assert!(read.half.files.is_empty());
        let why = read.half.why.expect("a reason");
        assert!(why.starts_with("cannot read ~/ankh-config: "), "{why}");
        assert!(why.contains(said), "{why}");
    }
}

fn subject() -> Subject {
    Subject::Agent {
        agent: AgentId::new("author-1"),
    }
}

fn project() -> ProjectId {
    ProjectId::new("watch")
}

fn read_config(dir: Dir, machine: &str) -> Effect {
    Effect::ReadConfig {
        subject: subject(),
        project: project(),
        machine: MachineId::new(machine),
        dir,
        rules: rules(),
    }
}

/// The two parts of a finished read: its one event's half and its texts to keep.
fn finished(outcome: Outcome) -> (temet_work_core::corpus::Half, Vec<(String, String)>) {
    let Outcome::Done { events, effects } = outcome else {
        panic!("not done: {outcome:?}");
    };
    let [
        Event::CorpusRead {
            subject: s,
            side,
            half,
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!((s, side), (&subject(), &Side::Config));
    let kept = match effects.as_slice() {
        [] => Vec::new(),
        [Effect::KeepTexts { project: p, texts }] => {
            assert_eq!(p, &project());
            texts.0.clone()
        }
        other => panic!("{other:?}"),
    };
    (half.clone(), kept)
}

#[test]
fn the_part_reads_a_config_folder_sends_only_unmarked_texts_and_says_why_it_cannot() {
    let t = Tree::new("part");
    let (a, b) = ("Ook\n", "The Librarian, once more\n");
    t.put("CLAUDE.md", a.as_bytes());
    t.put("rules/one.md", a.as_bytes());
    t.put("rules/two.md", b.as_bytes());
    t.put("rules/bin.md", &[0xff, 0x00]);
    let mut part = part(Local::new(&t.root));
    let mut world = World::default();
    let effect = read_config(Dir::Home("ankh-config".into()), LOCAL);

    let outcome = carry_out_here(&mut part, &effect, &world, 0);
    assert!(!format!("{outcome:?}").contains("Librarian"));
    let (half, kept) = finished(outcome);
    assert_eq!(half.from, "~/ankh-config");
    assert_eq!(half.why, None);
    assert_eq!(
        half.files
            .iter()
            .map(|f| (f.path.as_str(), f.kept))
            .collect::<Vec<_>>(),
        [
            ("CLAUDE.md", true),
            ("rules/bin.md", false),
            ("rules/one.md", true),
            ("rules/two.md", true)
        ]
    );
    assert_eq!(
        kept,
        vec![
            (key_of(&hash_of(a.as_bytes())), a.to_string()),
            (key_of(&hash_of(b.as_bytes())), b.to_string()),
        ]
    );

    world.apply(&Event::TextKept {
        project: project(),
        key: key_of(&hash_of(a.as_bytes())),
        version: 1,
        at_ms: 0,
    });
    let (_, kept) = finished(carry_out_here(&mut part, &effect, &world, 1));
    assert_eq!(kept, vec![(key_of(&hash_of(b.as_bytes())), b.to_string())]);

    world.apply(&Event::TextKept {
        project: project(),
        key: key_of(&hash_of(b.as_bytes())),
        version: 1,
        at_ms: 1,
    });
    let outcome = carry_out_here(&mut part, &effect, &world, 2);
    let Outcome::Done { effects, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert!(effects.is_empty(), "{effects:?}");

    let world = World::default();
    let gone = read_config(
        Dir::Path(t.root.join("nowhere").display().to_string()),
        "mac",
    );
    let (half, kept) = finished(carry_out_here(&mut part, &gone, &world, 3));
    assert!(half.files.is_empty() && kept.is_empty());
    let why = half.why.expect("a reason");
    assert!(why.ends_with(" on mac is not there"), "{why}");

    let mut none = Runners::default();
    let (half, _) = finished(carry_out_here(&mut none, &gone, &world, 0));
    assert!(half.files.is_empty());
    assert!(half.why.is_some(), "no runner to read it");
}
