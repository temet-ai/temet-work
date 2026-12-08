//! The corpus reviewer's report, read into conflicts that name both places.

use temet_work::corpus_report::parse;
use temet_work_core::gate::{Conflict, ConflictKind, Location};

fn at(path: &str, line: u64) -> Location {
    Location {
        path: path.into(),
        line,
    }
}

#[test]
fn a_report_is_read_into_conflicts_that_name_both_places() {
    let report = "\
- the watch's corpus, read whole

contradiction AGENTS.md:12 .claude/rules/night-watch.md:4 one says patrol at dusk, the other at dawn
repeat C:/watch/AGENTS.md:7 rule 3:1 both tell Sam Vimes to log every arrest: twice
";
    assert_eq!(
        parse(report),
        Ok(vec![
            Conflict {
                kind: ConflictKind::Contradiction,
                a: at("AGENTS.md", 12),
                b: at(".claude/rules/night-watch.md", 4),
                why: "one says patrol at dusk, the other at dawn".into(),
            },
            Conflict {
                kind: ConflictKind::Repeat,
                a: at("C:/watch/AGENTS.md", 7),
                b: at("rule 3", 1),
                why: "both tell Sam Vimes to log every arrest: twice".into(),
            },
        ])
    );
    assert_eq!(parse("- read whole\n\nnone\n"), Ok(Vec::new()));
    for (report, line) in [
        (
            "- one place\nrepeat AGENTS.md:3 says the same thing twice\n",
            2,
        ),
        ("repeat AGENTS.md:3 see line:5 again\n", 1),
        ("repeat AGENTS.md b.md:2 c.md:3 the watch\n", 1),
    ] {
        let refused = parse(report);
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.starts_with(&format!("line {line}:"))),
            "{report}: {refused:?}"
        );
    }
    assert!(parse("- nothing found\n").is_err(), "an empty report");
    assert!(
        parse("none\nrepeat AGENTS.md:3 rule 2:1 the same\n").is_err(),
        "none beside a conflict"
    );
}
