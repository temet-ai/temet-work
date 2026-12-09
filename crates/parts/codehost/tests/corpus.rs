//! The work half of a corpus manifest through the code-host part: the
//! instruction files a commit holds, by path, hash, size and text, read from one
//! bare repository the test makes on disk as the code host's origin.

mod common;

use std::collections::BTreeMap;

use codehost::{CodeHosts, FakeCodeHost};
use common::{Blob, Origin, Scratch, cases, scratch};
use temet_work_core::corpus::{CorpusFile, Half, Rule, Side, Subject, Texts, hash_of};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::records::key_of;
use temet_work_core::{Effect, Event, Outcome, World};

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
const BINARY: &[u8] = &[0x47, 0x75, 0x61, 0x72, 0x64, 0xff, 0xfe, 0x00, 0x80];

/// The origin with a commit for each case on a branch of its own, by the case's
/// name, with main at `second`, and the part with a fake code host whose repository
/// clones from it.
struct Corpus {
    _dir: Scratch,
    _origin: Origin,
    part: CodeHosts,
    ids: BTreeMap<&'static str, String>,
}

impl Corpus {
    fn new() -> Self {
        let dir = scratch("corpus");
        let origin = Origin::new(&dir, "watch");
        let commits: &[(&'static str, Option<&str>, &[Blob<'_>])] = &[
            (
                "lists",
                None,
                &[
                    ("AGENTS.md", "100644", BOTH),
                    ("CLAUDE.md", "100644", BOTH),
                    (".claude/rules/style.md", "100644", STYLE),
                    (".claude/rules/linked.md", "120000", b"style.md"),
                    (".claude/skills/dig/SKILL.md", "100755", DIG),
                    ("README.md", "100644", b"The Night Watch\n"),
                    ("src/AGENTS.md", "100644", b"Deeper than the rule goes\n"),
                    (".claude/rules/notes.txt", "100644", b"Not markdown\n"),
                ],
            ),
            ("sha", None, &[("AGENTS.md", "100644", b"abc")]),
            (
                "nothing",
                None,
                &[
                    ("README.md", "100644", b"The Night Watch\n"),
                    ("src/lib.rs", "100644", b"pub fn rota() {}\n"),
                ],
            ),
            (
                "first",
                None,
                &[("AGENTS.md", "100644", b"Walk the streets.\n")],
            ),
            (
                "second",
                Some(":4"),
                &[
                    ("AGENTS.md", "100644", b"Ride the streets.\n"),
                    ("CLAUDE.md", "100644", b"A new file.\n"),
                ],
            ),
            (
                "binary",
                None,
                &[
                    ("AGENTS.md", "100644", BINARY),
                    ("CLAUDE.md", "100644", b"Plain.\n"),
                ],
            ),
            (
                "marked",
                None,
                &[
                    ("AGENTS.md", "100644", BOTH),
                    (".claude/rules/style.md", "100644", STYLE),
                ],
            ),
        ];
        let refs: Vec<String> = commits
            .iter()
            .map(|(name, _, _)| match *name {
                "second" => "refs/heads/main".to_string(),
                name => format!("refs/heads/{name}"),
            })
            .collect();
        let made = origin.import_blobs(
            &commits
                .iter()
                .zip(&refs)
                .map(|((_, from, files), to)| (*from, *files, "A change", to.as_str()))
                .collect::<Vec<_>>(),
        );
        let ids = commits.iter().map(|(name, _, _)| *name).zip(made).collect();
        let mut host = FakeCodeHost::default();
        host.clones.insert(
            "ankh-morpork/watch".into(),
            origin.bare.to_string_lossy().into_owned(),
        );
        let mut part = CodeHosts::default().copies(dir.join("copies"));
        part.add(Box::new(host));
        Self {
            _dir: dir,
            _origin: origin,
            part,
            ids,
        }
    }

    fn id(&self, name: &str) -> String {
        self.ids[name].clone()
    }

    fn read_work(&mut self, w: &World, commit: &str, rules: Vec<Rule>) -> (Half, Vec<Effect>) {
        let outcome = carry_out_here(
            &mut self.part,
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
}

fn a_commit_lists_the_files_the_rules_take_each_text_once(c: &mut Corpus) {
    let id = c.id("lists");
    let (half, effects) = c.read_work(&world(), &id, rules());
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

fn a_hash_is_the_sha256_of_the_bytes(c: &mut Corpus) {
    let id = c.id("sha");
    let (half, _) = c.read_work(&world(), &id, rules());
    assert_eq!(half.files.len(), 1);
    assert_eq!(
        half.files[0].sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(half.files[0].size, 3);
}

fn rules_that_match_nothing_list_nothing_and_send_no_text(c: &mut Corpus) {
    let id = c.id("nothing");
    let (half, effects) = c.read_work(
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

fn the_half_is_read_at_the_commit_given_not_at_the_head(c: &mut Corpus) {
    let (first, second) = (c.id("first"), c.id("second"));
    let w = world();
    let (earlier, _) = c.read_work(&w, &first, rules());
    assert_eq!(
        earlier.files,
        vec![file("AGENTS.md", b"Walk the streets.\n", true)]
    );
    let (later, _) = c.read_work(&w, &second, rules());
    assert_eq!(
        later.files,
        vec![
            file("AGENTS.md", b"Ride the streets.\n", true),
            file("CLAUDE.md", b"A new file.\n", true),
        ]
    );
}

fn a_file_that_is_not_utf8_is_listed_with_its_hash_and_no_text(c: &mut Corpus) {
    let id = c.id("binary");
    let (half, effects) = c.read_work(&world(), &id, rules());
    assert_eq!(
        half.files,
        vec![
            file("AGENTS.md", BINARY, false),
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

fn a_text_the_world_already_marks_is_not_sent_again(c: &mut Corpus) {
    let id = c.id("marked");
    let mut w = world();
    w.apply(&Event::TextKept {
        project: watch(),
        key: key_of(&hash_of(BOTH)),
        version: 1,
        at_ms: 5,
    });
    let (half, effects) = c.read_work(&w, &id, rules());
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
    w.apply(&Event::TextKept {
        project: watch(),
        key: key_of(&hash_of(STYLE)),
        version: 1,
        at_ms: 6,
    });
    let (_, effects) = c.read_work(&w, &id, rules());
    assert_eq!(effects, vec![]);
}

fn an_unknown_commit_keeps_its_reason_and_lists_nothing(c: &mut Corpus) {
    let (half, effects) = c.read_work(&world(), "deadbeefdeadbeef", rules());
    assert_eq!(half.from, "watch at deadbeefdeadbeef");
    assert!(half.files.is_empty());
    let why = half.why.expect("a reason");
    assert!(why.contains("no commit deadbeefdeadbeef"), "{why}");
    assert_eq!(effects, vec![]);
}

fn a_project_with_no_repository_is_not_this_parts_to_read(c: &mut Corpus) {
    let outcome = carry_out_here(
        &mut c.part,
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

type Case = fn(&mut Corpus);

#[test]
fn the_work_half_lists_the_instruction_files_a_commit_holds() {
    let mut corpus = Corpus::new();
    let list: &[(&str, Case)] = &[
        (
            "a commit lists the files the rules take, each text once",
            a_commit_lists_the_files_the_rules_take_each_text_once,
        ),
        (
            "a hash is the sha256 of the bytes",
            a_hash_is_the_sha256_of_the_bytes,
        ),
        (
            "rules that match nothing list nothing and send no text",
            rules_that_match_nothing_list_nothing_and_send_no_text,
        ),
        (
            "the half is read at the commit given, not at the head",
            the_half_is_read_at_the_commit_given_not_at_the_head,
        ),
        (
            "a file that is not UTF-8 is listed with its hash and no text",
            a_file_that_is_not_utf8_is_listed_with_its_hash_and_no_text,
        ),
        (
            "a text the world already marks is not sent again",
            a_text_the_world_already_marks_is_not_sent_again,
        ),
        (
            "an unknown commit keeps its reason and lists nothing",
            an_unknown_commit_keeps_its_reason_and_lists_nothing,
        ),
        (
            "a project with no repository is not this part's to read",
            a_project_with_no_repository_is_not_this_parts_to_read,
        ),
    ];
    cases(list, |case| case(&mut corpus));
}
