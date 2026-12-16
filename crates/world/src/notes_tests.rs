pub(crate) use crate::fixture::notes::{ankh, in_review, written};

use crate::brief::{self, Workplace};
use crate::model::{Note, NoteKind, Role};
use crate::world::World;

#[test]
fn a_brief_cuts_each_note_and_counts_those_that_do_not_fit() {
    let world = in_review();
    let issue = world.issues.get(&ankh("1")).expect("issue 1");
    let long: String = "Vimes ".repeat(250);
    let notes: Vec<Note> = (0..120)
        .map(|n| {
            written(
                n,
                "author-1",
                Role::Author,
                NoteKind::Finding,
                u64::from(n),
                &long,
            )
        })
        .collect();
    let task = brief::write(
        Role::Reviewer,
        issue,
        None,
        &[],
        Workplace {
            issue_notes: notes,
            ..Workplace::default()
        },
        &[],
        &[],
    )
    .task;
    assert!(
        task.contains("(cut here; temet-work notes ankh#1 prints it whole)"),
        "{task}"
    );
    assert!(
        task.contains("notes are left out here; temet-work notes ankh#1 prints every one."),
        "{task}"
    );
    assert!(task.len() <= 100 * 1024, "{}", task.len());
}

/// Every role's brief on ankh#1 with no notes.
fn briefs(world: &World) -> Vec<(Role, String)> {
    let issue = world.issues.get(&ankh("1")).expect("issue 1");
    [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
        .into_iter()
        .map(|role| {
            let task = brief::write(role, issue, None, &[], Workplace::default(), &[], &[]).task;
            (role, task)
        })
        .collect()
}

#[test]
fn each_brief_says_how_to_record_each_kind_of_note_never_in_a_file_and_the_last_reminder_asks_for_a_handoff()
 {
    for (role, task) in briefs(&in_review()) {
        for said in [
            "a result when your",
            "a finding when you find",
            "tried when you drop an approach",
            "a handoff saying where the work stands",
            "temet-work note ankh#1 --kind result|finding|tried|handoff -",
        ] {
            assert!(task.contains(said), "{role:?} lacks {said:?}:\n{task}");
        }
    }

    let world = in_review();
    let issue = world.issues.get(&ankh("1")).expect("issue 1");
    let heard = [written(
        1,
        "reviewer-1",
        Role::Reviewer,
        NoteKind::Finding,
        9,
        "oil",
    )];
    let mut texts: Vec<String> = briefs(&world).into_iter().map(|(_, t)| t).collect();
    texts.push(brief::next_round_hearing(
        issue,
        2,
        &[],
        &[],
        &heard,
        &Default::default(),
    ));
    texts.push(brief::fixes_hearing(
        issue,
        &[],
        &["Refuse a dry lamp".to_string()],
        &heard,
    ));
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        texts.push(brief::nudge_before_stop(role, &ankh("1"), true));
    }
    for text in texts {
        let lower = text.to_lowercase();
        for kind in ["result", "finding", "handoff"] {
            for line in lower.lines().filter(|l| l.contains(kind)) {
                for to_a_file in ["to a file", "in a file", "into a file", ".md"] {
                    assert!(
                        !line.contains(to_a_file) || line.contains("not in files"),
                        "{line}"
                    );
                }
            }
        }
    }

    let last = brief::nudge_before_stop(Role::Author, &ankh("1"), true);
    assert!(
        last.contains("temet-work note ankh#1 --kind handoff -"),
        "{last}"
    );
    let earlier = brief::nudge_before_stop(Role::Author, &ankh("1"), false);
    assert_eq!(earlier, brief::nudge(Role::Author, &ankh("1")));
}
