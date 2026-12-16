use super::*;
pub(crate) use crate::fixture::corpus::file;
use crate::records::text_key;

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
