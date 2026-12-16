use super::*;
pub(crate) use crate::fixture::offering::{add, in_the_brief, to_the_end, withhold};

#[test]
fn a_change_is_replayed_from_its_variant_file_and_recorded_brief_and_its_report_becomes_the_event()
{
    a_change_of_pieces_or_model_is_written_as_the_replays_variant_file();
}

pub fn a_change_of_pieces_or_model_is_written_as_the_replays_variant_file() {
    let change = Change::Pieces {
        pieces: vec![
            add("rules/watch.md", "Check the \"rota\".\n"),
            withhold("rules/testing.md"),
        ],
    }
    .replay_change(OfferingId(4))
    .expect("replayed");
    let file = change.variant_file().expect("a file");
    let read = |_: &str| -> Result<String, String> { Err("no file".into()) };
    assert_eq!(
        crate::replay::Variant::parse(&file, crate::replay::ReplayStage::Implement, &read),
        Ok(crate::replay::Variant::Pieces(vec![
            add("rules/watch.md", "Check the \"rota\".\n"),
            withhold("rules/testing.md"),
        ]))
    );
    let model = ReplayChange::Agent {
        runtime: None,
        model: Some("opus".into()),
        effort: Some("high".into()),
    };
    assert!(matches!(
        crate::replay::Variant::parse(
            &model.variant_file().expect("a file"),
            crate::replay::ReplayStage::Review,
            &read
        ),
        Ok(crate::replay::Variant::Agents { model: Some(m), effort: Some(e), .. })
            if m == "opus" && e == "high"
    ));
    let runtime = ReplayChange::Agent {
        runtime: Some("semaphore".into()),
        model: None,
        effort: None,
    };
    assert!(matches!(
        crate::replay::Variant::parse(
            &runtime.variant_file().expect("a file"),
            crate::replay::ReplayStage::Implement,
            &read
        ),
        Ok(crate::replay::Variant::Agents { runtime: Some(r), model: None, .. }) if r == "semaphore"
    ));
    let end = ReplayChange::Corpus(crate::variants::Variant {
        id: "offering-4".into(),
        pieces: vec![to_the_end("Run the bell test first.")],
    });
    assert_eq!(
        crate::replay::Variant::parse(
            &end.variant_file().expect("a file"),
            crate::replay::ReplayStage::Implement,
            &read
        ),
        Ok(crate::replay::Variant::Pieces(vec![to_the_end(
            "Run the bell test first."
        )]))
    );
    let rules = ReplayChange::Corpus(crate::variants::Variant {
        id: "offering-4".into(),
        pieces: vec![in_the_brief("rules", "One rota rule.")],
    });
    assert_eq!(
        crate::replay::Variant::parse(
            &rules.variant_file().expect("a file"),
            crate::replay::ReplayStage::Review,
            &read
        ),
        Ok(crate::replay::Variant::Pieces(vec![in_the_brief(
            "rules",
            "One rota rule."
        )]))
    );
}
