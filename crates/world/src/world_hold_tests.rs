//! A held daemon (`temet-work hold`): no issue is taken, and an issue with
//! nothing merged gets no new agent, fix, review round or merge until a person
//! resumes it. An issue with a pull request merged finishes.

use super::*;

fn pull_ready() -> Event {
    Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

fn holder(w: &World, folder: &str) -> Option<IssueId> {
    w.folders[&FolderId::new(folder)].holder.clone()
}

#[test]
fn a_held_daemon_takes_and_places_nothing_and_an_agents_next_step_waits_until_it_is_resumed() {
    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    w.apply(&folder("f1"));
    assert_eq!(w.apply(&Event::Held), vec![]);
    assert!(w.held);
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![], "not taken");
    assert_eq!(stage(&w, "1"), Stage::New);
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(w.apply(&Event::Resumed), vec![refiner("1")]);
    assert_eq!(stage(&w, "1"), Stage::Refining);

    w.apply(&Event::Held);
    assert_eq!(w.missing(), Missing::default(), "no refiner either");
    assert_eq!(w.apply(&planned("1")), vec![], "no author");
    assert_eq!(stage(&w, "1"), Stage::Ready);
    assert_eq!(holder(&w, "f1"), None);
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(w.apply(&Event::Resumed), vec![author("1", "f1")]);
    assert_eq!(stage(&w, "1"), Stage::Working);
    assert_eq!(holder(&w, "f1"), Some(issue("1")));

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&Event::Held);
    assert_eq!(w.apply(&pull_ready()), vec![], "no reviewer");
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(holder(&w, "f1"), Some(issue("1")), "it keeps its folder");
    assert_eq!(
        w.apply(&checks(true)),
        vec![],
        "CI passes: still no reviewer"
    );
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(w.apply(&Event::Resumed), vec![]);
    assert_eq!(
        w.missing().start,
        vec![Effect::StartReview {
            issue: issue("1"),
            round: 1
        }]
    );

    let mut w = in_review();
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    w.apply(&Event::Held);
    let block = verdict(
        1,
        Verdict::Block {
            points: vec!["no test for a stopped clock".into()],
        },
    );
    assert_eq!(w.apply(&block), vec![], "no fix");
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 1 });
    assert_eq!(w.missing(), Missing::default());
    w.apply(&Event::Resumed);
    assert_eq!(
        w.missing().start,
        vec![Effect::RequestFix {
            issue: issue("1"),
            points: w.issues[&issue("1")].fix.clone(),
        }]
    );

    let mut w = in_review();
    w.apply(&Event::Held);
    let approved = w.apply(&verdict(1, Verdict::Approve));
    assert!(
        !approved.contains(&Effect::Merge { issue: issue("1") }),
        "{approved:?}"
    );
    assert_eq!(stage(&w, "1"), Stage::Merging);
    assert_eq!(w.missing(), Missing::default());
    w.apply(&Event::Resumed);
    assert_eq!(w.missing().start, vec![Effect::Merge { issue: issue("1") }]);
}

#[test]
fn while_held_a_merged_issue_still_closes_and_nothing_waits_on_an_agent_whose_end_uses_no_start() {
    let mut w = merging_two();
    w.apply(&Event::Held);
    assert_eq!(w.missing(), Missing::default(), "nothing merged: it waits");
    merged(&mut w, "ui");
    assert_eq!(
        w.missing().start,
        vec![Effect::Merge { issue: gld() }],
        "the next repository still merges"
    );
    assert!(merged(&mut w, "api").contains(&Effect::Close { issue: gld() }));
    assert_eq!(w.issues[&gld()].stage, Stage::Done);
    assert_eq!(w.missing(), Missing::default());

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    assert!(waited_on(&w, "author-1"));
    w.apply(&Event::Held);
    assert!(!waited_on(&w, "author-1"), "not reminded or stopped");
    w.apply(&ended("author-1"));
    assert!(!w.agents[&AgentId::new("author-1")].ended_waited_on);
    assert_eq!(w.missing(), Missing::default(), "no author in its place");
    w.apply(&Event::Resumed);
    assert_eq!(w.missing().start, vec![author("1", "f1")]);
}
