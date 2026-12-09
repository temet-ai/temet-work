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
fn a_manifest_hashes_in_sha256_hex_and_adds_the_files_a_rule_names_in_tokens_per_file() {
    assert_eq!(
        hash_of(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(text_key("abc"), format!("sha256:{}", hash_of(b"abc")));
    assert_eq!(text_key("abc").len(), 71);

    let rules = [
        Rule::at("", "NIGHT.md"),
        Rule::below("rules", "*.md"),
        Rule::below("skills", "SKILL.md"),
        Rule::at("projects/-mnt-data-projects-ankh/memory", "*.md"),
    ];
    for (path, taken) in [
        ("NIGHT.md", true),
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
        ("sub/NIGHT.md", false),
        ("history.jsonl", false),
    ] {
        assert_eq!(matches(&rules, path), taken, "{path}");
    }

    let corpus = Corpus {
        config: Some(Half {
            from: "~/.night".into(),
            files: vec![file("NIGHT.md", "12345"), file("rules/a.md", "1234")],
            why: None,
        }),
        work: Some(Half {
            from: "ankh at abc".into(),
            files: vec![file("AGENTS.md", "x")],
            why: None,
        }),
    };
    assert_eq!(corpus.tokens(), 4);
}

#[test]
fn unkept_leaves_out_what_is_kept_and_no_manifest_event_effect_or_setting_holds_or_gates_text() {
    let mut w = World::default();
    let project = ProjectId::new("ankh");
    let known = file("NIGHT.md", "the Watch");
    let new = file("AGENTS.md", "the Patrician");
    let mut binary = file("blob", "bytes");
    binary.kept = false;
    w.keep_text_mark(&project, &known.key(), 1, 1);
    let all = [known, new.clone(), binary, new.clone()];
    assert_eq!(unkept(&w, &project, &all), vec![&new]);
    assert_eq!(unkept(&w, &ProjectId::new("quirm"), &all).len(), 2);

    const MARKER: &str = "Sam Vimes keeps a private note on the Patrician";
    let half = Half {
        from: "~/.night".into(),
        files: vec![file("NIGHT.md", MARKER)],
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

    let keys: Vec<&str> = crate::settings::specs()
        .map(|s| s.key)
        .filter(|k| k.contains("corpus") || k.contains("manifest"))
        .collect();
    assert!(keys.is_empty(), "{keys:?}");
}
