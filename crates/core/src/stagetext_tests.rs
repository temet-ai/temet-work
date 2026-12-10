//! A change's pieces applied to stage texts, and the parts `temet prompt` builds read in.

use super::*;

fn stage(name: &str, parts: &[(&str, &str)]) -> StageText {
    StageText {
        stage: name.into(),
        parts: parts
            .iter()
            .map(|(source, text)| TextPart {
                source: (*source).into(),
                text: (*text).into(),
            })
            .collect(),
    }
}

#[test]
fn pieces_change_the_named_stage_and_a_prompt_adds_the_engines_text() {
    let mut stages = vec![
        stage("review", &[("AGENTS.md", "Rule one."), ("x::y", "Engine.")]),
        stage("review (arbiter)", &[("AGENTS.md", "Rule one.")]),
        stage("plan", &[("AGENTS.md", "Rule one.")]),
    ];
    let piece = |place, action, text: Option<&str>| Piece {
        place,
        path: "AGENTS.md".into(),
        action,
        text: text.map(Into::into),
    };
    apply(
        &mut stages,
        "review",
        &[piece(Place::Work, Do::Add, Some("Rule two."))],
    );
    assert_eq!(stages[0].parts[0].text, "Rule one.\nRule two.");
    assert_eq!(stages[1].parts[0].text, "Rule one.\nRule two.");
    assert_eq!(stages[2].parts[0].text, "Rule one.");
    apply(
        &mut stages,
        "review",
        &[piece(Place::Work, Do::Withhold, None)],
    );
    assert_eq!(stages[0].parts.len(), 1);
    assert_eq!(stages[2].parts.len(), 1);

    let built = from_prompt(
        r#"[{"stage":"plan","parts":[{"source":"flow.toml","text":"A"},{"source":"start::plan","text":"B"}]}]"#,
    )
    .expect("parts");
    let merged = with_built(stages, built);
    let sources: Vec<&str> = merged[2].parts.iter().map(|p| p.source.as_str()).collect();
    assert_eq!(sources, ["AGENTS.md", "start::plan"]);
    assert!(from_prompt("{}").is_err());
}
