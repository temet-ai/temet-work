//! What an author that takes another's place is told the old one pushed and
//! posted: asked for once, held for, and printed in the first prompt, or in the
//! message a resumed session hears.

use super::*;
use crate::handover::{HandoverComment, HandoverCommit, RepoHandover};
use crate::ids::{FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::model::{AgentState, Plan};

const THEN: &str = "aaaaaaaaaaaa11112222";
const NOW: &str = "bbbbbbbbbbbb33334444";

fn rota12() -> IssueId {
    IssueId::new("rota", "12")
}

fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

/// A world where rota#12 has a plan and a work folder, `w1`, and its pull
/// request 57 is on record at [`THEN`] when `pulled`.
fn planned(pulled: bool) -> World {
    let (mut w, _) = World::replay(&[
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("rota")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Hogswatch")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("rota"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/rota/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: rota12(),
            plan: Plan::default(),
        },
    ]);
    if pulled && let Some(i) = w.issues.get_mut(&rota12()) {
        i.pulls.insert(ProjectId::new("rota"), "57".into());
        i.heads.insert(ProjectId::new("rota"), THEN.into());
    }
    w
}

fn author(id: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(rota12()),
        machine: MachineId::new("pseudopolis"),
        folder: Some(FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: None,
        session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
    }
}

fn changed(id: &str, lost: bool) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: AgentState::Ended,
        lost,
    }
}

fn start() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: rota12(),
        folder: Some(FolderId::new("w1")),
    }
}

fn read_of(asks: Vec<crate::handover::HandoverAsk>) -> Effect {
    Effect::ReadHandover {
        issue: rota12(),
        from: agent("author-1"),
        since_ms: 1_000,
        asks,
    }
}

fn pulled(commits: &[(&str, &str)], comments: &[(&str, &str)]) -> RepoHandover {
    RepoHandover {
        project: ProjectId::new("rota"),
        number: "57".into(),
        then: Some(THEN.into()),
        now: NOW.into(),
        commits: commits
            .iter()
            .map(|(sha, subject)| HandoverCommit {
                sha: (*sha).into(),
                subject: (*subject).into(),
            })
            .collect(),
        commits_more: 0,
        rewritten: false,
        comments: comments
            .iter()
            .map(|(by, text)| HandoverComment {
                by: (*by).into(),
                text: (*text).into(),
            })
            .collect(),
        comments_more: 0,
    }
}

fn read_event(repos: Vec<RepoHandover>, unread: Option<&str>) -> Event {
    Event::HandoverRead {
        issue: rota12(),
        from: agent("author-1"),
        repos,
        unread: unread.map(String::from),
    }
}

/// A case: its name, whether a pull request is on record, whether the old
/// program was lost, the events answering, and what the new author hears.
type Case<'a> = (&'a str, bool, bool, Vec<Event>, &'a [&'a str]);

#[test]
fn an_author_that_takes_anothers_place_is_told_what_the_other_pushed_and_posted() {
    let two = vec![pulled(
        &[
            ("c0ffee000001aaaa", "Ring the bell twice"),
            ("c0ffee000002bbbb", "Mend the clock"),
        ],
        &[("sam-vimes", "The rota still says day.")],
    )];
    let nothing = vec![pulled(&[], &[])];
    let cases: [Case; 5] = [
        (
            "two commits and a comment",
            true,
            false,
            vec![read_event(two.clone(), None)],
            &[
                "Ring the bell twice",
                "Mend the clock",
                "sam-vimes: The rota still says day.",
                "was at aaaaaaaaaaaa when author-1 started and is at bbbbbbbbbbbb",
            ],
        ),
        (
            "nothing pushed",
            true,
            false,
            vec![read_event(nothing, None)],
            &["Nothing was pushed or posted."],
        ),
        (
            "resumed lost session",
            true,
            true,
            vec![read_event(two, None)],
            &["Ring the bell twice", "sam-vimes: The rota still says day."],
        ),
        (
            "unread",
            true,
            false,
            vec![read_event(Vec::new(), Some("the code host is down"))],
            &["could not be read: the code host is down"],
        ),
        (
            "no pull request on record",
            false,
            false,
            Vec::new(),
            &["no pull request on record yet", "/srv/rota/w1", "git fetch"],
        ),
    ];
    for (name, pull, lost, events, wants) in cases {
        let mut w = planned(pull);
        w.apply_at(1_000, &author("author-1"));
        w.apply_at(2_000, &changed("author-1", lost));
        let asks = vec![crate::handover::HandoverAsk {
            project: ProjectId::new("rota"),
            number: "57".into(),
            then: Some(THEN.into()),
        }];
        if pull {
            assert_eq!(w.missing().start, [read_of(asks.clone())], "{name}");
            assert_eq!(w.missing().start, [read_of(asks)], "{name}: once per pass");
        } else {
            assert_eq!(w.missing().start, [start()], "{name}: nothing to read");
        }
        for e in &events {
            w.apply_at(3_000, e);
        }
        assert_eq!(w.missing().start, [start()], "{name}: the start follows");
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &rota12(),
                Some(&FolderId::new("w1")),
            )
            .expect("a launch");
        let heard = match &launch.resume {
            Some(r) => r.message.clone(),
            None => launch.brief.task.clone(),
        };
        assert_eq!(launch.resume.is_some(), lost, "{name}: resumed");
        for want in wants {
            assert!(heard.contains(want), "{name}: {want} in {heard}");
        }
    }
}
