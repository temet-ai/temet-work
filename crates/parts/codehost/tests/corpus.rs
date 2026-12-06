//! The work half of a corpus manifest through the code-host part: the
//! instruction files a commit holds, listed by path, hash and size, with each
//! text once, against a bare repository each test makes on disk as the code
//! host's origin.

use std::path::{Path, PathBuf};
use std::process::Command as Git;

use codehost::{CodeHosts, FakeCodeHost};
use temet_work_core::corpus::{CorpusFile, Half, Rule, Side, Subject, Texts, hash_of};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::records::key_of;
use temet_work_core::{Effect, Event, Outcome, World};

/// A test's own folder, removed when the test ends, on tmpfs where the machine
/// has it.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let shm = Path::new("/dev/shm");
    let dir = if shm.is_dir() {
        shm.join(format!("temet-work-corpus-{}-{name}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("corpus-{name}"))
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    Scratch(dir)
}

/// One file of a commit to make: its path, its git mode and its bytes.
type Blob<'a> = (&'a str, &'a str, &'a [u8]);

/// A bare repository the test writes commits into, with `git fast-import`.
struct Origin {
    bare: PathBuf,
}

impl Origin {
    fn new(dir: &Path) -> Self {
        let bare = dir.join("watch.git");
        std::fs::create_dir_all(&bare).expect("bare");
        let out = Git::new("git")
            .arg("-C")
            .arg(&bare)
            .args(["init", "--bare", "--quiet", "-b", "main"])
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git init");
        Self { bare }
    }

    /// Commits `files` on top of `from` (none for the first commit) onto main,
    /// and gives its id.
    fn commit(&self, from: Option<&str>, files: &[Blob<'_>], when: u64) -> String {
        let message = "A change";
        let mut stream = format!(
            "commit refs/heads/main\nmark :1\nauthor Sam Vimes <vimes@example.com> {when} +0000\n\
             committer Sam Vimes <vimes@example.com> {when} +0000\ndata {}\n{message}\n",
            message.len()
        )
        .into_bytes();
        if let Some(parent) = from {
            stream.extend_from_slice(format!("from {parent}\n").as_bytes());
        }
        for (path, mode, bytes) in files {
            stream.extend_from_slice(
                format!("M {mode} inline {path}\ndata {}\n", bytes.len()).as_bytes(),
            );
            stream.extend_from_slice(bytes);
            stream.push(b'\n');
        }
        stream.push(b'\n');
        let marks = self.bare.join(format!("marks-{when}"));
        let mut child = Git::new("git")
            .arg("-C")
            .arg(&self.bare)
            .args(["fast-import", "--quiet", "--force"])
            .arg(format!("--export-marks={}", marks.display()))
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("fast-import");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(&stream)
                .expect("stream");
        }
        assert!(child.wait().expect("waits").success(), "fast-import");
        let marked = std::fs::read_to_string(&marks).expect("marks");
        let _ = std::fs::remove_file(&marks);
        marked
            .lines()
            .find_map(|l| l.strip_prefix(":1 "))
            .expect("the commit's mark")
            .to_string()
    }
}

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn subject() -> Subject {
    Subject::Step {
        issue: IssueId::new("watch", "12"),
        step: 1,
    }
}

fn world() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w
}

/// The part with a fake code host whose repository clones from `origin`.
fn part(dir: &Path, origin: &Origin) -> CodeHosts {
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    part
}

/// What a runtime that loads Claude's instruction files takes.
fn rules() -> Vec<Rule> {
    vec![
        Rule::at("", "AGENTS.md"),
        Rule::at("", "CLAUDE.md"),
        Rule::below(".claude/rules", "*.md"),
        Rule::below(".claude/skills", "SKILL.md"),
        Rule::below(".claude/agents", "*.md"),
    ]
}

fn read_work(
    part: &mut CodeHosts,
    w: &World,
    commit: &str,
    rules: Vec<Rule>,
) -> (Half, Vec<Effect>) {
    let outcome = carry_out_here(
        part,
        &Effect::ReadWork {
            subject: subject(),
            project: watch(),
            commit: commit.into(),
            rules,
        },
        w,
        0,
    );
    let Outcome::Done { events, effects } = outcome else {
        panic!("the read is done: {outcome:?}");
    };
    let [
        Event::CorpusRead {
            subject: s,
            side,
            half,
        },
    ] = events.as_slice()
    else {
        panic!("one CorpusRead: {events:?}");
    };
    assert_eq!(s, &subject());
    assert_eq!(*side, Side::Work);
    (half.clone(), effects)
}

fn file(path: &str, bytes: &[u8], kept: bool) -> CorpusFile {
    CorpusFile {
        path: path.into(),
        sha256: hash_of(bytes),
        size: bytes.len() as u64,
        kept,
    }
}

const BOTH: &[u8] = b"Sam Vimes keeps the watch.\n";
const STYLE: &[u8] = b"Write plainly, as the Watch does.\n";
const DIG: &[u8] = b"Dig where the dwarves tell you.\n";

#[test]
fn a_commit_lists_the_files_the_rules_take_each_text_once() {
    let dir = scratch("lists");
    let origin = Origin::new(&dir.0);
    let id = origin.commit(
        None,
        &[
            ("AGENTS.md", "100644", BOTH),
            ("CLAUDE.md", "100644", BOTH),
            (".claude/rules/style.md", "100644", STYLE),
            // A link is no file the runtime's rules can read here.
            (".claude/rules/linked.md", "120000", b"style.md"),
            (".claude/skills/dig/SKILL.md", "100755", DIG),
            // Not an instruction file, nor under a rule's folder.
            ("README.md", "100644", b"The Night Watch\n"),
            ("src/AGENTS.md", "100644", b"Deeper than the rule goes\n"),
            (".claude/rules/notes.txt", "100644", b"Not markdown\n"),
        ],
        1_700_000_000,
    );
    let mut part = part(&dir.0, &origin);
    let (half, effects) = read_work(&mut part, &world(), &id, rules());
    assert_eq!(
        half,
        Half {
            from: format!("watch at {id}"),
            files: vec![
                file(".claude/rules/style.md", STYLE, true),
                file(".claude/skills/dig/SKILL.md", DIG, true),
                file("AGENTS.md", BOTH, true),
                file("CLAUDE.md", BOTH, true),
            ],
            why: None,
        }
    );
    // The two files that hold the same text send it once, by its key.
    assert_eq!(
        effects,
        vec![Effect::KeepTexts {
            project: watch(),
            texts: Texts(vec![
                (
                    key_of(&hash_of(STYLE)),
                    String::from_utf8(STYLE.into()).unwrap()
                ),
                (
                    key_of(&hash_of(DIG)),
                    String::from_utf8(DIG.into()).unwrap()
                ),
                (
                    key_of(&hash_of(BOTH)),
                    String::from_utf8(BOTH.into()).unwrap()
                ),
            ]),
        }]
    );
}

#[test]
fn a_hash_is_the_sha256_of_the_bytes() {
    let dir = scratch("sha");
    let origin = Origin::new(&dir.0);
    let id = origin.commit(None, &[("AGENTS.md", "100644", b"abc")], 1_700_000_000);
    let mut part = part(&dir.0, &origin);
    let (half, _) = read_work(&mut part, &world(), &id, rules());
    assert_eq!(half.files.len(), 1);
    assert_eq!(
        half.files[0].sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(half.files[0].size, 3);
}

#[test]
fn rules_that_match_nothing_list_nothing_and_send_no_text() {
    let dir = scratch("nothing");
    let origin = Origin::new(&dir.0);
    let id = origin.commit(
        None,
        &[
            ("README.md", "100644", b"The Night Watch\n"),
            ("src/lib.rs", "100644", b"pub fn rota() {}\n"),
        ],
        1_700_000_000,
    );
    let mut part = part(&dir.0, &origin);
    let (half, effects) = read_work(
        &mut part,
        &world(),
        &id,
        vec![
            Rule::below(".claude/rules", "*.md"),
            Rule::below(".claude/agents", "*.md"),
        ],
    );
    assert_eq!(
        half,
        Half {
            from: format!("watch at {id}"),
            files: vec![],
            why: None,
        }
    );
    assert_eq!(effects, vec![]);
}

#[test]
fn the_half_is_read_at_the_commit_given_not_at_the_head() {
    let dir = scratch("commit");
    let origin = Origin::new(&dir.0);
    let first = origin.commit(
        None,
        &[("AGENTS.md", "100644", b"Walk the streets.\n")],
        1_700_000_000,
    );
    let second = origin.commit(
        Some(&first),
        &[
            ("AGENTS.md", "100644", b"Ride the streets.\n"),
            ("CLAUDE.md", "100644", b"A new file.\n"),
        ],
        1_700_000_060,
    );
    let mut part = part(&dir.0, &origin);
    let w = world();
    let (earlier, _) = read_work(&mut part, &w, &first, rules());
    assert_eq!(
        earlier.files,
        vec![file("AGENTS.md", b"Walk the streets.\n", true)]
    );
    let (later, _) = read_work(&mut part, &w, &second, rules());
    assert_eq!(
        later.files,
        vec![
            file("AGENTS.md", b"Ride the streets.\n", true),
            file("CLAUDE.md", b"A new file.\n", true),
        ]
    );
}

#[test]
fn a_file_that_is_not_utf8_is_listed_with_its_hash_and_no_text() {
    let dir = scratch("binary");
    let origin = Origin::new(&dir.0);
    let bytes: &[u8] = &[0x47, 0x75, 0x61, 0x72, 0x64, 0xff, 0xfe, 0x00, 0x80];
    let id = origin.commit(
        None,
        &[
            ("AGENTS.md", "100644", bytes),
            ("CLAUDE.md", "100644", b"Plain.\n"),
        ],
        1_700_000_000,
    );
    let mut part = part(&dir.0, &origin);
    let (half, effects) = read_work(&mut part, &world(), &id, rules());
    assert_eq!(
        half.files,
        vec![
            file("AGENTS.md", bytes, false),
            file("CLAUDE.md", b"Plain.\n", true),
        ]
    );
    assert_eq!(
        effects,
        vec![Effect::KeepTexts {
            project: watch(),
            texts: Texts(vec![(key_of(&hash_of(b"Plain.\n")), "Plain.\n".into())]),
        }]
    );
}

#[test]
fn a_text_the_world_already_marks_is_not_sent_again() {
    let dir = scratch("marked");
    let origin = Origin::new(&dir.0);
    let id = origin.commit(
        None,
        &[
            ("AGENTS.md", "100644", BOTH),
            (".claude/rules/style.md", "100644", STYLE),
        ],
        1_700_000_000,
    );
    let mut part = part(&dir.0, &origin);
    let mut w = world();
    w.apply(&Event::TextKept {
        project: watch(),
        key: key_of(&hash_of(BOTH)),
        version: 1,
        at_ms: 5,
    });
    let (half, effects) = read_work(&mut part, &w, &id, rules());
    // Both files are listed; only the one the world holds no mark for is sent.
    assert_eq!(half.files.len(), 2);
    assert_eq!(
        effects,
        vec![Effect::KeepTexts {
            project: watch(),
            texts: Texts(vec![(
                key_of(&hash_of(STYLE)),
                String::from_utf8(STYLE.into()).unwrap()
            )]),
        }]
    );
    // With every text marked, no effect is sent.
    w.apply(&Event::TextKept {
        project: watch(),
        key: key_of(&hash_of(STYLE)),
        version: 1,
        at_ms: 6,
    });
    let (_, effects) = read_work(&mut part, &w, &id, rules());
    assert_eq!(effects, vec![]);
}

#[test]
fn an_unknown_commit_keeps_its_reason_and_lists_nothing() {
    let dir = scratch("unknown");
    let origin = Origin::new(&dir.0);
    origin.commit(None, &[("AGENTS.md", "100644", BOTH)], 1_700_000_000);
    let mut part = part(&dir.0, &origin);
    let (half, effects) = read_work(&mut part, &world(), "deadbeefdeadbeef", rules());
    assert_eq!(half.from, "watch at deadbeefdeadbeef");
    assert!(half.files.is_empty());
    let why = half.why.expect("a reason");
    assert!(why.contains("no commit deadbeefdeadbeef"), "{why}");
    assert_eq!(effects, vec![]);
}

#[test]
fn a_project_with_no_repository_is_not_this_parts_to_read() {
    let dir = scratch("elsewhere");
    let origin = Origin::new(&dir.0);
    let mut part = part(&dir.0, &origin);
    let outcome = carry_out_here(
        &mut part,
        &Effect::ReadWork {
            subject: subject(),
            project: ProjectId::new("guild"),
            commit: "deadbeef".into(),
            rules: rules(),
        },
        &world(),
        0,
    );
    assert_eq!(outcome, Outcome::NotMine);
}
