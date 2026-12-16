//! A group does only the stages its `does` names, and an author starts in a
//! worktree or a person's own checkout only once it is prepared for its issue.

use crate::command::Commands as _;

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
        labels: None,
        issue: rota(key),
        title: format!("Light lamp {key}"),
        milestone: Some(MilestoneId::new("Next")),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed: false,
    }
}

fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: rota(key),
        plan: Plan::default(),
    }
}

/// The daemon in miniature: it applies each event and reports what the parts
/// would for each effect, and starts a reviewer from the reviewing group for a
/// review with none running.
struct Run {
    w: World,
    events: Vec<Event>,
    /// Each agent started, as the group that started it and its role.
    started: Vec<(GroupId, Role)>,
    /// Every effect asked for, in order, with those the reports led to.
    log: Vec<Effect>,
}

impl Run {
    fn new(events: &[Event]) -> Self {
        let mut run = Self {
            w: World::default(),
            events: Vec::new(),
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
        self.events.push(event);
        let mut reported = VecDeque::new();
        self.carry_out(&first, &mut reported);
        while let Some(e) = reported.pop_front() {
            let effects = self.w.apply(&e);
            self.events.push(e);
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
                Effect::RemoveWorktree { folder, .. } => {
                    reported.push_back(Event::WorktreeRemoved {
                        folder: folder.clone(),
                    });
                }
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
            fresh: None,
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
            on_main: Vec::new(),
        });
        self.apply(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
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
        assert_eq!(
            crate::text::issue_stage(&self.w, &self.w.issues[&rota(key)]),
            "review, round 1, with the arbiter"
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
            snapshot: None,
            commit: None,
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
fn groups_start_only_the_stages_they_cover_and_explain_gaps() {
    a_planning_group_refines_and_a_build_group_authors_reviews_and_arbitrates();
    a_build_group_never_takes_a_new_issue_to_refine();
    a_group_doing_the_four_stages_starts_every_agent_of_the_run_and_no_investigator();
    a_research_group_starts_investigators_only_and_counts_every_open_issue_of_its_scope();
    an_issue_whose_next_stage_no_group_does_says_why_it_waits();
}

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
    assert_eq!(run.w.issues[&rota("12")].group, Some(GroupId::new("build")));
}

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
    assert_eq!(run.w.queue(&run.w.groups[&GroupId::new("build")]), 0);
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

fn a_group_doing_the_four_stages_starts_every_agent_of_the_run_and_no_investigator() {
    let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", worktree())]);
    run.new_to_merged("12");
    assert_eq!(run.by("core"), FOUR_ROLES);
    assert_eq!(run.started.len(), 4, "{:?}", run.started);
    assert_eq!(run.w.investigation_events(1_795_784_700_000, true), []);
}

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
    assert_eq!(run.started, [(GroupId::new("planning"), Role::Refiner)]);
    assert!(run.w.missing().start.is_empty());
    run.apply(Event::IssueSynced {
        labels: None,
        issue: rota("13"),
        title: "Oil the hinges".into(),
        milestone: None,
        depends_on: vec![],
        order: 13,
        from_outside: false,
        closed: false,
    });
    assert_eq!(
        waits(&run, "13").as_deref(),
        Some("no group refines rota's issues with no milestone")
    );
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
        on_main: Vec::new(),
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
fn worktree_and_main_folders_are_exclusive_and_prepared_before_start() {
    a_held_path_is_never_given_to_a_second_issue();
    an_author_starts_in_a_worktree_or_main_folder_only_once_it_is_prepared_for_its_issue();
}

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
        on_main: Vec::new(),
    });
    let before = run.started.len();
    let mut effects = run.apply(Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: rota("12"),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    effects.extend(run.apply(Event::Merged {
        snapshot: None,
        commit: None,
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
        assert_eq!(
            w.missing().start,
            std::slice::from_ref(&prepare),
            "{kind:?}"
        );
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
        let mut run = Run {
            w,
            events: vec![],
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
fn merge_and_tracker_closure_release_the_checkout() {
    from_merge_to_done_the_only_effects_are_the_close_the_release_and_a_main_folders_switch_back();
    a_close_in_the_tracker_switches_a_main_folder_back_as_the_loops_own_merge_does();
}

fn from_merge_to_done_the_only_effects_are_the_close_the_release_and_a_main_folders_switch_back() {
    for kind in [FolderKind::Clone, worktree(), FolderKind::Main] {
        let mut run = Run::new(&[project(), group("core", FOUR), folder("f1", kind.clone())]);
        let merged = run.new_to_merged("12");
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
        let f = &run.w.folders[&FolderId::new("f1")];
        assert_eq!(
            (f.holder.clone(), f.prepared.clone(), f.switch_back.clone()),
            (None, None, None)
        );
        assert_eq!(run.apply(closed("12")), [], "{kind:?}");
    }
}

/// The tracker's report that rota#`key` is closed.
fn closed(key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: rota(key),
        title: format!("Light lamp {key}"),
        milestone: Some(MilestoneId::new("Next")),
        depends_on: vec![],
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed: true,
    }
}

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
        run.apply(Event::ChecksFinished {
            issue: rota("12"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        assert_eq!(
            run.w.issues[&rota("12")].stage,
            Stage::InReview { round: 1 },
            "{kind:?}"
        );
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

#[test]
fn parallel_stages_follow_after_and_rewind_descendants() {
    use crate::Command;
    let id = rota("12");
    let ready = Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("7".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    };
    let pass_ci = Event::ChecksFinished {
        issue: id.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    };
    let approve = Command::Review {
        issue: id.clone(),
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
    };
    let revise = Command::Review {
        issue: id.clone(),
        verdict: Verdict::Block {
            points: vec!["The lock sticks.".into()],
        },
        failed: vec![1],
        open: vec![],
    };
    let launch_count = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Effect::StartAgent {
                        role: Role::Reviewer,
                        ..
                    } | Effect::StartReview { .. }
                )
            })
            .count()
    };
    let merge_count = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|e| matches!(e, Effect::Merge { .. }))
            .count()
    };
    let reviewer = |run: &Run, stage: &str| {
        run.w
            .running_for(&id, Role::Reviewer, Some(stage), None)
            .unwrap()
            .id
            .clone()
    };
    let submit = |run: &mut Run, agent: &AgentId, command: &Command| {
        let events = run.w.events(Some(agent), command).unwrap();
        events
            .into_iter()
            .flat_map(|e| run.apply(e))
            .collect::<Vec<_>>()
    };
    let replay = |run: &Run| {
        let (restored, _) = World::replay(&run.events);
        assert_eq!(restored.issues[&id].flow, run.w.issues[&id].flow);
        assert_eq!(restored.active_stages(&id), run.w.active_stages(&id));
    };
    for case in [
        "pass",
        "passed sibling",
        "new head",
        "new head while running",
        "running sibling",
        "final fix",
        "interleaved",
        "alongside author",
        "approve during fix",
        "approve after fix",
    ] {
        let mut file = crate::flow::tests::PARALLEL.to_owned();
        if case == "final fix" {
            file = file.replace("rounds = 2", "rounds = 1");
        }
        if case == "interleaved" {
            file = file
                .replace("[\"vimes\"]", "[\"vimes\", \"angua\"]")
                .replace("[\"carrot\"]", "[\"carrot\", \"angua\"]");
        }
        let independent = matches!(case, "approve during fix" | "approve after fix");
        if independent {
            file = file.replace(
                "name = \"review\"\nafter = \"implement\"",
                "name = \"review\"\nafter = \"plan\"",
            );
        }
        if case == "alongside author" {
            file = r#"
[[stage]]
name = "plan"
[[stage]]
name = "security"
after = "plan"
reviewers = ["vimes"]
[[stage]]
name = "implement"
after = "plan"
checkout = "worktree"
[[stage]]
name = "review"
after = "plan"
reviewers = ["carrot"]
[[stage]]
name = "merge"
after = ["security", "implement", "review"]
merge = "squash"
"#
            .to_owned();
        }
        let mut run = Run::new(&[
            Event::LoopRulesChanged,
            project(),
            group("watch", FOUR),
            folder("f1", FolderKind::Clone),
            Event::ProjectFileRead {
                project: id.project.clone(),
                commit: "abc123".into(),
                text: None,
                briefs: BTreeMap::from([
                    (crate::flow::FILE.into(), file),
                    (
                        crate::flow::Facts::default().agent_path("vimes"),
                        "Inspect the key.".into(),
                    ),
                    (
                        crate::flow::Facts::default().agent_path("carrot"),
                        "Inspect the wick.".into(),
                    ),
                ]),
            },
            sync("12"),
            Event::StageEntered {
                issue: id.clone(),
                stage: "plan".into(),
                source_note: None,
            },
            Event::PlanWritten {
                issue: id.clone(),
                plan: Plan {
                    checks: vec![crate::model::Check::new("Lock turns", "Turn the key")],
                    ..Default::default()
                },
            },
        ]);
        if independent || case == "alongside author" {
            assert_eq!(run.w.issues[&id].stage, Stage::Working, "{case}");
            assert_eq!(
                run.started
                    .iter()
                    .filter(|(_, r)| *r == Role::Author)
                    .count(),
                1,
                "{case}"
            );
            assert_eq!(
                launch_count(&run.log),
                if independent { 1 } else { 2 },
                "{case}"
            );
            assert_eq!(launch_count(&run.w.missing().start), 0, "{case}");
            assert!(
                run.w.waiting_on(&run.w.agents[&reviewer(&run, "review")]),
                "{case}"
            );
        }
        if case == "alongside author" {
            assert_eq!(
                run.w
                    .active_stages(&id)
                    .iter()
                    .map(|p| p.stage.as_str())
                    .collect::<Vec<_>>(),
                ["security", "implement", "review"]
            );
            for name in ["security", "review"] {
                let agent = reviewer(&run, name);
                let effects = submit(&mut run, &agent, &approve);
                assert_eq!(
                    (merge_count(&effects), launch_count(&effects)),
                    (0, 0),
                    "{name}"
                );
                assert_eq!(run.w.issues[&id].stage, Stage::Working);
            }
            assert_eq!(launch_count(&run.apply(ready.clone())), 0);
            assert_eq!(merge_count(&run.apply(pass_ci.clone())), 1);
            replay(&run);
            continue;
        }
        let original = independent.then(|| reviewer(&run, "review"));
        let mut follower = run.w.clone();
        follower.claims = Some(crate::Claims::default());
        assert!(follower.apply(&ready).is_empty());
        assert!(follower.missing().start.is_empty(), "{case}");
        let effects = run.apply(ready.clone());
        assert_eq!(
            launch_count(&effects),
            if independent {
                1
            } else if case == "interleaved" {
                4
            } else {
                2
            },
            "{case}"
        );
        for (stage, seat, model, effort, brief, role) in [
            (
                "security",
                "vimes",
                "brass",
                "high",
                "Check the lock.",
                "Inspect the key.",
            ),
            (
                "review",
                "carrot",
                "copper",
                "low",
                "Check the lamp.",
                "Inspect the wick.",
            ),
        ] {
            let launch = run
                .w
                .launch_for(
                    &GroupId::new("watch"),
                    Role::Reviewer,
                    &id,
                    None,
                    Some(stage),
                    Some(seat),
                    0,
                )
                .unwrap();
            assert_eq!(launch.brief.model.as_deref(), Some(model), "{case}");
            assert_eq!(launch.brief.effort.as_deref(), Some(effort), "{case}");
            assert!(
                launch.brief.task.contains(brief) && launch.brief.task.contains(role),
                "{case}: {}",
                launch.brief.task
            );
        }
        let effects = run.apply(pass_ci.clone());
        assert_eq!((launch_count(&effects), merge_count(&effects)), (0, 0));
        for _ in 0..2 {
            assert_eq!(launch_count(&run.w.missing().start), 0, "{case}");
        }
        assert_eq!(run.w.active_stages(&id).len(), 2);
        let security = reviewer(&run, "security");
        let review = reviewer(&run, "review");
        if let Some(original) = original {
            assert_eq!(review, original, "{case}");
            let execution = run.w.agents[&review].execution.unwrap();
            let mut effects = submit(&mut run, &security, &revise);
            assert!(
                matches!(run.w.issues[&id].stage, Stage::Fixing { .. }),
                "{case}"
            );
            assert_eq!(
                run.w.issues[&id]
                    .review_for(Some("review"))
                    .unwrap()
                    .generation,
                execution
            );
            effects.extend(run.w.missing().start);
            if case == "approve during fix" {
                let approval = submit(&mut run, &review, &approve);
                assert_eq!((launch_count(&approval), merge_count(&approval)), (0, 0));
                let item = &run.w.issues[&id];
                assert!(matches!(item.stage, Stage::Fixing { .. }));
                assert_eq!(item.fix, ["The lock sticks."]);
                assert!(item.block_to_answer().is_some());
                assert!(item.flow.as_ref().unwrap().completed.contains("review"));
            }
            replay(&run);
            effects.extend(run.apply(ready.clone()));
            effects.extend(run.w.missing().start);
            assert_eq!(launch_count(&effects), 1, "{case}");
            assert_eq!(
                effects
                    .iter()
                    .filter(|e| matches!(e, Effect::StopAgent { agent } if agent == &review))
                    .count(),
                0,
                "{case}"
            );
            if case == "approve after fix" {
                assert_eq!(reviewer(&run, "review"), original);
                assert_eq!(
                    run.w.issues[&id]
                        .review_for(Some("review"))
                        .unwrap()
                        .generation,
                    execution
                );
                let approval = submit(&mut run, &review, &approve);
                assert_eq!((launch_count(&approval), merge_count(&approval)), (0, 0));
            }
            let starts = run.apply(pass_ci.clone());
            assert_eq!(
                (launch_count(&starts), merge_count(&starts)),
                (0, 0),
                "{case}"
            );
            let security = reviewer(&run, "security");
            assert_eq!(
                merge_count(&submit(&mut run, &security, &approve)),
                1,
                "{case}"
            );
            replay(&run);
            continue;
        }
        if case == "interleaved" {
            run.apply(Event::AgentChanged {
                agent: security,
                state: AgentState::Ended,
                lost: true,
            });
            let missing = run.w.missing().start;
            assert_eq!(launch_count(&missing), 1);
            let mut reported = VecDeque::new();
            run.carry_out(&missing, &mut reported);
            for event in reported {
                run.apply(event);
            }
            let first = run
                .w
                .running_for(&id, Role::Reviewer, Some("review"), Some("carrot"))
                .unwrap()
                .id
                .clone();
            submit(&mut run, &first, &revise);
            submit(&mut run, &review, &approve);
            let arbiter = run.w.running(&id, Role::Arbiter).unwrap().id.clone();
            assert_eq!(run.w.agents[&arbiter].stage.as_deref(), Some("review"));
            assert!(run.w.active_stages(&id).iter().all(|p| p.round == 1));
            let security = reviewer(&run, "security");
            assert!(run.w.waiting_on(&run.w.agents[&security]));
            submit(&mut run, &security, &approve);
            assert!(run.w.events(Some(&security), &approve).is_err());
            replay(&run);
            continue;
        }
        if !matches!(case, "running sibling" | "new head while running") {
            let effects = submit(&mut run, &review, &approve);
            assert_eq!(
                (merge_count(&effects), launch_count(&effects)),
                (0, 0),
                "{case}"
            );
            assert_eq!(reviewer(&run, "security"), security);
        }
        if matches!(case, "new head" | "new head while running") {
            let at_once = if case == "new head" { 2 } else { 0 };
            for (head, launches) in [("abc123", 0), ("def456", at_once)] {
                let effects = run.apply(Event::PullHead {
                    issue: id.clone(),
                    repo: id.project.clone(),
                    number: "7".into(),
                    head: head.into(),
                });
                assert_eq!(launch_count(&effects), launches, "{head}");
            }
            for launches in [0, 2 - at_once] {
                let due = run.w.missing().start;
                assert_eq!(launch_count(&due), launches, "{case}");
                let mut reported = VecDeque::new();
                run.carry_out(&due, &mut reported);
                for event in reported {
                    run.apply(event);
                }
            }
            assert!(run.w.events(Some(&security), &approve).is_err());
            assert_eq!(launch_count(&run.apply(pass_ci.clone())), 0);
            let stages = run.w.active_stages(&id);
            assert_eq!(stages.iter().map(|p| p.round).collect::<Vec<_>>(), [1, 1]);
            for (stage, old) in [("security", security), ("review", review)] {
                let fresh = reviewer(&run, stage);
                assert_ne!(
                    run.w.agents[&fresh].execution, run.w.agents[&old].execution,
                    "{stage}"
                );
            }
            replay(&run);
            continue;
        }
        if case == "pass" {
            assert_eq!(merge_count(&submit(&mut run, &security, &approve)), 1);
            replay(&run);
            continue;
        }
        let mut effects = submit(&mut run, &security, &revise);
        if case == "final fix" {
            let arbiter = run.w.running(&id, Role::Arbiter).unwrap().id.clone();
            effects = submit(
                &mut run,
                &arbiter,
                &Command::Rule {
                    issue: id.clone(),
                    approve: false,
                    question: None,
                    reason: "1 upheld: Oil the lock.".into(),
                },
            );
        }
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(e, Effect::StopAgent { agent } if agent == &review))
                .count(),
            usize::from(case == "running sibling"),
            "{case}"
        );
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(e, Effect::RequestFix { .. }))
                .count(),
            1,
            "{case}"
        );
        let place = run.w.place(&run.w.issues[&id]).unwrap();
        assert_eq!(
            (place.stage.as_str(), place.round),
            ("implement", 2),
            "{case}"
        );
        assert!(run.w.events(Some(&review), &approve).is_err());
        let starts = run.apply(ready.clone());
        assert_eq!(
            launch_count(&starts),
            if case == "final fix" { 1 } else { 2 },
            "{case}"
        );
        let passed = run.apply(pass_ci.clone());
        assert_eq!((launch_count(&passed), merge_count(&passed)), (0, 0));
        assert!(run.w.active_stages(&id).iter().all(|p| p.round == 2));
        assert!(run.w.events(Some(&review), &approve).is_err());
        replay(&run);
        if case != "final fix" {
            let security = reviewer(&run, "security");
            assert_eq!(merge_count(&submit(&mut run, &security, &approve)), 0);
        }
        let second = reviewer(&run, "review");
        assert_ne!(second, review);
        assert_eq!(merge_count(&submit(&mut run, &second, &approve)), 1);
        assert_eq!(run.w.issues[&id].stage, Stage::Merging);
        replay(&run);
    }
}
