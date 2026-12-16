//! What an agent is told when it starts. Each role gets its task in full: what to
//! do, what done means, and the one command that reports it done. Agents use the
//! same `temet-work` commands a person does.

#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_world::fixture::brief::before_stop;

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use temet_work_model::brief::RULE_POINTER;
pub(crate) use temet_work_model::brief::closed_issue;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::brief::issue_notes_part;
pub use temet_work_model::brief::{
    Analysing, Covered, Held, Investigating, MARKER, Pulled, RULING, Rules, STOP, Workplace,
    analyse, asks_answer, before_author_stop, called, fixes, fixes_hearing, investigate,
    investigation_nudge, moved, next_round, next_round_hearing, nudge, nudge_before_stop,
    request_verdict, resume_after_end, resume_message, resumed_by_person, review_hearing,
    revision_hearing, told, told_on, write, written,
};

#[cfg(test)]
#[cfg(test)]
use crate::fit;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::ids::IssueId;
#[cfg(test)]
#[cfg(test)]
use crate::model::{Issue, Role};

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_world::fixture::brief::{
        block_of, gate_in_arbitration, investigating, lamp_task, plan_of, pointer, ten_rounds,
        two_kb,
    };

    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, GroupId, ProjectId};
    use crate::model::{Check, Plan, Stage};
    use crate::world::World;

    #[test]
    fn an_arbiter_hears_the_checks_and_the_rounds_that_fit_the_last_cut_between_characters() {
        an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves();
        a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters();
    }

    /// The arbiter's brief on `watch#12` and what `temet-work issue` prints of it.
    fn arbiters_brief_and_view(world: &World) -> (String, String) {
        let id = IssueId::new("watch", "12");
        let brief = lamp_task(Role::Arbiter, &world.issues[&id]);
        let unread = Err("not read here".into());
        let view = crate::text::issue(world, &id, &unread).expect("known");
        (brief, view)
    }

    /// Asserts that `text` holds each of `parts`, each after the one before.
    fn in_order<'a>(text: &str, parts: impl IntoIterator<Item = &'a str>) {
        let mut at = 0;
        for part in parts {
            let found = text[at..]
                .find(part)
                .unwrap_or_else(|| panic!("missing, or out of order: {part:.40}"));
            at += found + part.len();
        }
    }

    /// The review rounds an arbiter's brief lists, and how many it lists.
    fn rounds_listed(brief: &str) -> (&str, usize) {
        let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
        let (rounds, _) = rounds
            .split_once("  The points of round")
            .expect("their end");
        let listed = rounds.lines().filter(|l| l.starts_with("  Round ")).count();
        (rounds, listed)
    }

    fn an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves() {
        let id = IssueId::new("watch", "12");
        let reviews = ten_rounds();
        let world = gate_in_arbitration(reviews.clone());
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(plan_of(vec!["the gate shuts at dusk".into()]));
        let alone = lamp_task(Role::Arbiter, &issue);
        assert!(alone.len() <= fit::LIMIT, "{} bytes", alone.len());
        let (rounds, many) = rounds_listed(&alone);
        assert!(rounds.len() > 49_152, "{} bytes", rounds.len());
        assert!(many > 2, "{many} rounds");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n  Round {}: blocked\n",
                10 - many,
                11 - many
            )),
            "{rounds:.300}"
        );
        let cut = |text: &str| format!("{}{}", &text[..fit::ITEM_CHARS], pointer(12));
        for text in reviews[10 - many..]
            .iter()
            .flat_map(|r| r.points.iter().chain(&r.replies))
        {
            assert!(alone.contains(&cut(text)), "missing {text:.40}");
        }
        assert!(!alone.contains(&reviews[9 - many].points[0][..40]));

        issue.plan = Some(plan_of(two_kb("check", 40)));
        let rules = two_kb("rule", 40);
        let crowded = write(
            Role::Arbiter,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(crowded.len() <= fit::LIMIT, "{} bytes", crowded.len());
        let (rounds, few) = rounds_listed(&crowded);
        assert!(few < many, "{few} of {many}");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n",
                10 - few
            )),
            "{rounds:.300}"
        );
        assert!(rounds.contains("  Round 10: blocked\n"), "{rounds:.300}");
        assert!(!crowded.contains("rules are left out"), "{crowded}");

        let mut two = gate_in_arbitration(reviews[8..].to_vec()).issues[&id].clone();
        two.plan = issue.plan.clone();
        let brief = write(
            Role::Arbiter,
            &two,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(
            brief.contains("  1 earlier round is left out here; temet-work issue watch#12 "),
            "{brief}"
        );

        let (_, view) = arbiters_brief_and_view(&world);
        assert!(view.len() > 131_072, "{} bytes", view.len());
        assert!(!view.contains("left out"), "{view:.200}");
        for r in &reviews {
            assert!(view.contains(&format!("Round {}: blocked", r.round)));
            in_order(&view, r.points.iter().map(String::as_str));
            in_order(&view, r.replies.iter().map(String::as_str));
        }
    }

    fn a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters() {
        let mut sizes = Vec::new();
        for pad in ["", "a", "ab"] {
            let mut points: Vec<String> = (0..100)
                .map(|n| format!("{n:03} {}", "€".repeat(682)))
                .collect();
            points[0].insert_str(0, pad);
            let world = gate_in_arbitration(vec![
                block_of(1, vec!["the hinge squeaks".into()]),
                block_of(2, points.clone()),
            ]);
            let (brief, view) = arbiters_brief_and_view(&world);

            assert!(
                (fit::LIMIT - 3..=fit::LIMIT).contains(&brief.len()),
                "{} bytes",
                brief.len()
            );
            sizes.push(brief.len());
            let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
            let (rounds, rest) = rounds
                .split_once(
                    "\n  The rest of round 2 is left out here; temet-work issue watch#12 prints it \
                     whole.\n",
                )
                .expect("the cut");
            let (count, round) = rounds.split_once('\n').expect("the count");
            assert!(
                count.starts_with("  1 earlier round is left out"),
                "{count}"
            );
            assert!(round.starts_with("  Round 2: blocked\n"), "{round:.80}");
            assert!(brief.contains(&points[0]));
            assert!(
                rest.starts_with("  The points of round 2 are the dispute"),
                "{rest}"
            );
            in_order(&view, points.iter().map(String::as_str));
        }
        assert!(
            sizes.iter().any(|&s| s < fit::LIMIT),
            "no cut fell inside a character: {sizes:?}"
        );
    }

    #[test]
    fn a_line_break_makes_no_numbered_line_and_a_long_item_is_cut_between_characters() {
        an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer();
    }

    fn an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer() {
        let long = |what: &str| {
            let mut text = format!("{what}: ");
            while text.len() < 2048 {
                text.push_str("Ankh-Morpork ✓");
            }
            text
        };
        let first = |text: &str| -> String { text.chars().take(fit::ITEM_CHARS).collect() };
        let cut = |text: &str| format!("{}{}", first(text), pointer(31));
        let (point, reply, fix, rule) = (long("point"), long("reply"), long("fix"), long("rule"));
        let check = format!("{} (shown by: the lamp test)", long("check"));
        let exact_done = "✓".repeat(fit::ITEM_CHARS - " (shown by: the lamp test)".len());
        let exact = format!("{exact_done} (shown by: the lamp test)");
        assert_eq!(exact.chars().count(), fit::ITEM_CHARS);
        let rules = vec![rule.clone()];
        let ruled = format!("- {}{RULE_POINTER}\n", first(&rule));

        let id = IssueId::new("watch", "31");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check::new(long("check"), "the lamp test"),
                Check::new(exact_done, "the lamp test"),
            ],
            ..Plan::default()
        });
        let mut answered = block_of(1, vec![point.clone()]);
        answered.replies = vec![reply.clone()];
        let brief = |role, issue: &Issue| {
            write(role, issue, None, &[], Workplace::default(), &[], &rules).task
        };

        issue.stage = Stage::Fixing { round: 2 };
        issue.reviews = vec![answered.clone(), block_of(2, vec![point.clone()])];
        issue.fix = vec![fix.clone()];
        let author = brief(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &issue.fix);
        for (text, held) in [
            (
                &author,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                    format!("- {}\n", cut(&check)),
                    format!("- {exact}\n"),
                    ruled.clone(),
                ],
            ),
            (
                &fixed,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                ],
            ),
        ] {
            for item in held {
                assert!(text.contains(&item), "no {item:.60} in:\n{text:.300}");
            }
        }

        issue.reviews = vec![answered];
        issue.stage = Stage::InReview { round: 2 };
        let judged = [
            format!("1. {}\n", cut(&check)),
            format!("2. {exact}\n"),
            format!(
                "1. {}\n   The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
        ];
        let reviewer = brief(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        for text in [&reviewer, &again] {
            for item in &judged {
                assert!(text.contains(item), "no {item:.60} in:\n{text:.300}");
            }
        }
        assert!(reviewer.contains(&ruled), "{reviewer}");
        issue.stage = Stage::Arbitration { round: 1 };
        let arbiter = brief(Role::Arbiter, &issue);
        for item in [
            format!("- {}\n", cut(&check)),
            format!("- {exact}\n"),
            format!(
                "    1. {}\n       The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
            ruled.clone(),
        ] {
            assert!(arbiter.contains(&item), "no {item:.60} in:\n{arbiter:.300}");
        }
        let looking = investigating();
        let what = Investigating {
            formats: Vec::new(),
            group: &looking.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        for text in [
            brief(Role::Refiner, &issue),
            investigate(&what, Workplace::default(), &rules).task,
        ] {
            assert!(text.ends_with(&ruled), "{text}");
        }

        issue.fix = vec![fix.clone()];
        world.issues.insert(id.clone(), issue);
        world.rules.insert(
            crate::ids::RuleId(1),
            crate::model::Rule {
                id: crate::ids::RuleId(1),
                text: rule.clone(),
                decision: crate::ids::DecisionId(1),
                issue: id.clone(),
                decided_by: AgentId::new("refiner-1"),
                overturned_by: "person".into(),
                state: crate::model::RuleState::Kept,
                trial: None,
            },
        );
        let view = crate::text::issue(&world, &id, &Err("not read here".into())).expect("known");
        for item in [
            format!("  - {check}\n"),
            format!("  - {fix}\n"),
            format!("    1. {point}\n       The author's reply: {reply}\n"),
        ] {
            assert!(view.contains(&item), "no {item:.60} in:\n{view:.300}");
        }
        assert!(!view.contains("cut here"), "{view}");
        let status = crate::text::text(&world, &std::collections::BTreeMap::new());
        assert!(
            status.contains(&format!(" kept: {rule} (from decision 1")),
            "{status}"
        );
    }
}
