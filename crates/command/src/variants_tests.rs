//! Corpus variants: the pieces a variant names, the brief passages it
//! changes, the setting that names it per role, a resume that starts fresh when
//! the variant changed, and the record of what an agent ran under.

pub(crate) use temet_work_world::fixture::variants::{piece, planned, variant};

use super::*;
use crate::settings::Value;

#[test]
fn a_piece_naming_stop_or_a_command_one_that_cannot_run_an_undeclared_variant_and_clashing_pieces_are_refused()
 {
    for name in [
        "stop", "STOP", "issue", "checks", "points", "fixes", "command", "ready",
    ] {
        let v = variant("lamp", vec![piece(Place::Brief, name, Do::Withhold, None)]);
        let why = v.check().expect_err(name);
        assert!(why.contains("variant lamp"), "{why}");
        assert!(why.contains("passages are"), "{why}");
    }
    let unknown = variant("lamp", vec![piece(Place::Brief, "tea", Do::Withhold, None)]);
    assert!(unknown.check().unwrap_err().contains("not a passage"));
    let end = variant("lamp", vec![piece(Place::Brief, "end", Do::Withhold, None)]);
    assert!(end.check().unwrap_err().contains("can only be added to"));
    for name in PASSAGES {
        let name = name.replace("ID", "rota");
        let text = Some("a paragraph");
        let v = variant("lamp", vec![piece(Place::Brief, &name, Do::Add, text)]);
        assert_eq!(v.check(), Ok(()), "{name}");
    }

    let check = |p: Piece| variant("lamp", vec![p]).check().unwrap_err();
    let why = check(piece(
        Place::Config,
        "projects/k/memory/MEMORY.md",
        Do::Add,
        Some("x"),
    ));
    assert!(why.contains("variant lamp, piece 1"), "{why}");
    assert!(why.contains("session folder"), "{why}");
    assert!(check(piece(Place::Config, "sessions/x", Do::Withhold, None)).contains("sessions"));
    assert_eq!(
        variant(
            "lamp",
            vec![piece(Place::Work, "projects/x", Do::Add, Some("x"))]
        )
        .check(),
        Ok(())
    );
    assert!(
        check(piece(
            Place::Config,
            ".credentials.json",
            Do::Withhold,
            None
        ))
        .contains("sign-in")
    );
    assert!(check(piece(Place::Config, "auth.json", Do::Add, Some("x"))).contains("sign-in"));
    assert!(check(piece(Place::Config, "../rules/x.md", Do::Add, Some("x"))).contains(".."));
    assert!(check(piece(Place::Work, "/etc/passwd", Do::Add, Some("x"))).contains("not relative"));
    assert!(check(piece(Place::Config, "rules/x.md", Do::Add, None)).contains("takes text"));
    assert!(check(piece(Place::Config, "rules/x.md", Do::Withhold, Some("x"))).contains("no text"));
    let big = "x".repeat(TEXT_LIMIT + 1);
    assert!(
        check(piece(Place::Config, "rules/x.md", Do::Add, Some(&big))).contains("variant lamp")
    );

    let w = planned(&[variant("lamp", Vec::new())]);
    assert_eq!(crate::variants::check_variants(&w, VARIANT, "lamp"), Ok(()));
    let why = crate::variants::check_variants(&w, VARIANT, "rincewind").unwrap_err();
    assert!(
        why.contains("does not declare") && why.contains("lamp"),
        "{why}"
    );
    assert_eq!(
        crate::variants::check_variants(&w, "model", "rincewind"),
        Ok(())
    );
    assert!(crate::settings::check_choice(&w, VARIANT, &Value::Text("rincewind".into())).is_err());

    for place in [Place::Config, Place::Work, Place::Brief] {
        let path = if place == Place::Brief {
            "end"
        } else {
            "AGENTS.md"
        };
        let alias = if place == Place::Brief {
            path.to_string()
        } else {
            format!("./{path}")
        };
        let v = variant(
            "watch",
            vec![
                piece(place, path, Do::Add, Some("Mind the dragons.")),
                piece(place, &alias, Do::Add, Some("Check the lamps.")),
            ],
        );
        assert!(
            v.check()
                .expect_err("ambiguous edits")
                .contains("one change per path")
        );
    }
}
