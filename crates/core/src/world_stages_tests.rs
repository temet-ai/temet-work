//! A group does only the stages its `does` names (decision 127), and an author
//! starts in a worktree or a person's own checkout only once it is prepared for
//! its issue: which agents each kind of group starts over an issue's run from
//! new to merged, why an issue whose next stage no group does waits, which
//! folder an author may be given, and what is left to do once an issue merges.

use std::collections::VecDeque;

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, DecisionId, GroupId, MachineId, MilestoneId};
use crate::model::{Decision, DecisionKind, FolderKind, Plan, Step};

/// A group that only refines and plans.
const PLANNING: &[Step] = &[Step::Refine];
/// A group that builds: it authors, reviews and arbitrates.
const BUILD: &[Step] = &[Step::Author, Step::Review, Step::Arbitrate];
/// A group that only researches.
const RESEARCH: &[Step] = &[Step::Investigate];
/// A group that does the four stages of an issue.
const FOUR: &[Step] = &[Step::Refine, Step::Author, Step::Review, Step::Arbitrate];

fn rota(key: &str) -> IssueId {
    IssueId::new("rota", key)
}

fn project() -> Event {
    Event::ProjectAdded {
        project: ProjectId::new("rota"),
        tracker: "fake".into(),
        name: "ankh-morpork/rota".into(),
        code_host: None,
        repo: None,
    }
}

/// Group `id` over rota's milestone Next, doing `does`, refining two at once.
fn group(id: &str, does: &[Step]) -> Event {
    Event::GroupCreated {
        group: GroupId::new(id),
        name: format!("The {id}"),
        projects: vec![ProjectId::new("rota")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Next")],
        refining_at_once: 2,
        model: None,
        queue_low: Some(5),
        investigate_every: None,
        does: Some(does.to_vec()),
        agents: Default::default(),
    }
}

/// Work folder `id` of rota on morpork, at `/srv/rota/<id>`, of `kind`.
fn folder(id: &str, kind: FolderKind) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ProjectId::new("rota"),
        machine: MachineId::new("morpork"),
        path: format!("/srv/rota/{id}"),
        kind,
    }
}

/// A git worktree of the person's checkout of rota, which temet-work prepares.
fn worktree() -> FolderKind {
    FolderKind::Worktree {
        checkout: "/srv/rota".into(),
    }
}

/// rota#`key`, in milestone Next.
fn sync(key: &str) -> Event {
    Event::IssueSynced {
        issue: rota(key),
        title: format!("Light lamp {key}"),
        milestone: Some(MilestoneId::new("Next")),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        closed: false,
    }
}

fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: rota(key),
        plan: Plan::default(),
    }
}

/// The daemon in miniature: it applies each event, and reports what the parts
/// would for what the event led to: an agent started for each start, a folder
/// prepared for each preparation, an agent ended for each stop, a switch back
/// finished for each switch back. A review with
/// no reviewer running starts one from the group that reviews the issue, as the
/// part that starts agents does.
struct Run {
    w: World,
    /// Each agent started, as the group that started it and its role.
    started: Vec<(GroupId, Role)>,
    /// Every effect asked for, in order, with those the reports led to.
    log: Vec<Effect>,
}

impl Run {
    fn new(events: &[Event]) -> Self {
        let mut run = Self {
            w: World::default(),
            started: Vec::new(),
            log: Vec::new(),
        };
        for e in events {
            run.apply(e.clone());
        }
        run
    }

    /// Applies `event` and what the parts report for what it leads to; returns
    /// the effects `event` itself led to.
    fn apply(&mut self, event: Event) -> Vec<Effect> {
        let first = self.w.apply(&event);
        let mut reported = VecDeque::new();
        self.carry_out(&first, &mut reported);
        while let Some(e) = reported.pop_front() {
            let effects = self.w.apply(&e);
            self.carry_out(&effects, &mut reported);
        }
        first
    }

    fn carry_out(&mut self, effects: &[Effect], reported: &mut VecDeque<Event>) {
        self.log.extend_from_slice(effects);
        for effect in effects {
            match effect {
                Effect::StartAgent {
                    group,
                    role,
                    issue,
                    folder,
                } => reported.push_back(self.start(group, *role, Some(issue), folder.clone())),
                Effect::StartReview { issue, .. }
                    if self.w.running(issue, Role::Reviewer).is_none() =>
                {
                    let group = self
                        .w
                        .issues
                        .get(issue)
                        .and_then(|i| self.w.stage_group(i, Step::Review))
                        .expect("a group reviews it");
                    reported.push_back(self.start(&group, Role::Reviewer, Some(issue), None));
                }
                Effect::Investigate { group } => {
                    self.started.push((group.clone(), Role::Investigator));
                }
                Effect::Prepare { issue, folder } => reported.push_back(Event::FolderPrepared {
                    commit: None,
                    folder: folder.clone(),
                    issue: issue.clone(),
                }),
                Effect::StopAgent { agent } => reported.push_back(Event::AgentChanged {
                    agent: agent.clone(),
                    state: AgentState::Ended,
                    lost: false,
                }),
                Effect::SwitchBack { machine, path } => {
                    reported.push_back(Event::SwitchBackFinished {
                        machine: machine.clone(),
                        path: path.clone(),
                    });
                }
                _ => {}
            }
        }
    }

    fn start(
        &mut self,
        group: &GroupId,
        role: Role,
        issue: Option<&IssueId>,
        folder: Option<FolderId>,
    ) -> Event {
        self.started.push((group.clone(), role));
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(format!("{}-{}", role.name(), self.started.len())),
            group: group.clone(),
            role,
            issue: issue.cloned(),
            folder,
            machine: MachineId::new("morpork"),
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        }
    }

    /// Takes rota#`key` from new to merged: its refiner plans it, its author
    /// opens pull request 7, CI passes, the reviewer blocks the one round it
    /// has, the arbiter approves and it merges. Returns what the merge led to.
    fn new_to_merged(&mut self, key: &str) -> Vec<Effect> {
        self.apply(Event::SettingSet {
            scope: Scope::Task(rota(key)),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(1),
            by: "person".into(),
        });
        self.apply(sync(key));
        self.apply(planned(key));
        self.apply(Event::PullRequestReady {
            issue: rota(key),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.apply(Event::ChecksFinished {
            issue: rota(key),
            passed: true,
            failing: vec![],
        });
        self.apply(Event::ReviewFinished {
            issue: rota(key),
            round: 1,
            verdict: Verdict::Block {
                points: vec!["the wick is untrimmed".into()],
            },
            failed: None,
            open: None,
        });
        assert_eq!(
            self.w.issues[&rota(key)].stage,
            Stage::Arbitration { round: 1 }
        );
        let arbiter = self
            .w
            .running(&rota(key), Role::Arbiter)
            .expect("an arbiter")
            .id
            .clone();
        self.apply(Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: rota(key),
                by: arbiter,
                kind: DecisionKind::Ruling { approve: true },
                question: "Is a trimmed wick enough?".into(),
                options: vec!["merge".into(), "fix first".into()],
                chosen: 0,
                reason: "the lamp lights".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        assert_eq!(self.w.issues[&rota(key)].stage, Stage::Merging);
        let merged = self.apply(Event::Merged {
            issue: rota(key),
            repo: None,
        });
        assert_eq!(self.w.issues[&rota(key)].stage, Stage::Done);
        merged
    }

    /// The agents of each role that `group` started.
    fn by(&self, group: &str) -> Vec<Role> {
        self.started
            .iter()
            .filter(|(g, _)| g.0 == group)
            .map(|(_, role)| *role)
            .collect()
    }
}

const FOUR_ROLES: [Role; 4] = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter];

#[test]
fn a_planning_group_refines_and_a_build_group_authors_reviews_and_arbitrates() {
    let mut run = Run::new(&[
        project(),
        group("planning", PLANNING),
        group("build", BUILD),
        folder("f1", FolderKind::Clone),
    ]);
    run.new_to_merged("12");
    assert_eq!(run.by("planning"), [Role::Refiner]);
    assert_eq!(
        run.by("build"),
        [Role::Author, Role::Reviewer, Role::Arbiter]
    );
    // The build group holds the issue from its author on.
    assert_eq!(run.w.issues[&rota("12")].group, Some(GroupId::new("build")));
}

#[test]
fn a_build_group_never_takes_a_new_issue_to_refine() {
    let mut run = Run::new(&[
        project(),
        group("build", BUILD),
        folder("f1", FolderKind::Clone),
    ]);
    let effects = run.apply(sync("12"));
    assert_eq!(effects, []);
    let i = &run.w.issues[&rota("12")];
    assert_eq!((i.stage, i.group.clone()), (Stage::New, None));
    assert!(run.started.is_empty(), "{:?}", run.started);
    assert!(run.w.missing().start.is_empty());
    assert_eq!(
        run.w.waits(i).as_deref(),
        Some("no group refines rota's Next issues")
    );
    // Its queue counts no new issue it will never take.
    assert_eq!(run.w.queue(&run.w.groups[&GroupId::new("build")]), 0);
    // A planning group takes it; the build group then authors it.
    run.apply(group("planning", PLANNING));
    run.apply(planned("12"));
    assert_eq!(
        run.started,
        [
            (GroupId::new("planning"), Role::Refiner),
            (GroupId::new("build"), Role::Author)
        ]
    );
}

#[test]
fn a_group_doing_the_four_stages_starts_every_agent_of_the_run_and_no_investigator() {
    let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", worktree())]);
    run.new_to_merged("12");
    assert_eq!(run.by("core"), FOUR_ROLES);
    assert_eq!(run.started.len(), 4, "{:?}", run.started);
    // It does not investigate, however short its queue.
    assert_eq!(run.w.investigation_events(1_795_784_700_000, true), []);
}

#[test]
fn a_research_group_starts_investigators_only_and_counts_every_open_issue_of_its_scope() {
    let mut run = Run::new(&[
        project(),
        group("core", FOUR),
        group("research", RESEARCH),
        folder("f1", FolderKind::Clone),
    ]);
    run.new_to_merged("12");
    assert_eq!(run.by("core"), FOUR_ROLES);
    assert_eq!(run.by("research"), []);
    // Its queue is the open issues of rota's Next, whichever group holds them:
    // here the two core refines.
    run.apply(sync("13"));
    run.apply(sync("14"));
    let research = run.w.groups[&GroupId::new("research")].clone();
    assert_eq!(run.w.queue(&research), 2);
    assert!(
        run.w
            .issues
            .values()
            .filter(|i| i.stage != Stage::Done)
            .all(|i| i.group == Some(GroupId::new("core")))
    );
    // Only it starts an investigation: its queue of 2 is below 5.
    let due = run.w.investigation_events(1_795_784_700_000, true);
    assert!(
        matches!(due.as_slice(), [Event::InvestigationStarted { group, .. }] if group.0 == "research"),
        "{due:?}"
    );
    for event in due {
        run.apply(event);
    }
    assert_eq!(run.by("research"), [Role::Investigator]);
    assert_eq!(run.by("core").len(), 6, "two more refiners");
}

#[test]
fn an_issue_whose_next_stage_no_group_does_says_why_it_waits() {
    let mut run = Run::new(&[
        project(),
        group("planning", PLANNING),
        folder("f1", FolderKind::Clone),
    ]);
    run.apply(sync("12"));
    let waits = |run: &Run, key: &str| run.w.waits(&run.w.issues[&rota(key)]);
    assert_eq!(waits(&run, "12"), None, "planning refines it");
    run.apply(planned("12"));
    let i = &run.w.issues[&rota("12")];
    assert_eq!(
        (i.stage, i.group.clone()),
        (Stage::Ready, Some(GroupId::new("planning")))
    );
    assert_eq!(
        waits(&run, "12").as_deref(),
        Some("no group authors rota's Next issues")
    );
    // The free folder is not given: no group authors it.
    assert_eq!(run.started, [(GroupId::new("planning"), Role::Refiner)]);
    assert!(run.w.missing().start.is_empty());
    // An issue in no milestone says so.
    run.apply(Event::IssueSynced {
        issue: rota("13"),
        title: "Oil the hinges".into(),
        milestone: None,
        depends_on: vec![],
        order: 13,
        closed: false,
    });
    assert_eq!(
        waits(&run, "13").as_deref(),
        Some("no group refines rota's issues with no milestone")
    );
    // A group that refines and authors but does not review: its pull request
    // waits for a reviewer no group starts.
    let mut run = Run::new(&[
        project(),
        group("makers", &[Step::Refine, Step::Author]),
        folder("f1", FolderKind::Clone),
    ]);
    run.apply(sync("12"));
    run.apply(planned("12"));
    let mut effects = run.apply(Event::PullRequestReady {
        issue: rota("12"),
        pull: Some("7".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    effects.extend(run.apply(Event::ChecksFinished {
        issue: rota("12"),
        passed: true,
        failing: vec![],
    }));
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StartReview { .. })),
        "{effects:?}"
    );
    assert_eq!(
        waits(&run, "12").as_deref(),
        Some("no group reviews rota's Next issues")
    );
    assert_eq!(run.by("makers"), [Role::Refiner, Role::Author]);
    assert!(
        !run.w
            .missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::StartReview { .. } | Effect::StartAgent { .. }))
    );
}

#[test]
fn a_held_path_is_never_given_to_a_second_issue() {
    let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", worktree())]);
    for key in ["12", "13"] {
        run.apply(sync(key));
    }
    run.apply(planned("12"));
    run.apply(planned("13"));
    let holder = |run: &Run, f: &str| run.w.folders[&FolderId::new(f)].holder.clone();
    assert_eq!(holder(&run, "f1"), Some(rota("12")));
    assert_eq!(run.w.issues[&rota("13")].stage, Stage::Ready);
    // The same path listed again under another name, as a configuration that
    // moved a worktree may leave: not free while rota#12 holds it.
    let again = Event::FolderAdded {
        folder: FolderId::new("f2"),
        project: ProjectId::new("rota"),
        machine: MachineId::new("morpork"),
        path: "/srv/rota/f1/".into(),
        kind: worktree(),
    };
    let effects = run.apply(again);
    assert_eq!(effects, []);
    assert_eq!(holder(&run, "f2"), None);
    assert_eq!(run.w.issues[&rota("13")].stage, Stage::Ready);
    assert!(
        !run.w.missing().start.iter().any(
            |e| matches!(e, Effect::StartAgent { issue, .. } | Effect::Prepare { issue, .. } if issue == &rota("13"))
        )
    );
    // Once rota#12 merges and its author has ended, rota#13 takes the path,
    // prepared again for it, and still only one issue holds it.
    run.apply(Event::PullRequestReady {
        issue: rota("12"),
        pull: Some("7".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    run.apply(Event::ChecksFinished {
        issue: rota("12"),
        passed: true,
        failing: vec![],
    });
    let before = run.started.len();
    let mut effects = run.apply(Event::ReviewFinished {
        issue: rota("12"),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    effects.extend(run.apply(Event::Merged {
        issue: rota("12"),
        repo: None,
    }));
    assert_eq!(holder(&run, "f1"), Some(rota("13")));
    assert_eq!(holder(&run, "f2"), None);
    assert_eq!(
        run.started[before..],
        [(GroupId::new("core"), Role::Author)]
    );
    let held: Vec<&FolderId> = run
        .w
        .folders
        .values()
        .filter(|f| f.holder.is_some())
        .map(|f| &f.id)
        .collect();
    assert_eq!(held, [&FolderId::new("f1")]);
}

#[test]
fn an_author_starts_in_a_worktree_or_main_folder_only_once_it_is_prepared_for_its_issue() {
    for kind in [worktree(), FolderKind::Main] {
        let (mut w, _) = World::replay(&[
            project(),
            group("core", FOUR),
            folder("f1", kind.clone()),
            sync("12"),
        ]);
        let effects = w.apply(&planned("12"));
        let prepare = Effect::Prepare {
            issue: rota("12"),
            folder: FolderId::new("f1"),
        };
        assert!(effects.contains(&prepare), "{kind:?}: {effects:?}");
        assert!(
            !effects
                .iter()
                .any(|e| matches!(e, Effect::StartAgent { .. })),
            "{kind:?}: {effects:?}"
        );
        let i = &w.issues[&rota("12")];
        assert_eq!(
            (i.stage, i.folder.clone()),
            (Stage::Working, Some(FolderId::new("f1")))
        );
        // Each batch asks again until it is prepared, and starts no author.
        assert_eq!(
            w.missing().start,
            std::slice::from_ref(&prepare),
            "{kind:?}"
        );
        // A report for another issue is history.
        assert_eq!(
            w.apply(&Event::FolderPrepared {
                commit: None,
                folder: FolderId::new("f1"),
                issue: rota("99"),
            }),
            []
        );
        assert_eq!(w.folders[&FolderId::new("f1")].prepared, None);
        let author = Effect::StartAgent {
            group: GroupId::new("core"),
            role: Role::Author,
            issue: rota("12"),
            folder: Some(FolderId::new("f1")),
        };
        assert_eq!(
            w.apply(&Event::FolderPrepared {
                commit: None,
                folder: FolderId::new("f1"),
                issue: rota("12"),
            }),
            std::slice::from_ref(&author),
            "{kind:?}"
        );
        // An author that ends is replaced at once: the folder is still prepared.
        let mut run = Run {
            w,
            started: vec![],
            log: vec![],
        };
        let started = run.start(
            &GroupId::new("core"),
            Role::Author,
            Some(&rota("12")),
            Some(FolderId::new("f1")),
        );
        run.apply(started);
        run.apply(Event::AgentChanged {
            agent: AgentId::new("author-1"),
            state: AgentState::Ended,
            lost: false,
        });
        assert_eq!(
            run.w.missing().start,
            [author],
            "{kind:?}: {:?}",
            run.w.agents
        );
    }
    // A clone a person made, from an older log, is not prepared.
    let (mut w, _) = World::replay(&[
        project(),
        group("core", FOUR),
        folder("f1", FolderKind::Clone),
        sync("12"),
    ]);
    let effects = w.apply(&planned("12"));
    assert!(
        effects.contains(&Effect::StartAgent {
            group: GroupId::new("core"),
            role: Role::Author,
            issue: rota("12"),
            folder: Some(FolderId::new("f1")),
        }),
        "{effects:?}"
    );
    assert!(
        !effects.iter().any(|e| matches!(e, Effect::Prepare { .. })),
        "{effects:?}"
    );
}

#[test]
fn from_merge_to_done_the_only_effects_are_the_close_the_release_and_a_main_folders_switch_back() {
    for kind in [FolderKind::Clone, worktree(), FolderKind::Main] {
        let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", kind.clone())]);
        let merged = run.new_to_merged("12");
        // Apart from stopping the issue's own author and reviewer, which still
        // run: no deploy, no verify, no command after the merge.
        let stops: Vec<Effect> = merged
            .iter()
            .filter(|e| matches!(e, Effect::StopAgent { .. }))
            .cloned()
            .collect();
        let stopped: Vec<Role> = stops
            .iter()
            .filter_map(|e| match e {
                Effect::StopAgent { agent } => Some(run.w.agents[agent].role),
                _ => None,
            })
            .collect();
        assert_eq!(stopped, [Role::Author, Role::Reviewer], "{kind:?}");
        let close = Effect::Close { issue: rota("12") };
        let release = Effect::ReleaseFolder {
            folder: FolderId::new("f1"),
        };
        let want: Vec<Effect> = std::iter::once(close)
            .chain(stops.iter().cloned())
            .chain([release])
            .collect();
        assert_eq!(merged, want, "{kind:?}");
        // A main folder prepared for the issue is switched back once, after its
        // author's end is reported, never beside the stop.
        let back = Effect::SwitchBack {
            machine: MachineId::new("morpork"),
            path: "/srv/rota/f1".into(),
        };
        let backs: Vec<usize> = (0..run.log.len()).filter(|i| run.log[*i] == back).collect();
        if kind == FolderKind::Main {
            let author_stop = run
                .log
                .iter()
                .position(|e| *e == stops[0])
                .expect("stopped");
            assert!(
                matches!(backs.as_slice(), [b] if *b > author_stop),
                "{:?}",
                run.log
            );
        } else {
            assert_eq!(backs, Vec::<usize>::new(), "{kind:?}");
        }
        // The folder is free, prepared for no issue, and owes nothing.
        let f = &run.w.folders[&FolderId::new("f1")];
        assert_eq!(
            (f.holder.clone(), f.prepared.clone(), f.switch_back.clone()),
            (None, None, None)
        );
        // The tracker's close that follows the loop's own merge changes nothing.
        assert_eq!(run.apply(closed("12")), [], "{kind:?}");
    }
}

/// The tracker's report that rota#`key` is closed.
fn closed(key: &str) -> Event {
    Event::IssueSynced {
        issue: rota(key),
        title: format!("Light lamp {key}"),
        milestone: Some(MilestoneId::new("Next")),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        closed: true,
    }
}

#[test]
fn a_close_in_the_tracker_switches_a_main_folder_back_as_the_loops_own_merge_does() {
    for kind in [FolderKind::Clone, worktree(), FolderKind::Main] {
        let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", kind.clone())]);
        run.apply(sync("12"));
        run.apply(planned("12"));
        run.apply(Event::PullRequestReady {
            issue: rota("12"),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        // CI passes, and the reviewer starts.
        run.apply(Event::ChecksFinished {
            issue: rota("12"),
            passed: true,
            failing: vec![],
        });
        assert_eq!(
            run.w.issues[&rota("12")].stage,
            Stage::InReview { round: 1 },
            "{kind:?}"
        );
        // A person merges pull request 7 on the code host, and its tracker
        // closes the issue: the loop never merged it.
        let before = run.log.len();
        let effects = run.apply(closed("12"));
        assert_eq!(run.w.issues[&rota("12")].stage, Stage::Done, "{kind:?}");
        let stops: Vec<Effect> = effects
            .iter()
            .filter(|e| matches!(e, Effect::StopAgent { .. }))
            .cloned()
            .collect();
        assert_eq!(stops.len(), 2, "the author and the reviewer: {effects:?}");
        let release = Effect::ReleaseFolder {
            folder: FolderId::new("f1"),
        };
        let want: Vec<Effect> = stops.iter().cloned().chain([release]).collect();
        assert_eq!(effects, want, "{kind:?}");
        // The switch back follows the author's end, once.
        let back = Effect::SwitchBack {
            machine: MachineId::new("morpork"),
            path: "/srv/rota/f1".into(),
        };
        let backs = run.log[before..].iter().filter(|e| **e == back).count();
        assert_eq!(backs, usize::from(kind == FolderKind::Main), "{kind:?}");
        let f = &run.w.folders[&FolderId::new("f1")];
        assert_eq!(
            (f.holder.clone(), f.prepared.clone(), f.switch_back.clone()),
            (None, None, None)
        );
    }
}
