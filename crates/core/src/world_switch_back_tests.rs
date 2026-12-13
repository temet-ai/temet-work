//! A main folder prepared for an issue goes back to its default branch after
//! the issue merges or closes, once no agent that held it runs, and no other
//! issue is given it until that is done.

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{AgentState, FolderKind, Plan, Role, Stage};

fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

fn main_folder() -> FolderId {
    FolderId::new("ankh/main")
}

const PATH: &str = "/home/vimes/ankh";

fn setup() -> Vec<Event> {
    vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Clocks")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: main_folder(),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: PATH.into(),
            kind: FolderKind::Main,
        },
    ]
}

/// ankh#`key` synced and planned: ready, and placed in the main folder when
/// it is free.
fn ready_issue(key: &str, order: u64) -> [Event; 2] {
    [
        Event::IssueSynced {
            labels: None,
            issue: issue(key),
            title: format!("Mend clock {key}"),
            milestone: Some(MilestoneId::new("Clocks")),
            depends_on: Vec::new(),
            order,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: issue(key),
            plan: Plan::default(),
        },
    ]
}

fn prepared(key: &str) -> Event {
    Event::FolderPrepared {
        commit: None,
        folder: main_folder(),
        issue: issue(key),
    }
}

fn author_started(agent: &str, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: Some(main_folder()),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

fn ended(agent: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Ended,
        lost: false,
    }
}

/// ankh#3's pull request approved with passing checks: it merges next.
fn to_merging() -> [Event; 3] {
    [
        Event::PullRequestReady {
            issue: issue("3"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("3"),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue("3"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
    ]
}

/// How ankh#3 finishes: merged by the loop, or closed in its tracker, as when
/// a person merges its pull request on the code host.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Finish {
    Merged,
    Closed,
}

impl Finish {
    fn event(self) -> Event {
        match self {
            Self::Merged => Event::Merged {
                snapshot: None,
                commit: None,
                issue: issue("3"),
                repo: None,
            },
            Self::Closed => Event::IssueSynced {
                labels: None,
                issue: issue("3"),
                title: "Mend clock 3".into(),
                milestone: Some(MilestoneId::new("Clocks")),
                depends_on: Vec::new(),
                order: 1,
                from_outside: false,
                closed: true,
            },
        }
    }

    /// What finishing ankh#3 asks for with `author` still running.
    fn effects(self, author: Option<&str>) -> Vec<Effect> {
        let close = (self == Self::Merged).then(|| Effect::Close { issue: issue("3") });
        let stop = author.map(|a| Effect::StopAgent {
            agent: AgentId::new(a),
        });
        close
            .into_iter()
            .chain(stop)
            .chain([Effect::ReleaseFolder {
                folder: main_folder(),
            }])
            .collect()
    }
}

fn back() -> Effect {
    Effect::SwitchBack {
        machine: MachineId::new("morpork"),
        path: PATH.into(),
    }
}

fn finished() -> Event {
    Event::SwitchBackFinished {
        machine: MachineId::new("morpork"),
        path: PATH.into(),
    }
}

/// ankh#4 is given the main folder: its preparation is asked for.
fn prepare_4() -> Effect {
    Effect::Prepare {
        issue: issue("4"),
        folder: main_folder(),
    }
}

/// The switch backs and preparations among `effects`.
fn folder_work(effects: &[Effect]) -> Vec<&Effect> {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::SwitchBack { .. } | Effect::Prepare { .. }))
        .collect()
}

fn status(w: &World) -> String {
    crate::text::text(w, &BTreeMap::new())
}

/// ankh#3 holds the main folder, prepared for it when `prepared`, with an
/// author started in it when `author`; ankh#4 is ready and waits for it.
fn worked(prepared_for_3: bool, author: bool) -> (World, Vec<Event>) {
    let mut log = setup();
    log.extend(ready_issue("3", 1));
    if prepared_for_3 {
        log.push(prepared("3"));
    }
    if author {
        log.push(author_started("author-1", "3"));
    }
    log.extend(ready_issue("4", 2));
    let (w, _) = World::replay(&log);
    assert_eq!(w.folders[&main_folder()].holder, Some(issue("3")));
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    (w, log)
}

#[test]
fn a_main_folder_never_prepared_for_the_issue_is_not_switched_back_on_a_close_or_a_merge() {
    let (mut w, _) = worked(false, false);
    assert_eq!(
        w.apply(&Finish::Closed.event()),
        [
            Effect::ReleaseFolder {
                folder: main_folder()
            },
            prepare_4()
        ]
    );
    assert_eq!(w.folders[&main_folder()].switch_back, None);
    assert_eq!(folder_work(&w.missing().start), [&prepare_4()]);

    for finish in [Finish::Merged, Finish::Closed] {
        let (mut w, _) = worked(false, true);
        if finish == Finish::Merged {
            for e in to_merging() {
                w.apply(&e);
            }
        }
        assert_eq!(
            w.apply(&finish.event()),
            finish.effects(Some("author-1")),
            "{finish:?}"
        );
        assert_eq!(w.apply(&ended("author-1")), [prepare_4()], "{finish:?}");
        assert_eq!(w.folders[&main_folder()].switch_back, None);
        assert!(!status(&w).contains("Switching back"), "{}", status(&w));
    }
}

#[test]
fn a_main_folder_is_switched_back_once_its_author_has_ended_and_given_out_only_after() {
    for finish in [Finish::Merged, Finish::Closed] {
        let (mut w, mut log) = worked(true, true);
        if finish == Finish::Merged {
            for e in to_merging() {
                log.push(e.clone());
                w.apply(&e);
            }
        }
        log.push(finish.event());
        assert_eq!(
            w.apply(&finish.event()),
            finish.effects(Some("author-1")),
            "{finish:?}"
        );
        assert_eq!(w.issues[&issue("3")].stage, Stage::Done);
        assert_eq!(w.folders[&main_folder()].switch_back, Some(issue("3")));
        assert_eq!(folder_work(&w.missing().start), Vec::<&Effect>::new());
        assert!(
            status(&w).contains(
                "Switching back\n  folder ankh/main (ankh): switches back to its default branch \
                 after ankh#3 once author-1 has ended\n"
            ),
            "{}",
            status(&w)
        );

        log.push(ended("author-1"));
        assert_eq!(w.apply(&ended("author-1")), [back()], "{finish:?}");
        assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
        assert_eq!(w.folders[&main_folder()].holder, None);
        let order = Event::IssueSynced {
            labels: None,
            issue: issue("5"),
            title: "Mend clock 5".into(),
            milestone: Some(MilestoneId::new("Elsewhere")),
            depends_on: Vec::new(),
            order: 5,
            from_outside: false,
            closed: false,
        };
        log.push(order.clone());
        assert_eq!(w.apply(&order), [], "{finish:?}");
        assert_eq!(folder_work(&w.missing().start), [&back()]);
        let (replayed, _) = World::replay(&log);
        assert_eq!(replayed, w);
        assert_eq!(folder_work(&replayed.missing().start), [&back()]);
        assert!(
            status(&w).contains(
                "  folder ankh/main (ankh): switching back to its default branch after ankh#3\n"
            ),
            "{}",
            status(&w)
        );

        assert_eq!(w.apply(&finished()), [prepare_4()], "{finish:?}");
        assert_eq!(w.folders[&main_folder()].switch_back, None);
        assert_eq!(folder_work(&w.missing().start), [&prepare_4()]);
        assert!(!status(&w).contains("Switching back"), "{}", status(&w));
    }
}

#[test]
fn with_no_agent_left_in_it_a_main_folder_is_switched_back_in_the_batch_that_finishes_its_issue() {
    let (mut w, _) = worked(true, false);
    let mut want = Finish::Closed.effects(None);
    want.push(back());
    assert_eq!(w.apply(&Finish::Closed.event()), want);
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    assert_eq!(w.apply(&finished()), [prepare_4()]);
}

#[test]
fn a_main_folder_that_leaves_or_moves_before_its_switch_back_is_not_switched_back() {
    let (mut w, _) = worked(true, true);
    w.apply(&Finish::Closed.event());
    w.apply(&Event::FolderRemoved {
        folder: main_folder(),
    });
    assert_eq!(w.apply(&ended("author-1")), []);
    assert!(!w.folders.contains_key(&main_folder()));

    let (mut w, _) = worked(true, true);
    w.apply(&Finish::Closed.event());
    let moved = Event::FolderAdded {
        folder: main_folder(),
        project: ProjectId::new("ankh"),
        machine: MachineId::new("morpork"),
        path: "/home/vimes/src/ankh".into(),
        kind: FolderKind::Main,
    };
    assert_eq!(w.apply(&moved), []);
    assert_eq!(w.folders[&main_folder()].switch_back, None);
    assert_eq!(w.apply(&ended("author-1")), [prepare_4()]);
}
