use super::*;
use crate::effect::Effect;
use crate::event::Event;
use crate::records::{key_of, text_key};

fn file(path: &str, text: &str) -> CorpusFile {
    CorpusFile {
        path: path.into(),
        sha256: hash_of(text.as_bytes()),
        size: text.len() as u64,
        kept: true,
    }
}

#[test]
fn a_hash_is_the_sha256_in_hex() {
    assert_eq!(
        hash_of(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(text_key("abc"), format!("sha256:{}", hash_of(b"abc")));
    assert_eq!(text_key("abc").len(), 71);
}

#[test]
fn a_rule_takes_the_files_its_folder_and_name_name() {
    let rules = [
        Rule::at("", "CLAUDE.md"),
        Rule::below("rules", "*.md"),
        Rule::below("skills", "SKILL.md"),
        Rule::at("projects/-mnt-data-projects-ankh/memory", "*.md"),
    ];
    for (path, taken) in [
        ("CLAUDE.md", true),
        ("rules/style.md", true),
        ("rules/deep/er/tests.md", true),
        ("rules/notes.txt", false),
        ("rulesets/style.md", false),
        ("skills/dig/SKILL.md", true),
        ("skills/dig/deeper/SKILL.md", true),
        ("skills/dig/README.md", false),
        ("projects/-mnt-data-projects-ankh/memory/MEMORY.md", true),
        ("projects/-mnt-data-projects-ankh/memory/sub/x.md", false),
        ("projects/-mnt-data-projects-quirm/memory/MEMORY.md", false),
        ("sub/CLAUDE.md", false),
        ("history.jsonl", false),
    ] {
        assert_eq!(matches(&rules, path), taken, "{path}");
    }
}

#[test]
fn a_manifest_adds_its_files_in_tokens_rounded_up_per_file() {
    let corpus = Corpus {
        config: Some(Half {
            from: "~/.claude".into(),
            files: vec![file("CLAUDE.md", "12345"), file("rules/a.md", "1234")],
            why: None,
        }),
        work: Some(Half {
            from: "ankh at abc".into(),
            files: vec![file("AGENTS.md", "x")],
            why: None,
        }),
    };
    // 5 bytes make 2 tokens, 4 make 1, 1 makes 1.
    assert_eq!(corpus.tokens(), 4);
}

#[test]
fn unkept_leaves_out_what_the_world_marks_and_what_is_not_kept() {
    let mut w = World::default();
    let project = ProjectId::new("ankh");
    let known = file("CLAUDE.md", "the Watch");
    let new = file("AGENTS.md", "the Patrician");
    let mut binary = file("blob", "bytes");
    binary.kept = false;
    w.keep_text_mark(&project, &known.key(), 1, 1);
    let all = [known, new.clone(), binary, new.clone()];
    assert_eq!(unkept(&w, &project, &all), vec![&new]);
    // Another project marks nothing of this one's.
    assert_eq!(unkept(&w, &ProjectId::new("quirm"), &all).len(), 2);
}

#[test]
fn a_manifest_event_and_a_keep_texts_effect_hold_no_text() {
    const MARKER: &str = "Sam Vimes keeps a private note on the Patrician";
    let half = Half {
        from: "~/.claude".into(),
        files: vec![file("CLAUDE.md", MARKER)],
        why: None,
    };
    let event = Event::CorpusRead {
        subject: Subject::Step {
            issue: IssueId::new("ankh", "6"),
            step: 1,
        },
        side: Side::Config,
        half,
    };
    let json = serde_json::to_string(&event).expect("serialises");
    assert!(json.contains(&hash_of(MARKER.as_bytes())), "{json}");
    assert!(!json.contains(MARKER), "{json}");
    assert!(!format!("{event:?}").contains(MARKER));
    let effect = Effect::KeepTexts {
        project: ProjectId::new("ankh"),
        texts: Texts(vec![(text_key(MARKER), MARKER.into())]),
    };
    let shown = format!("{effect:?}");
    assert!(
        shown.contains(&key_of(&hash_of(MARKER.as_bytes()))),
        "{shown}"
    );
    assert!(!shown.contains(MARKER), "{shown}");
}

#[test]
fn no_setting_gates_the_manifest() {
    let keys: Vec<&str> = crate::settings::specs()
        .map(|s| s.key)
        .filter(|k| k.contains("corpus") || k.contains("manifest"))
        .collect();
    assert!(keys.is_empty(), "{keys:?}");
}
