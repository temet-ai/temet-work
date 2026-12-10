//! The stage check on workflows whose stages' texts are fixtures.

use super::*;
use crate::stagetext::TextPart;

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

const PLAN_REVIEW: (&str, &str) = (
    ".temet/flow.toml stage plan-review",
    "Be brief.\nPlan review decides the plan against the issue,\nfor your part as your role file sets it.\n",
);

const REVIEW_STANDARD: (&str, &str) = (
    ".claude/agents/code-reviewer.md",
    "Read the pull request.\nJudge it against the done-when and the plan.\n",
);

fn kinds(found: &[Finding]) -> Vec<Kind> {
    found.iter().map(|f| f.kind).collect()
}

#[test]
fn stage_check_finds_each_conflict_between_stages() {
    let departs = (
        ".temet-work/briefs/reviewer.md",
        "Review the pull request.\n\nA plan that departs from the issue is a block, even when the plan\nsanctions it.\n",
    );
    let arbiter_fix = (
        ".claude/agents/arbiter.md",
        "Rule PASS or FIX.\nA FIX sends the work back to the author once more.\n",
    );
    let arbiter_ends = (
        ".temet-work/briefs/arbiter.md",
        "When the work has not changed since the last ruling, end the loop and rule PASS.\n",
    );
    let ask_author = (
        ".claude/agents/plan-architect.md",
        "Ask the author before you give REVISE.\n",
    );
    let author_closed = (
        ".temet-work/briefs/reviewer.md",
        "If the author's session has closed, decide without it.\n",
    );
    type Want<'a> = Vec<(Kind, Vec<(&'a str, usize)>)>;
    let cases: Vec<(&str, Vec<StageText>, Want)> = vec![
        (
            "reopen",
            vec![
                stage("plan-review", &[PLAN_REVIEW]),
                stage("review", &[departs]),
            ],
            vec![(Kind::Reopens, vec![(PLAN_REVIEW.0, 2), (departs.0, 3)])],
        ),
        (
            "no-exit",
            vec![stage("review (arbiter)", &[arbiter_fix])],
            vec![(Kind::NoExit, vec![(arbiter_fix.0, 2)])],
        ),
        (
            "no-exit-ended",
            vec![stage("review (arbiter)", &[arbiter_fix, arbiter_ends])],
            vec![],
        ),
        (
            "closed-author",
            vec![stage("plan-review", &[ask_author])],
            vec![(Kind::Unanswered, vec![(ask_author.0, 1)])],
        ),
        (
            "closed-author-answered",
            vec![stage("plan-review", &[ask_author, author_closed])],
            vec![],
        ),
        (
            "standards",
            vec![
                stage("plan", &[("flow", "Write the plan.")]),
                stage(
                    "review",
                    &[
                        REVIEW_STANDARD,
                        (
                            "prompt::review",
                            "Check the pull request against `## Asked` first, then the done-when.",
                        ),
                    ],
                ),
            ],
            vec![(
                Kind::Reopens,
                vec![(REVIEW_STANDARD.0, 2), ("prompt::review", 1)],
            )],
        ),
        (
            "fix",
            vec![
                stage("plan", &[("flow", "Write the plan.")]),
                stage(
                    "review",
                    &[(
                        "temet_work_core::brief::write",
                        "Suggest a fix you have in mind.",
                    )],
                ),
            ],
            vec![(Kind::Reopens, vec![("temet_work_core::brief::write", 1)])],
        ),
        (
            "filing",
            vec![stage(
                "review",
                &[
                    (
                        ".claude/agents/code-reviewer.md",
                        "File an issue for a fault outside the change.",
                    ),
                    ("AGENTS.md", "Never file one for what review finds."),
                ],
            )],
            vec![(
                Kind::Contradicts,
                vec![(".claude/agents/code-reviewer.md", 1), ("AGENTS.md", 1)],
            )],
        ),
    ];
    for (case, stages, want) in cases {
        let found = check(&stages);
        let got: Want = found
            .iter()
            .map(|f| {
                (
                    f.kind,
                    f.cites
                        .iter()
                        .map(|c| (c.source.as_str(), c.line))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(got, want, "{case}: {found:?}");
        for f in &found {
            for c in &f.cites {
                assert!(
                    f.why.contains(&format!("{}:{}", c.source, c.line)),
                    "{case}: {}",
                    f.why
                );
            }
            assert!(!f.key().is_empty(), "{case}");
        }
    }
    assert_eq!(kinds(&check(&[])), []);
}
