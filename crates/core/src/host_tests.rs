use std::sync::{Arc, Mutex};

use super::*;
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::launch::Program;
use crate::model::{AgentState, Plan, Role};

/// The events `h` has applied since it was made: its batch, which these tests
/// never take.
fn logged(h: &Host) -> Vec<Event> {
    h.logged().iter().map(|(_, e)| e.clone()).collect()
}

/// Turns a decision to start an agent into a program, as an agent runtime does.
struct Brains;

impl Part for Brains {
    fn id(&self) -> &'static str {
        "brains"
    }
    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
        let launch = match effect {
            Effect::Discuss { issue, request, .. } => world.launch_discussion(issue, *request).ok(),
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => world.launch(group, *role, issue, folder.as_ref()),
            Effect::Investigate { group } => world.launch_investigator(group),
            _ => return Outcome::NotMine,
        };
        let Some(launch) = launch else {
            return Outcome::Failed("unknown issue".into());
        };
        let program = Program {
            argv: vec!["agent".into(), launch.brief.task.clone()],
            env: vec![],
        };
        let run = Effect::Run {
            launch: Box::new(launch),
            runtime: "brains".into(),
            program,
            before: None,
            resume: None,
        };
        if matches!(effect, Effect::Discuss { .. })
            || matches!(effect, Effect::StartAgent { issue, role:Role::Reviewer, .. } if world.issues[issue].review_request().is_some())
        {
            return Outcome::later(Work::blocking(move || run));
        }
        Outcome::Done {
            events: vec![],
            effects: vec![run],
        }
    }

    fn settled(&mut self, note: Note, _: &World, _: u64) -> Outcome {
        Outcome::Done {
            events: vec![],
            effects: vec![*note.downcast::<Effect>().unwrap()],
        }
    }
}

/// Runs programs, as a terminal runner does, and reports what it was told to.
#[derive(Default)]
struct Terms {
    /// What each call of `due` reports, in turn.
    reports: Vec<Reported>,
    problem: Option<String>,
}

impl Part for Terms {
    fn id(&self) -> &'static str {
        "terms"
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        let next = if self.reports.is_empty() {
            Reported::default()
        } else {
            self.reports.remove(0)
        };
        self.problem = next.problem;
        Due {
            events: next.events,
            ..Due::nothing()
        }
    }
    fn problem(&self) -> Option<String> {
        self.problem.clone()
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        let Effect::Run { launch, .. } = effect else {
            return Outcome::NotMine;
        };
        Outcome::Done {
            events: vec![Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: launch.agent.clone(),
                group: launch.group.clone(),
                role: launch.brief.role,
                issue: launch.brief.issue.clone(),
                machine: launch.machine.clone(),
                folder: launch.folder.clone(),
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            }],
            effects: vec![],
        }
    }
}

fn setup(refining_at_once: usize) -> Vec<Event> {
    vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![],
            refining_at_once,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]
}

fn synced(key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: key.parse().unwrap_or(0),
        from_outside: false,
        closed: false,
    }
}

fn host(parts: Vec<Box<dyn Part>>) -> Host {
    let mut h = Host::new(World::default(), parts);
    for e in setup(2) {
        h.handle(0, e).expect("setup");
    }
    h
}

#[test]
fn events_are_applied_at_their_logged_time_in_a_batch_a_reload_drops() {
    each_event_is_applied_at_the_time_it_is_logged_with();
    a_batch_holds_its_events_with_their_times_and_the_objects_they_changed();
    a_reload_drops_the_batch_and_hands_back_the_work_it_decided_on();
    a_split_is_checked_on_load_and_reload_but_not_on_idle_passes();
    idle_and_following_hosts_start_no_selected_session();
    let mut log = setup(1);
    let id = ankh_one();
    log.extend([
        synced("1"),
        Event::PlanWritten {
            issue: id.clone(),
            plan: Plan {
                functions: vec!["light_lamp".into()],
                ..Default::default()
            },
        },
    ]);
    let (w, _) = World::replay(&log);
    let (mut follower, seen) = recorded(w.clone(), Some(claims_of("watch", false, &[])));
    follower.recover(1).unwrap();
    assert!(
        !logged(&follower)
            .iter()
            .any(|e| matches!(e, Event::PlanCompared { .. }))
    );
    assert!(
        Recorder::offered(&seen, |e| matches!(
            e,
            Effect::StartAgent { .. } | Effect::Prepare { .. }
        ))
        .is_empty()
    );
    let (mut holder, seen) = recorded(w, Some(claims_of("guild", false, &[id])));
    holder.recover(2).unwrap();
    assert_eq!(
        logged(&holder)
            .iter()
            .filter(|e| matches!(e, Event::PlanCompared { .. }))
            .count(),
        1
    );
    assert_eq!(
        Recorder::offered(&seen, |e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Author,
                ..
            } | Effect::Prepare { .. }
        ))
        .len(),
        1
    );
    assert!(
        !holder
            .world()
            .missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ComparePlan { .. }))
    );
}

fn a_split_is_checked_on_load_and_reload_but_not_on_idle_passes() {
    let (mut world, _) = World::replay(&[synced("1"), synced("2")]);
    let piece = IssueId::new("ankh", "2");
    let parent = world.issues.get_mut(&ankh_one()).unwrap();
    parent.stage = crate::model::Stage::Ready;
    parent.pieces.push(piece.clone());
    world.issues.get_mut(&piece).unwrap().stage = crate::model::Stage::Done;
    let (mut h, seen) = recorded(world.clone(), None);
    let close = Effect::Close { issue: ankh_one() };
    let closes = || Recorder::offered(&seen, |e| *e == close).len();
    h.recover(1).unwrap();
    assert_eq!(closes(), 1);
    h.world
        .issues
        .insert(ankh_one(), world.issues[&ankh_one()].clone());
    h.advance(2).unwrap();
    assert_eq!(closes(), 1, "an idle pass must not rediscover the parent");
    h.reload(world);
    h.advance(3).unwrap();
    assert_eq!(closes(), 2, "check the reloaded rows once");
}

fn each_event_is_applied_at_the_time_it_is_logged_with() {
    let mut h = host(Vec::new());
    let issue = IssueId::new("ankh", "1");
    h.handle(5_000, synced("1")).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(5_000));
    h.handle(7_000, synced("1")).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(5_000));
    let renamed = Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Mend the clock tower".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    h.handle(9_000, renamed).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(9_000));
    let before = h.logged().len();
    let token = format!("AKIA{}", "Q".repeat(16));
    h.handle(
        9_001,
        Event::AgentChanged {
            agent: AgentId::new("watchman"),
            state: AgentState::Errored {
                line: token,
                limit: false,
            },
            lost: false,
        },
    )
    .unwrap();
    assert_eq!(h.logged().len(), before + 1);
    let Some((
        _,
        Event::AgentChanged {
            state: AgentState::Errored { line, .. },
            ..
        },
    )) = h.logged().last()
    else {
        panic!("expected the agent's error line");
    };
    assert_eq!(line, "[redacted:aws]");
}

/// Gives the web addresses of every project, as a tracker or code-host part
/// does: `issues` from one part, `code` from another.
struct Places {
    issues: Option<&'static str>,
    code: Option<&'static str>,
}

impl Part for Places {
    fn id(&self) -> &'static str {
        "places"
    }

    fn addresses(&self, world: &World) -> BTreeMap<ProjectId, crate::model::Addresses> {
        world
            .projects
            .keys()
            .map(|id| {
                let at = |a: Option<&str>| a.map(|a| format!("{a}/{id}"));
                (
                    id.clone(),
                    crate::model::Addresses {
                        issues: at(self.issues),
                        code: at(self.code),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
}

#[test]
fn the_parts_start_agents_in_their_folders_and_the_first_part_wins() {
    each_round_the_parts_addresses_are_put_in_the_world_and_the_first_part_wins();
    a_synced_issue_starts_a_refiner_through_the_parts_and_logs_it();
    let slow = Slow::default();
    let ran = slow.ran.clone();
    let mut h = host(vec![Box::new(Brains), Box::new(slow)]).defer();
    let machine = MachineId::new("local");
    h.handle(
        0,
        Event::MachineSet {
            machine: machine.clone(),
            limits: crate::machine::Limits::sessions(Some(1)),
        },
    )
    .unwrap();
    h.handle(1, synced("1")).unwrap();
    h.handle(2, synced("2")).unwrap();
    let mut first = h.flush(3).unwrap();
    assert_eq!(first.jobs.len(), 1);
    assert_eq!(h.world().slots_in_use(&machine), 1);
    assert!(ran.lock().unwrap().is_empty());
    assert!(h.flush(4).unwrap().jobs.is_empty());
    h.settle(5, first.jobs.pop().unwrap().run()).unwrap();
    assert_eq!(ran.lock().unwrap().len(), 1);
    h.handle(
        6,
        Event::AgentChanged {
            agent: AgentId::new("refiner-1"),
            state: AgentState::Ended,
            lost: true,
        },
    )
    .unwrap();
    assert_eq!(h.world().slots_in_use(&machine), 0);
    let next = h.flush(7).unwrap();
    assert_eq!(next.jobs.len(), 1);
    assert!(h.flush(8).unwrap().jobs.is_empty());
    for job in next.jobs {
        h.settle(9, job.run()).unwrap();
    }
    assert_eq!(ran.lock().unwrap().len(), 2);
    an_author_runs_in_its_folder_and_a_refiner_in_the_readers_folder_of_the_project();
}

fn each_round_the_parts_addresses_are_put_in_the_world_and_the_first_part_wins() {
    let parts: Vec<Box<dyn Part>> = vec![
        Box::new(Places {
            issues: Some("https://tracker.example.com"),
            code: None,
        }),
        Box::new(Places {
            issues: Some("https://other.example.com"),
            code: Some("https://git.example.com"),
        }),
    ];
    let mut h = host(parts);
    let ankh = ProjectId::new("ankh");
    assert!(!h.world().addresses.contains_key(&ankh));
    h.advance(0).expect("tick");
    assert_eq!(
        h.world().addresses[&ankh],
        crate::model::Addresses {
            issues: Some("https://tracker.example.com/ankh".into()),
            code: Some("https://git.example.com/ankh".into()),
            ..Default::default()
        }
    );
}

fn a_synced_issue_starts_a_refiner_through_the_parts_and_logs_it() {
    let mut h = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("handle");
    let agent = h
        .world()
        .agents
        .get(&AgentId::new("refiner-1"))
        .expect("refiner-1");
    assert_eq!(agent.issue, Some(IssueId::new("ankh", "1")));
    assert_eq!(agent.machine, MachineId::new(crate::world::LOCAL));
    assert!(h.problems().is_empty(), "{:?}", h.problems());
    let logged = logged(&h);
    assert_eq!(logged.len(), 7);
    assert!(
        matches!(&logged[6], Event::PromptRecorded{ agent, receipt,.. } if *agent == AgentId::new("refiner-1") && !receipt.delivered && !receipt.parts.is_empty())
    );
    let Event::AgentStarted {
        brief: Some(brief), ..
    } = &logged[4]
    else {
        panic!("{:?}", logged[4]);
    };
    assert!(matches!(
        &logged[5],
        Event::TextKept { key, .. } if *key == crate::records::spans_key(brief)
    ));
}

#[test]
fn a_refiners_question_keeps_one_arbiter_until_ruled_and_failed_arbiters_use_the_start_limit() {
    for stall in [false, true] {
        let slow = Slow::default();
        let ran = slow.ran.clone();
        let arbiters = || {
            ran.lock()
                .unwrap()
                .iter()
                .filter(|(agent, _)| agent.starts_with("arbiter-"))
                .count()
        };
        let unstoppable = Unstoppable::default();
        let stops = unstoppable.stops.clone();
        let mut h = host(vec![
            Box::new(Brains),
            Box::new(slow),
            Box::new(unstoppable),
        ]);
        h.handle(0, synced("1")).expect("sync");
        h.handle(
            1,
            Event::QuestionAsked {
                issue: ankh_one(),
                question: crate::model::Question {
                    n: 1,
                    from: AgentId::new("refiner-1"),
                    from_role: Role::Refiner,
                    text: "Which watch owns the clock?".into(),
                    options: Vec::new(),
                    stall,
                    moved: 0,
                    ruled: None,
                },
            },
        )
        .expect("question");
        let arbiter = AgentId::new("arbiter-1");
        h.handle(
            2,
            Event::AgentChanged {
                agent: arbiter.clone(),
                state: AgentState::Errored {
                    line: "Usage limit reached".into(),
                    limit: true,
                },
                lost: false,
            },
        )
        .expect("limit");
        for at in [3, 60_000, 900_000] {
            h.advance(at).expect("advance");
        }
        assert_eq!(arbiters(), 1, "stall={stall}: one arbiter");
        assert!(
            stops.lock().unwrap().is_empty(),
            "stall={stall}: no stop while the question is open"
        );
        assert!(h.world().waiting_on(&h.world().agents[&arbiter]));
        assert_eq!(h.world().agents[&arbiter].continue_ms(), Some(900_002));
        let replayed = World::replay(&logged(&h)).0;
        let loaded = World::from_loaded(h.world().objects(), BTreeMap::new());
        for world in [&replayed, &loaded] {
            assert!(
                world.waiting_on(&world.agents[&arbiter]),
                "stall={stall}: recovery"
            );
            assert!(
                world.missing().start.is_empty(),
                "stall={stall}: {:?}",
                world.missing()
            );
        }
        let ruling = crate::Command::Rule {
            issue: ankh_one(),
            approve: false,
            reason: "The night watch owns the clock.".into(),
            question: Some(1),
        };
        let mut ruled = loaded;
        let effects: Vec<_> = ruled
            .events(Some(&arbiter), &ruling)
            .expect("ruling")
            .iter()
            .flat_map(|e| ruled.apply(e))
            .collect();
        assert!(effects.contains(&Effect::StopAgent {
            agent: arbiter.clone()
        }));
        assert!(!ruled.waiting_on(&ruled.agents[&arbiter]));
        for n in 1..=3 {
            let agent = AgentId::new(format!("arbiter-{n}"));
            h.handle(
                900_003 + n,
                Event::AgentChanged {
                    agent: agent.clone(),
                    state: AgentState::Ended,
                    lost: false,
                },
            )
            .expect("end");
            h.advance(900_003 + n).expect("recover");
            assert!(
                h.world().agents[&agent].ended_waited_on,
                "stall={stall}, {agent}"
            );
        }
        assert_eq!(arbiters(), 3, "stall={stall}: three arbiters");
        assert!(stops.lock().unwrap().is_empty(), "stall={stall}");
        assert!(h.world().running(&ankh_one(), Role::Arbiter).is_none());
        assert_eq!(h.world().missing().given_up.len(), 1, "stall={stall}");
    }
}

#[test]
fn agents_start_numbered_by_role_together_after_one_sync() {
    a_tick_starts_one_investigator_for_a_group_short_of_work_and_logs_its_start_and_end();
    agents_are_numbered_by_role_in_the_order_they_start();
    five_starts_in_one_batch_get_five_ids_and_their_work_starts_together_after_one_sync();
}

fn a_tick_starts_one_investigator_for_a_group_short_of_work_and_logs_its_start_and_end() {
    let mut h = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    h.advance(1_000).expect("tick");
    h.advance(2_000).expect("tick");
    let me = AgentId::new("investigator-1");
    let logged = logged(&h);
    let since_setup = &logged[3..];
    assert_eq!(
        since_setup,
        [
            Event::InvestigationStarted {
                group: GroupId::new("watch"),
                agent: me.clone(),
                at_ms: 1_000,
            },
            Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: me.clone(),
                group: GroupId::new("watch"),
                role: Role::Investigator,
                issue: None,
                machine: MachineId::new(crate::world::LOCAL),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
        ],
        "one start, the second tick none"
    );
    h.handle(
        3_000,
        Event::Investigated {
            group: GroupId::new("watch"),
            agent: me,
        },
    )
    .expect("handle");
    let after = self::logged(&h);
    assert_eq!(
        after.last(),
        Some(&Event::InvestigationEnded {
            group: GroupId::new("watch"),
            at_ms: 3_000,
            filed: 0,
        })
    );
}

fn agents_are_numbered_by_role_in_the_order_they_start() {
    let mut h = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("one");
    h.handle(2, synced("2")).expect("two");
    let ids: Vec<&str> = h.world().agents.keys().map(|a| a.0.as_str()).collect();
    assert_eq!(ids, ["refiner-1", "refiner-2"]);
}

#[test]
fn work_no_part_takes_or_that_fails_is_a_problem_until_it_is_done() {
    an_effect_no_part_takes_is_a_problem();
    issue_text_no_part_reads_is_refused_with_the_reason();
    a_parts_problem_is_listed_until_it_reports_none();
    work_that_fails_lists_its_effect_as_a_problem_until_it_is_done();
}

fn an_effect_no_part_takes_is_a_problem() {
    let mut h = host(vec![]);
    h.handle(1, synced("1")).expect("handle");
    assert_eq!(
        h.problems()
            .get("start a refiner on ankh#1")
            .map(String::as_str),
        Some("no part in this build does this")
    );
}

fn issue_text_no_part_reads_is_refused_with_the_reason() {
    let mut h = host(vec![Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("handle");
    assert_eq!(
        h.issue_text(&IssueId::new("ankh", "1")),
        Err("no part in this build reads issue text".into())
    );
}

fn a_parts_problem_is_listed_until_it_reports_none() {
    let terms = Terms {
        reports: vec![
            Reported {
                events: vec![],
                problem: Some("socket refused".into()),
            },
            Reported {
                events: vec![Event::AgentChanged {
                    agent: AgentId::new("nobody"),
                    state: AgentState::Idle,
                    lost: false,
                }],
                problem: None,
            },
        ],
        problem: None,
    };
    let mut h = host(vec![Box::new(terms)]);
    assert_eq!(h.advance(1), Ok(0));
    assert_eq!(
        h.problems().get("terms").map(String::as_str),
        Some("socket refused")
    );
    assert_eq!(h.advance(2), Ok(1));
    assert!(h.problems().get("terms").is_none());
}

fn a_batch_holds_its_events_with_their_times_and_the_objects_they_changed() {
    let (active, mut run) = crate::schedule::tests::matched_execution();
    let mut h = crate::Host::new(active, vec![]);
    let slot = run.slot.clone();
    h.handle(
        2,
        Event::SlotRequested {
            slot: slot.clone(),
            ticket: 0,
        },
    )
    .unwrap();
    h.flush(2).unwrap();
    assert!(h.world().requests.contains_key(&slot));
    run.phase = crate::schedule_run::Phase::Ended;
    h.handle(3, run.event()).unwrap();
    let released = h.flush(3).unwrap();
    assert_eq!(
        released
            .batch
            .events
            .iter()
            .filter(|(_, e)| matches!(e,Event::SlotReleased{slot:s,..} if s==&slot))
            .count(),
        1
    );
    assert!(!h.world().requests.contains_key(&slot));
    let mut h = host(vec![]);
    h.take_batch();
    h.handle(5_000, synced("1")).expect("handle");
    let batch = h.take_batch();
    assert_eq!(batch.events, [(5_000, synced("1"))]);
    let issue = crate::objects::ObjectKey::Issue(IssueId::new("ankh", "1"));
    assert!(batch.changes.put.contains_key(&issue), "{batch:?}");
    assert!(
        h.take_batch().is_empty(),
        "a batch taken again holds nothing new"
    );
}

fn a_reload_drops_the_batch_and_hands_back_the_work_it_decided_on() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    let kept = World::from_loaded(h.world().objects(), BTreeMap::new());
    assert!(
        h.world().input_checks.contains_key("slow"),
        "the host puts each part's input box checks in the world"
    );
    assert!(
        kept.input_checks.is_empty(),
        "a store keeps no input box check"
    );
    h.handle(1, synced("1")).expect("sync");
    assert!(h.world().agents.contains_key(&AgentId::new("refiner-1")));
    let dropped = h.reload(kept.clone());
    assert_eq!(dropped.len(), 1, "the refiner's start, which must not run");
    assert!(h.logged().is_empty());
    assert_eq!(h.world().issues, kept.issues);
    assert!(
        !h.world().catalog.is_empty() || kept.catalog.is_empty(),
        "the build's catalog stays"
    );
    assert_eq!(
        h.world().input_checks.keys().collect::<Vec<_>>(),
        vec!["slow"],
        "the runtimes' input box checks stay, so a send still reads the box"
    );
    assert!(
        h.take_batch().changes.is_empty(),
        "the reloaded world is the copy the next batch compares with"
    );
}

#[test]
fn work_runs_in_place_or_deferred_to_the_earliest_time_asked_and_endless_work_is_stopped() {
    gathering_a_change();
    an_arbiter_asked_for_by_an_author_reads_the_change_once();
    a_part_that_keeps_asking_for_more_is_stopped();
    a_host_that_does_not_defer_runs_work_in_place_depth_first();
    flush_names_the_earliest_time_a_part_asked_for();
    the_host_fires_each_milestone_action_once_when_its_time_passes();
    crate::schedule::tests::daily_wakes();
}

fn the_host_fires_each_milestone_action_once_when_its_time_passes() {
    use crate::milestone_run::{Action, RunState};
    let set = Event::MilestoneActionSet {
        project: ProjectId::new("ankh-morpork/watch"),
        milestone: MilestoneId::new("Hogswatch"),
        action: Action::Pause,
        until: None,
        until_stage: None,
        at_ms: 5_000,
    };
    let fired = |events: &[Event]| {
        events
            .iter()
            .filter(|e| matches!(e, Event::MilestoneActionDue { .. }))
            .count()
    };
    let state = |h: &Host| {
        h.world
            .milestone_runs
            .values()
            .next()
            .map(|r| r.state)
            .expect("a run")
    };
    let mut h = Host::new(World::default(), Vec::new());
    h.handle(0, set.clone()).expect("set");
    let events = |f: Flushed| {
        f.batch
            .events
            .into_iter()
            .map(|(_, e)| e)
            .collect::<Vec<_>>()
    };
    let first = h.flush(1_000).expect("flush");
    assert_eq!(first.next_ms, Some(5_000));
    h.advance(4_999).expect("advance");
    assert_eq!(fired(&logged(&h)), 0, "before its time");
    assert_eq!(state(&h), RunState::WithGroup);
    let at = h.flush(5_000).expect("flush");
    assert_eq!(at.next_ms, None, "none pending");
    assert_eq!(fired(&events(at)), 1, "at its time");
    assert_eq!(state(&h), RunState::Paused);
    let after = h.flush(9_000).expect("flush");
    assert_eq!(fired(&events(after)), 0, "never again");

    let old = serde_json::to_value(&set).unwrap();
    assert!(!old.to_string().contains("until_stage"));
    assert_eq!(serde_json::from_value::<Event>(old).unwrap(), set);
    let fact: crate::milestone_run::MilestoneRun = serde_json::from_value(serde_json::json!({
        "state":"running","since_ms":1,"until":"working","pending":{"run":{"at_ms":42,"until":"merging"}}
    })).unwrap();
    assert!(fact.blocks(crate::model::Stage::Merging));
    assert!(fact.until_stage.is_none() && fact.pending[&Action::Run].until_stage.is_none());
    let mut other = Host::new(World::default(), Vec::new());
    other.handle(0, set).expect("set");
    other.world.claims = Some(crate::claims::Claims::default());
    let late = other.flush(9_000).expect("flush");
    assert_eq!(late.next_ms, None);
    assert_eq!(
        fired(&events(late)),
        0,
        "a daemon that does not write the project"
    );
    let project = ProjectId::new("ankh");
    let m = MilestoneId::new("m1");
    let key = (project.clone(), m.clone());
    let mut owner = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    feed(
        &mut owner,
        [
            Event::Held,
            Event::IssueFlowsEnabled,
            synced("1"),
            synced("2"),
            synced("3"),
        ],
    );
    let run = |name: &str, at_ms| crate::Command::RunMilestone {
        guard: crate::version::Guard::FORCE,
        project: project.clone(),
        milestone: m.clone(),
        until: Some(name.into()),
        at_ms,
    };
    let act = |action| Event::MilestoneRunSet {
        project: project.clone(),
        milestone: m.clone(),
        action,
        until: None,
        until_stage: None,
    };
    let now =
        crate::milestone_run::check_milestone_run(&owner.world, None, &run("plan", None)).unwrap();
    let later = crate::milestone_run::check_milestone_run(
        &owner.world,
        None,
        &run("plan-review", Some(5000)),
    )
    .unwrap();
    feed(
        &mut owner,
        [
            now,
            later.clone(),
            Event::MilestoneActionCancelled {
                project: project.clone(),
                milestone: m.clone(),
                action: Action::Run,
            },
        ],
    );
    assert!(owner.world.milestone_runs[&key].pending.is_empty());
    feed(&mut owner, [later, act(Action::Pause), act(Action::Resume)]);
    let view = crate::view::View::new(&owner.world, &Default::default());
    let json = serde_json::to_value(&view.milestones[0].run).unwrap();
    assert_eq!(json["until_stage"], "plan");
    assert_eq!(json["pending"]["run"]["until_stage"], "plan-review");
    assert!(json["until"].is_null());
    let edited = crate::flow::tests::saved(
        &ankh_one(),
        serde_json::json!([
            {"name":"plan"},{"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
        ]),
        1,
    );
    owner.handle(2, edited).unwrap();
    let loaded = World::from_loaded(owner.world.objects(), Default::default());
    assert_eq!(
        serde_json::to_value(&loaded.milestone_runs[&key]).unwrap(),
        json
    );
    crate::milestone_run::TRAVERSALS.set(0);
    crate::view::View::new(&loaded, &Default::default());
    assert_eq!(
        crate::milestone_run::TRAVERSALS.get(),
        2,
        "one saved graph and two members sharing the project graph"
    );
    let mut follower = Host::new(loaded.clone(), vec![]);
    follower.world.claims = Some(crate::Claims {
        issues: [ankh_one()].into(),
        ..Default::default()
    });
    owner.reload(loaded);
    owner.world.claims = Some(crate::Claims {
        projects: [project.clone()].into(),
        ..Default::default()
    });
    for t in [3, 4999] {
        assert_eq!(fired(&events(owner.flush(t).unwrap())), 0);
    }
    assert!(events(follower.flush(5000).unwrap()).is_empty());
    let due = events(owner.flush(5000).unwrap());
    assert_eq!(fired(&due), 1);
    assert_eq!(
        owner.world.milestone_runs[&key].until_stage.as_deref(),
        Some("plan-review")
    );
    follower.follow(5000, &due[0]).unwrap();
    assert_eq!(
        follower.world.milestone_runs[&key],
        owner.world.milestone_runs[&key]
    );
    for t in [5001, 5002] {
        assert!(events(owner.flush(t).unwrap()).is_empty());
        assert!(events(follower.flush(t).unwrap()).is_empty());
    }
    owner.world.claims = None;
    crate::milestone_run::TRAVERSALS.set(0);
    owner.handle(5003, Event::Resumed).unwrap();
    assert_eq!(owner.world.agents.len(), 2);
    owner.take_batch();
    for t in [5004, 5005] {
        crate::milestone_run::TRAVERSALS.set(0);
        owner.recover(t).unwrap();
        assert!(crate::milestone_run::TRAVERSALS.get() <= 2);
        assert!(owner.take_batch().is_empty());
    }
    assert_eq!(owner.world.agents.len(), 2);
    crate::milestone_run::TRAVERSALS.set(0);
    crate::view::View::new(&owner.world, &Default::default());
    assert_eq!(
        crate::milestone_run::TRAVERSALS.get(),
        2,
        "a missing target also counts as a walk"
    );
}

fn a_part_that_keeps_asking_for_more_is_stopped() {
    struct Echo;
    impl Part for Echo {
        fn id(&self) -> &'static str {
            "echo"
        }
        fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
            Outcome::Done {
                events: vec![],
                effects: vec![effect.clone()],
            }
        }
    }
    let mut h = Host::new(World::default(), vec![Box::new(Echo)]);
    let mut fails = Vec::new();
    for e in setup(1) {
        fails.push(h.handle(0, e));
    }
    fails.push(h.handle(0, synced("1")));
    assert!(
        fails
            .last()
            .expect("result")
            .as_ref()
            .is_err_and(|e| e.contains("steps"))
    );
}

fn an_author_runs_in_its_folder_and_a_refiner_in_the_readers_folder_of_the_project() {
    let mut w = World {
        readers: Some("/srv/readers".into()),
        ..World::default()
    };
    for e in setup(1) {
        w.apply(&e);
    }
    w.apply(&synced("1"));
    w.apply(&Event::PlanWritten {
        issue: IssueId::new("ankh", "1"),
        plan: Plan {
            repos: Vec::new(),
            settings: Default::default(),
            checks: vec![crate::model::Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            ..Default::default()
        },
    });
    let group = GroupId::new("watch");
    let issue = IssueId::new("ankh", "1");
    let author = w
        .launch(&group, Role::Author, &issue, Some(&FolderId::new("f1")))
        .expect("author");
    assert_eq!(author.agent, AgentId::new("author-1"));
    assert_eq!(author.folder, Some(FolderId::new("f1")));
    assert_eq!(
        author.brief.folder.as_deref(),
        Some(std::path::Path::new("/srv/ankh/f1"))
    );
    assert!(author.brief.task.contains("the clock strikes thirteen"));
    assert!(author.brief.task.contains("temet-work ready ankh#1"));
    let refiner = w
        .launch(&group, Role::Refiner, &issue, None)
        .expect("refiner");
    assert_eq!(refiner.folder, None, "a refiner holds no folder");
    assert_eq!(
        refiner.brief.folder.as_deref(),
        Some(std::path::Path::new("/srv/readers/ankh"))
    );
    assert!(refiner.brief.task.contains("issue 1 of city/ankh"));
    assert!(
        w.launch(&group, Role::Refiner, &IssueId::new("ankh", "9"), None)
            .is_none()
    );
}

fn ankh_one() -> IssueId {
    IssueId::new("ankh", "1")
}

fn feed(h: &mut Host, events: impl IntoIterator<Item = Event>) {
    for e in events {
        h.handle(1, e).expect("handle");
    }
}

fn planned(issue: &IssueId) -> Event {
    Event::PlanWritten {
        issue: issue.clone(),
        plan: Plan::default(),
    }
}

/// Fails every stop, as a runner whose terminal service times out, and
/// reports what each call of `due` holds.
#[derive(Default)]
struct Unstoppable {
    /// What each call of `due` reports, in turn.
    reports: Vec<Reported>,
    problem: Option<String>,
    stops: Arc<Mutex<Vec<AgentId>>>,
}

impl Part for Unstoppable {
    fn id(&self) -> &'static str {
        "unstoppable"
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        let next = if self.reports.is_empty() {
            Reported::default()
        } else {
            self.reports.remove(0)
        };
        self.problem = next.problem;
        Due {
            events: next.events,
            ..Due::nothing()
        }
    }
    fn problem(&self) -> Option<String> {
        self.problem.clone()
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        let Effect::StopAgent { agent } = effect else {
            return Outcome::NotMine;
        };
        self.stops.lock().expect("stops").push(agent.clone());
        Outcome::Failed("the request timed out".into())
    }
}

#[test]
fn a_failing_stop_is_a_problem_until_the_agent_ends() {
    stop_problem_goes_when_the_agent_ends();
    an_unassigned_agents_failing_stop_is_asked_each_round_and_listed_until_it_ends();
}

fn stop_problem_goes_when_the_agent_ends() {
    let author_ends = Reported {
        events: vec![Event::AgentChanged {
            agent: AgentId::new("author-1"),
            state: AgentState::Ended,
            lost: false,
        }],
        problem: None,
    };
    let unstoppable = Unstoppable {
        reports: vec![Reported::default(), author_ends],
        problem: None,
        stops: Arc::default(),
    };
    let stops = unstoppable.stops.clone();
    let mut h = host(vec![
        Box::new(Brains),
        Box::new(Terms::default()),
        Box::new(unstoppable),
    ]);
    feed(&mut h, [synced("1"), planned(&ankh_one())]);
    feed(
        &mut h,
        [Event::IssueSynced {
            labels: None,
            issue: ankh_one(),
            title: "Mend clock 1".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: true,
        }],
    );
    let line = |h: &Host, agent: &str| h.problems().get(&format!("stop {agent}")).cloned();
    let timed_out = Some("the request timed out".to_string());
    assert_eq!(line(&h, "author-1"), timed_out);
    assert_eq!(line(&h, "refiner-1"), timed_out);

    h.advance(2).expect("tick");
    assert_eq!(line(&h, "author-1"), timed_out);
    assert_eq!(line(&h, "refiner-1"), timed_out);

    let tried = stops.lock().expect("stops").len();
    h.advance(3).expect("tick");
    assert_eq!(line(&h, "author-1"), None, "{:?}", h.problems());
    assert_eq!(line(&h, "refiner-1"), timed_out);
    let after: Vec<AgentId> = stops.lock().expect("stops")[tried..].to_vec();
    assert_eq!(
        after,
        [AgentId::new("refiner-1")],
        "author-1 is not asked again"
    );
    let status = crate::text::text(h.world(), h.problems());
    assert!(!status.contains("stop author-1"), "{status}");
    assert!(status.contains("stop refiner-1"), "{status}");
}

fn an_unassigned_agents_failing_stop_is_asked_each_round_and_listed_until_it_ends() {
    let author_ends = Reported {
        events: vec![Event::AgentChanged {
            agent: AgentId::new("author-1"),
            state: AgentState::Ended,
            lost: false,
        }],
        problem: None,
    };
    let unstoppable = Unstoppable {
        reports: vec![Reported::default(), author_ends],
        problem: None,
        stops: Arc::default(),
    };
    let stops = unstoppable.stops.clone();
    let mut h = host(vec![
        Box::new(Brains),
        Box::new(Terms::default()),
        Box::new(unstoppable),
    ]);
    feed(&mut h, [synced("1"), planned(&ankh_one())]);
    let author = AgentId::new("author-1");
    assert_eq!(
        h.world()
            .running(&ankh_one(), Role::Author)
            .map(|a| a.id.clone()),
        Some(author.clone())
    );
    let unassign = crate::command::Command::Unassign {
        issue: ankh_one(),
        agent: author.clone(),
    };
    for e in h.world().events(None, &unassign).expect("taken") {
        h.handle(1, e).expect("handle");
    }
    let line = |h: &Host| h.problems().get("stop author-1").cloned();
    assert_eq!(line(&h), Some("the request timed out".to_string()));

    h.advance(2).expect("tick");
    assert_eq!(line(&h), Some("the request timed out".to_string()));
    let asked = |author: &AgentId| {
        stops
            .lock()
            .expect("stops")
            .iter()
            .filter(|a| *a == author)
            .count()
    };
    assert_eq!(
        asked(&author),
        2,
        "asked at the unassign and again this round"
    );
    assert!(!h.world().agents.contains_key(&AgentId::new("author-2")));

    h.advance(3).expect("tick");
    assert_eq!(line(&h), None, "{:?}", h.problems());
    assert!(!h.world().agents[&author].ended_waited_on);
    h.advance(4).expect("tick");
    let fresh = h
        .world()
        .running(&ankh_one(), Role::Author)
        .map(|a| (a.id.clone(), a.folder.clone()));
    assert_eq!(
        fresh,
        Some((
            AgentId::new("author-2"),
            h.world().issues[&ankh_one()].folder.clone()
        ))
    );
}

/// The batches a test has committed, as the daemon's store does before it
/// starts their work: how many events had been committed after each.
#[derive(Clone, Default)]
struct Counted {
    syncs: Arc<Mutex<Vec<usize>>>,
}

impl Counted {
    /// Commits `batch`.
    fn commit(&self, batch: &Batch) {
        let mut syncs = self.syncs.lock().expect("syncs");
        let n = syncs.last().copied().unwrap_or(0) + batch.events.len();
        syncs.push(n);
    }
    fn syncs(&self) -> Vec<usize> {
        self.syncs.lock().expect("syncs").clone()
    }
}

/// Starts each program as work: the agent is logged as the part decides, and
/// the work records, when it runs, how many events were committed then.
#[derive(Default)]
struct Slow {
    /// Each agent whose work ran, with the events synced when it ran.
    ran: Arc<Mutex<Vec<(String, usize)>>>,
    journal: Counted,
}

impl Part for Slow {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn input_checks(&self) -> BTreeMap<String, crate::launch::InputCheck> {
        BTreeMap::from([(
            "slow".to_string(),
            crate::launch::InputCheck(|_| crate::launch::InputBox::Empty),
        )])
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::Run { launch, .. } => {
                let agent = launch.agent.0.clone();
                let ran = Arc::clone(&self.ran);
                let journal = self.journal.clone();
                Outcome::Later {
                    events: vec![Event::AgentStarted {
                        effort: None,
                        brief: None,
                        base: None,
                        issue_text: None,
                        agent: launch.agent.clone(),
                        group: launch.group.clone(),
                        role: launch.brief.role,
                        issue: launch.brief.issue.clone(),
                        machine: launch.machine.clone(),
                        folder: launch.folder.clone(),
                        fresh: None,
                        secret_digest: None,
                        runtime: None,
                        model: None,
                        session_id: None,
                    }],
                    work: Work::blocking(move || {
                        let synced = journal.syncs().last().copied().unwrap_or(0);
                        ran.lock().expect("ran").push((agent.clone(), synced));
                        agent
                    }),
                }
            }
            Effect::Close { issue } => {
                let issue = issue.clone();
                Outcome::later(Work::blocking(move || issue))
            }
            _ => Outcome::NotMine,
        }
    }
    fn settled(&mut self, note: Note, _world: &World, _now_ms: u64) -> Outcome {
        if let Some(agent) = note.downcast_ref::<String>() {
            return Outcome::Done {
                events: vec![Event::AgentChanged {
                    agent: AgentId::new(agent.clone()),
                    state: AgentState::Working {
                        doing: String::new(),
                    },
                    lost: false,
                }],
                effects: vec![],
            };
        }
        match note.downcast::<IssueId>() {
            Ok(issue) if issue.key == "13" => Outcome::Failed("the tracker refused it".into()),
            Ok(issue) => Outcome::Done {
                events: vec![Event::Told {
                    issue: *issue,
                    upto: 0,
                }],
                effects: vec![],
            },
            Err(_) => Outcome::Failed("not my note".into()),
        }
    }
}

/// A host that defers its work, with five refiners allowed at once.
fn deferred(slow: &Slow) -> Host {
    let mut h = Host::new(
        World::default(),
        vec![
            Box::new(Brains),
            Box::new(Slow {
                ran: Arc::clone(&slow.ran),
                journal: slow.journal.clone(),
            }),
        ],
    )
    .defer();
    for e in setup(5) {
        h.handle(0, e).expect("setup");
    }
    h
}

fn five_starts_in_one_batch_get_five_ids_and_their_work_starts_together_after_one_sync() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    for key in 1..=5 {
        h.handle(1, synced(&key.to_string())).expect("sync");
    }
    let ids: Vec<&str> = h.world().agents.keys().map(|a| a.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "refiner-1",
            "refiner-2",
            "refiner-3",
            "refiner-4",
            "refiner-5"
        ],
        "each start is logged as it is decided, so the next is numbered after it"
    );
    assert!(
        slow.ran.lock().expect("ran").is_empty(),
        "no work before the flush"
    );
    let flushed = h.flush(1).expect("flush");
    assert_eq!(
        flushed.batch.events.len() as u64,
        h.world().applied,
        "one batch, of every event"
    );
    slow.journal.commit(&flushed.batch);
    assert_eq!(flushed.jobs.len(), 5, "all five handed out at once");
    for job in flushed.jobs {
        let finished = job.run();
        h.settle(2, finished).expect("settle");
    }
    let ran = slow.ran.lock().expect("ran").clone();
    assert_eq!(ran.len(), 5);
    assert!(
        ran.iter()
            .all(|(_, synced)| *synced == slow.journal.syncs()[0]),
        "each ran with its start on disk: {ran:?}"
    );
    assert!(
        h.world()
            .agents
            .values()
            .all(|a| matches!(a.state, AgentState::Working { .. })),
        "each settled"
    );
}

#[test]
fn a_command_that_waits_on_work_is_answered_when_it_comes_back_is_lost_or_fails() {
    a_command_that_waits_on_work_is_answered_when_the_work_comes_back();
    a_command_whose_work_is_lost_with_a_reload_is_answered_with_why();
    a_command_whose_work_fails_is_answered_with_why_and_lists_no_problem();
    a_refused_start_does_not_reach_the_part_and_a_failed_start_releases_the_session();
    chained_commands_keep_the_second_request_until_its_job_settles();
}

fn a_refused_start_does_not_reach_the_part_and_a_failed_start_releases_the_session() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Starts(Arc<AtomicUsize>);
    impl Part for Starts {
        fn id(&self) -> &'static str {
            "starts"
        }
        fn carry_out(&mut self, e: &Effect, w: &World, now: u64) -> Outcome {
            let Effect::Run { launch, .. } = e else {
                return Outcome::NotMine;
            };
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            let start = Terms::default().carry_out(e, w, now);
            match n {
                0 => Outcome::later(Work::blocking(|| None::<AgentId>)),
                1 => {
                    let Outcome::Done { events, .. } = start else {
                        unreachable!()
                    };
                    let agent = launch.agent.clone();
                    Outcome::Later {
                        events,
                        work: Work::blocking(move || Some(agent)),
                    }
                }
                _ => start,
            }
        }
        fn settled(&mut self, note: Note, _: &World, _: u64) -> Outcome {
            match *note.downcast::<Option<AgentId>>().unwrap() {
                None => Outcome::Failed("no program".into()),
                Some(agent) => Outcome::Done {
                    events: vec![Event::AgentNotStarted {
                        agent,
                        why: "terminal refused".into(),
                    }],
                    effects: vec![],
                },
            }
        }
    }
    let machine = MachineId::new("local");
    let mut events = setup(2);
    events.extend([
        synced("1"),
        synced("2"),
        Event::MachineSet {
            machine: machine.clone(),
            limits: crate::machine::Limits::sessions(Some(1)),
        },
    ]);
    let (w, _) = World::replay(&events);
    let run = |id: &str| {
        let effect = Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: IssueId::new("ankh", id),
            folder: None,
        };
        let Outcome::Done { mut effects, .. } = Brains.carry_out(&effect, &w, 0) else {
            panic!("run")
        };
        effects.remove(0)
    };
    let first = run("1");
    let next = run("2");
    let calls = Arc::new(AtomicUsize::new(0));
    let mut h = Host::new(w, vec![Box::new(Starts(calls.clone()))]).defer();
    h.world.slots.get_mut(&machine).unwrap().accept = Some(Vec::new());
    assert!(matches!(
        h.perform(0, &first).unwrap(),
        Performed::Now(Err(_))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    h.world.slots.get_mut(&machine).unwrap().accept = None;
    for (n, e) in [(1, &first), (2, &next)] {
        let Performed::Later(ticket) = h.perform(1, e).unwrap() else {
            panic!("admitted {n}")
        };
        assert_eq!(h.world.slots_in_use(&machine), 1);
        assert!(matches!(
            h.perform(2, &first).unwrap(),
            Performed::Now(Err(_))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), n);
        let job = h.queued.pop().unwrap();
        let answers = h.settle(3, job.run()).unwrap();
        assert_eq!(answers[0].0, ticket);
        if n == 1 {
            assert_eq!(answers[0].1, Err("no program".into()));
        } else {
            assert!(
                answers[0]
                    .1
                    .as_ref()
                    .unwrap()
                    .iter()
                    .any(|e| matches!(e, Event::AgentNotStarted { .. }))
            );
        }
        assert!(h.world.requests.is_empty());
        assert_eq!(h.world.slots_in_use(&machine), 0);
    }
    assert!(matches!(
        h.perform(4, &first).unwrap(),
        Performed::Now(Ok(_))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(h.world.slots_in_use(&machine), 1);
}

fn chained_commands_keep_the_second_request_until_its_job_settles() {
    use crate::after_merge::tests::{merge, outcome, start_named};
    #[derive(Clone, Default)]
    struct Commands(Arc<Mutex<Vec<String>>>);
    impl Part for Commands {
        fn id(&self) -> &'static str {
            "commands"
        }
        fn carry_out(&mut self, e: &Effect, w: &World, _: u64) -> Outcome {
            let Effect::RunAfterMerge { project } = e else {
                return Outcome::NotMine;
            };
            let q = &w.projects[project].after_merge;
            self.0.lock().unwrap().push(
                q.running.as_ref().unwrap().commands[q.slot()]
                    .command
                    .clone(),
            );
            let done = outcome(w, project, true);
            let slot = w.slot_for(e).unwrap();
            Outcome::later(Work::blocking(move || (done, slot)))
        }
        fn settled(&mut self, note: Note, w: &World, _: u64) -> Outcome {
            let (done, slot) = *note.downcast::<(Event, crate::capacity::Slot)>().unwrap();
            assert!(w.granted(&slot), "request must precede settlement");
            Outcome::Done {
                events: vec![done],
                effects: vec![],
            }
        }
    }
    for deferred in [false, true] {
        let (mut w, p) = start_named();
        let [effect]: [Effect; 1] = merge(&mut w, &p, "1").try_into().unwrap();
        let slot = w.slot_for(&effect).unwrap();
        let machine = slot.machine.clone();
        w.apply(&Event::MachineSet {
            machine: machine.clone(),
            limits: crate::machine::Limits {
                commands: Some(1),
                ..Default::default()
            },
        });
        let calls = Commands::default();
        let mut h = Host::new(w, vec![Box::new(calls.clone())]);
        if deferred {
            h = h.defer();
        }
        h.recover(1).unwrap();
        if deferred {
            let first = h.queued.pop().unwrap();
            assert!(h.world.granted(&slot));
            h.settle(2, first.run()).unwrap();
            assert!(h.world.granted(&slot));
            let loaded = World::from_loaded(h.world.objects(), BTreeMap::new());
            assert_eq!(loaded.holders(&machine, true), [effect.describe()]);
            assert!(loaded.granted(&slot));
            h.recover(3).unwrap();
            assert_eq!(h.queued.len(), 1);
            let second = h.queued.pop().unwrap();
            h.settle(4, second.run()).unwrap();
        }
        assert_eq!(*calls.0.lock().unwrap(), ["make build", "make deploy"]);
        assert!(h.world.requests.is_empty());
        assert!(h.world.holders(&machine, true).is_empty());
        let order: Vec<_> = h
            .logged()
            .iter()
            .filter_map(|(_, e)| match e {
                Event::SlotRequested { .. } => Some("take"),
                Event::SlotReleased { .. } => Some("release"),
                Event::AfterMergeRan { .. } => Some("done"),
                _ => None,
            })
            .collect();
        assert_eq!(
            order,
            ["take", "release", "done", "take", "release", "done"],
            "deferred {deferred}"
        );
    }
}

fn a_command_that_waits_on_work_is_answered_when_the_work_comes_back() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    h.handle(1, synced("1")).expect("sync");
    let close = Effect::Close {
        issue: IssueId::new("ankh", "1"),
    };
    let Performed::Later(ticket) = h.perform(1, &close).expect("perform") else {
        panic!("waits on work");
    };
    let jobs = h.flush(1).expect("flush").jobs;
    let finished: Vec<Finished> = jobs.into_iter().map(Job::run).collect();
    let mut answers = Vec::new();
    for f in finished {
        answers.extend(h.settle(2, f).expect("settle"));
    }
    assert_eq!(
        answers,
        [(
            ticket,
            Ok(vec![Event::Told {
                issue: IssueId::new("ankh", "1"),
                upto: 0,
            }])
        )]
    );
}

fn a_command_whose_work_is_lost_with_a_reload_is_answered_with_why() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    h.handle(1, synced("1")).expect("sync");
    let close = Effect::Close {
        issue: IssueId::new("ankh", "1"),
    };
    let Performed::Later(ticket) = h.perform(1, &close).expect("perform") else {
        panic!("waits on work");
    };
    let jobs = h.reload(World::from_loaded(h.world().objects(), BTreeMap::new()));
    assert_eq!(jobs.len(), 2);
    let why = "the work of slow was not started, because the store did not keep the change it \
               rests on: the disk is full";
    let mut answers = Vec::new();
    for job in jobs {
        let (_, back) = job.split();
        let lost = back.with(Box::new(crate::work::Lost(why.into())));
        answers.extend(h.settle(2, lost).expect("settle"));
    }
    assert_eq!(answers, [(ticket, Err(why.to_string()))]);
    assert!(h.performing.is_empty(), "no ticket is left waiting");
    assert!(slow.ran.lock().expect("ran").is_empty(), "nothing ran");
}

fn a_command_whose_work_fails_is_answered_with_why_and_lists_no_problem() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    let close = Effect::Close {
        issue: IssueId::new("ankh", "13"),
    };
    let Performed::Later(ticket) = h.perform(1, &close).expect("perform") else {
        panic!("waits on work");
    };
    let mut answers = Vec::new();
    for job in h.flush(1).expect("flush").jobs {
        answers.extend(h.settle(2, job.run()).expect("settle"));
    }
    assert_eq!(
        answers,
        [(ticket, Err("the tracker refused it".to_string()))]
    );
    assert!(h.problems().is_empty(), "{:?}", h.problems());
}

fn work_that_fails_lists_its_effect_as_a_problem_until_it_is_done() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    let close = |key: &str| Effect::Close {
        issue: IssueId::new("ankh", key),
    };
    let (part, outcome) = h.offer(&close("13"), 0);
    let mut stack = Vec::new();
    h.take(
        &mut stack,
        part,
        Origin {
            request: None,
            slot: None,
            checking: None,
            effect: Some(close("13").describe()),
            ticket: None,
        },
        outcome,
    );
    for job in h.flush(1).expect("flush").jobs {
        h.settle(2, job.run()).expect("settle");
    }
    assert_eq!(
        h.problems()
            .get(&close("13").describe())
            .map(String::as_str),
        Some("the tracker refused it")
    );
}

fn a_host_that_does_not_defer_runs_work_in_place_depth_first() {
    let slow = Slow::default();
    let mut h = Host::new(
        World::default(),
        vec![
            Box::new(Brains),
            Box::new(Slow {
                ran: Arc::clone(&slow.ran),
                journal: slow.journal.clone(),
            }),
        ],
    );
    for e in setup(2) {
        h.handle(0, e).expect("setup");
    }
    h.handle(1, synced("1")).expect("sync");
    assert_eq!(
        slow.ran.lock().expect("ran").len(),
        1,
        "ran as it was decided"
    );
    assert!(matches!(
        h.world().agents[&AgentId::new("refiner-1")].state,
        AgentState::Working { .. }
    ));
    let close = Effect::Close {
        issue: IssueId::new("ankh", "1"),
    };
    assert_eq!(
        h.perform(1, &close).expect("perform"),
        Performed::Now(Ok(vec![Event::Told {
            issue: IssueId::new("ankh", "1"),
            upto: 0,
        }]))
    );
}

fn flush_names_the_earliest_time_a_part_asked_for() {
    struct Later(u64);
    impl Part for Later {
        fn id(&self) -> &'static str {
            "later"
        }
        fn due(&mut self, _world: &World, now_ms: u64) -> Due {
            Due::at(now_ms + self.0)
        }
    }
    struct Never;
    impl Part for Never {
        fn id(&self) -> &'static str {
            "never"
        }
    }
    let mut h = Host::new(
        World::default(),
        vec![Box::new(Later(30_000)), Box::new(Never)],
    )
    .defer();
    assert_eq!(h.flush(1_000).expect("flush").next_ms, Some(31_000));
    let mut none = Host::new(World::default(), vec![Box::new(Never)]);
    assert_eq!(
        none.flush(1_000).expect("flush").next_ms,
        None,
        "nothing due: no clock"
    );
}

#[test]
fn an_unapplied_project_file_a_failed_removal_and_a_full_disk_are_listed_until_resolved() {
    a_project_file_that_was_not_applied_is_listed_until_one_is();
    a_failed_removal_is_listed_while_it_is_asked_for_and_goes_once_its_project_leaves();
    a_machine_below_its_disk_limit_is_listed_under_problems_until_it_has_room_again();
    a_full_disk_rings_once_per_crossing_on_the_claiming_machine();
}

fn a_project_file_that_was_not_applied_is_listed_until_one_is() {
    let mut h = host(Vec::new());
    let read = |commit: &str, text: &str| Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: commit.into(),
        text: Some(text.into()),
        briefs: Default::default(),
    };
    h.handle(1, read("bad2222222222222", "[checks\n"))
        .expect("logged");
    h.advance(2).expect("advanced");
    let key = "ankh's .temet-work/config.toml at bad222222222";
    let line = h.problems().get(key).cloned().expect("listed");
    assert!(line.ends_with("; every key keeps its default"), "{line}");
    let status = crate::text::text(h.world(), h.problems());
    assert!(
        status.contains(&format!("Problems\n  {key}: {line}\n")),
        "{status}"
    );
    let view = crate::view::View::new(h.world(), h.problems());
    assert_eq!(view.problems.get(key), Some(&line));
    h.handle(3, read("bad3333333333333", "[merge]\nhow = \"fast\"\n"))
        .expect("logged");
    h.advance(4).expect("advanced");
    let listed: Vec<&String> = h
        .problems()
        .keys()
        .filter(|k| crate::files::of_a_project_file(k))
        .collect();
    assert_eq!(listed, ["ankh's .temet-work/config.toml at bad333333333"]);
    h.handle(5, read("c0ffee55555555", "[checks]\nci = false\n"))
        .expect("logged");
    h.advance(6).expect("advanced");
    assert!(
        !h.problems()
            .keys()
            .any(|k| crate::files::of_a_project_file(k)),
        "{:?}",
        h.problems()
    );
    h.world.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["hex".into()],
            default: Some("hex".into()),
            takes: [(
                "hex".into(),
                crate::settings::Takes {
                    models: vec!["opus".into()],
                    efforts: vec!["low".into(), "high".into()],
                    ..Default::default()
                },
            )]
            .into(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    );
    let flow = |commit: &str, effort: &str| Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: commit.into(),
        text: None,
        briefs: [(
            crate::flow::FILE.into(),
            format!(
                "[[stage]]\nname = 'build'\ncheckout = 'worktree'\n\
             [[stage]]\nname = 'review'\nreviewers = ['vimes']\neffort = '{effort}'\n"
            ),
        )]
        .into(),
    };
    let mut bad = flow("bad4444444444444", "unknown");
    if let Event::ProjectFileRead { briefs, .. } = &mut bad {
        let text = briefs.get_mut(crate::flow::FILE).unwrap();
        *text = text.replace(
            "['vimes']",
            "[{ agent='vimes', program='unknown', model='unknown', effort='urgent', typo=true }]",
        );
        text.push_str("program='unknown'\nreviewer_models = { ghost='opus' }\n");
    }
    h.handle(7, bad).expect("logged");
    h.advance(8).expect("advanced");
    let key = "ankh's .temet/flow.toml at bad444444444";
    let line = h.problems().get(key).expect("stage problem");
    for problem in [
        "stage review effort",
        "stage review program",
        "stage review reviewer vimes program",
        "stage review reviewer vimes model",
        "stage review reviewer vimes effort",
        "reviewer vimes has an unknown key typo",
        "reviewer_models names unknown reviewer ghost",
    ] {
        assert!(line.contains(problem), "{problem}: {line}");
    }
    let status = crate::text::text(h.world(), h.problems());
    assert!(
        status.contains(&format!("Problems\n  {key}: {line}\n")),
        "{status}"
    );
    assert_eq!(
        crate::view::View::new(h.world(), h.problems())
            .problems
            .get(key),
        Some(line)
    );
    h.handle(9, flow("c0ffee66666666", "high")).expect("logged");
    h.advance(10).expect("advanced");
    assert!(
        !h.problems()
            .keys()
            .any(|k| crate::files::of_a_project_file(k)),
        "{:?}",
        h.problems()
    );
    assert!(!crate::text::text(h.world(), h.problems()).contains(key));
}

/// A part whose every worktree removal fails, as on a machine that cannot be
/// reached.
struct Unremovable;

impl Part for Unremovable {
    fn id(&self) -> &'static str {
        "unremovable"
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::RemoveWorktree { .. } => Outcome::Failed("morpork cannot be reached".into()),
            _ => Outcome::NotMine,
        }
    }
}

fn a_failed_removal_is_listed_while_it_is_asked_for_and_goes_once_its_project_leaves() {
    let mut h = host(vec![Box::new(Unremovable)]);
    let removal = Effect::RemoveWorktree {
        folder: FolderId::new("ankh/2"),
        project: ProjectId::new("ankh"),
        machine: MachineId::new("morpork"),
        checkout: "/srv/ankh".into(),
        path: "/srv/worktrees/ankh/2".into(),
    };
    h.handle(
        0,
        Event::FolderAdded {
            folder: FolderId::new("ankh/2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/worktrees/ankh/2".into(),
            kind: crate::model::FolderKind::Worktree {
                checkout: "/srv/ankh".into(),
            },
        },
    )
    .expect("added");
    h.handle(
        1,
        Event::FolderRemoved {
            folder: FolderId::new("ankh/2"),
        },
    )
    .expect("removed");
    let line = |h: &Host| h.problems().get(&removal.describe()).cloned();
    let failed = Some("morpork cannot be reached".to_string());
    assert_eq!(line(&h), failed);
    h.advance(2).expect("tick");
    assert_eq!(line(&h), failed, "asked again, and failed again");

    h.handle(
        3,
        Event::ProjectRemoved {
            project: ProjectId::new("ankh"),
        },
    )
    .expect("project removed");
    h.advance(4).expect("tick");
    assert_eq!(line(&h), None, "{:?}", h.problems());
}

/// Delivers notices by keeping them, as a part that posts them would.
#[derive(Clone, Default)]
struct Bell {
    told: Arc<Mutex<Vec<crate::notice::Notice>>>,
    problem: Arc<Mutex<Option<String>>>,
}

impl Bell {
    fn told(&self) -> Vec<crate::notice::Notice> {
        self.told.lock().expect("told").clone()
    }
}

impl Part for Bell {
    fn id(&self) -> &'static str {
        "bell"
    }
    fn delivers_notices(&self) -> bool {
        true
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        let Effect::Notify { notice } = effect else {
            return Outcome::NotMine;
        };
        self.told.lock().expect("told").push(notice.clone());
        Outcome::done()
    }
    fn problem(&self) -> Option<String> {
        self.problem.lock().expect("problem").clone()
    }
}

/// Reports the events it is given once, at the next call of `due`, and lists
/// the problem it is set to.
#[derive(Clone, Default)]
struct Feed {
    events: Arc<Mutex<Vec<Event>>>,
    problem: Arc<Mutex<Option<String>>>,
}

impl Part for Feed {
    fn id(&self) -> &'static str {
        "feed"
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        Due {
            events: std::mem::take(&mut *self.events.lock().expect("events")),
            ..Due::nothing()
        }
    }
    fn problem(&self) -> Option<String> {
        self.problem.lock().expect("problem").clone()
    }
}

fn notifying() -> Vec<Event> {
    vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::SettingSet {
            scope: crate::settings::Scope::Project(ProjectId::new("ankh")),
            role: None,
            key: "notify".into(),
            value: crate::settings::Value::Text("env:HOOK".into()),
            by: "person".into(),
        },
    ]
}

fn sync_in_m1(key: &str, closed: bool) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed,
    }
}

fn the_watch() -> Event {
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }
}

fn ready_for_review() -> Event {
    Event::PullRequestReady {
        issue: IssueId::new("ankh", "1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

fn reviewed(round: u8, approve: bool) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: IssueId::new("ankh", "1"),
        round,
        verdict: if approve {
            crate::Verdict::Approve
        } else {
            crate::Verdict::Block {
                points: vec!["the pendulum still sticks".into()],
            }
        },
        failed: None,
        open: None,
    }
}

/// The events that take issue 1 from new to done, one stage at a time.
fn new_to_done() -> Vec<Event> {
    let mut events = notifying();
    events.extend([
        sync_in_m1("1", false),
        the_watch(),
        Event::PlanWritten {
            issue: IssueId::new("ankh", "1"),
            plan: Plan::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
        },
        ready_for_review(),
        reviewed(1, false),
        ready_for_review(),
        reviewed(2, true),
        Event::ChecksFinished {
            issue: IssueId::new("ankh", "1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
        Event::Merged {
            snapshot: None,
            commit: None,
            issue: IssueId::new("ankh", "1"),
            repo: None,
        },
    ]);
    events
}

fn moves(told: &[crate::notice::Notice]) -> Vec<(Stage, Stage)> {
    told.iter()
        .filter_map(|n| match n {
            crate::notice::Notice::Stage {
                issue,
                from,
                to,
                title,
            } => {
                assert_eq!((issue.key.as_str(), title.as_str()), ("1", "Mend clock 1"));
                Some((*from, *to))
            }
            _ => None,
        })
        .collect()
}

use crate::model::Stage;

#[test]
fn each_stage_change_after_the_start_is_one_notice_where_a_project_sends_them() {
    each_stage_change_is_one_notice_in_order();
    one_batch_that_moves_an_issue_twice_gives_two_notices();
    an_issue_first_seen_by_a_sync_gives_no_notice();
    a_host_started_on_a_log_gives_no_notice_for_what_it_holds();
    with_no_project_sending_notices_no_stage_change_is_told();
}

fn each_stage_change_is_one_notice_in_order() {
    let bell = Bell::default();
    let mut h = Host::new(World::default(), vec![Box::new(bell.clone())]);
    for e in new_to_done() {
        h.handle(0, e).expect("handle");
    }
    assert_eq!(
        moves(&bell.told()),
        [
            (Stage::New, Stage::Refining),
            (Stage::Refining, Stage::Ready),
            (Stage::Ready, Stage::Working),
            (Stage::Working, Stage::InReview { round: 1 }),
            (Stage::InReview { round: 1 }, Stage::Fixing { round: 1 }),
            (Stage::Fixing { round: 1 }, Stage::InReview { round: 2 }),
            (Stage::InReview { round: 2 }, Stage::Merging),
            (Stage::Merging, Stage::Done),
        ]
    );
}

fn one_batch_that_moves_an_issue_twice_gives_two_notices() {
    let (bell, feed) = (Bell::default(), Feed::default());
    let mut h = Host::new(
        World::default(),
        vec![Box::new(bell.clone()), Box::new(feed.clone())],
    );
    let events = new_to_done();
    for e in &events[..6] {
        h.handle(0, e.clone()).expect("handle");
    }
    let before = bell.told().len();
    feed.events
        .lock()
        .expect("events")
        .extend([ready_for_review(), reviewed(1, false)]);
    h.advance(0).expect("advance");
    assert_eq!(
        moves(&bell.told()[before..]),
        [
            (Stage::Working, Stage::InReview { round: 1 }),
            (Stage::InReview { round: 1 }, Stage::Fixing { round: 1 }),
        ]
    );
}

fn an_issue_first_seen_by_a_sync_gives_no_notice() {
    let bell = Bell::default();
    let mut h = Host::new(World::default(), vec![Box::new(bell.clone())]);
    for e in notifying() {
        h.handle(0, e).expect("handle");
    }
    h.handle(0, sync_in_m1("1", false)).expect("open");
    h.handle(0, sync_in_m1("2", true)).expect("done");
    assert_eq!(
        h.world().issues[&IssueId::new("ankh", "2")].stage,
        Stage::Done
    );
    assert!(bell.told().is_empty(), "{:?}", bell.told());
}

fn a_host_started_on_a_log_gives_no_notice_for_what_it_holds() {
    let bell = Bell::default();
    let (world, _) = World::replay(&new_to_done());
    let mut h = Host::new(world, vec![Box::new(bell.clone())]);
    h.advance(0).expect("advance");
    h.advance(1_000).expect("advance");
    assert!(bell.told().is_empty(), "{:?}", bell.told());
}

fn with_no_project_sending_notices_no_stage_change_is_told() {
    let bell = Bell::default();
    let mut h = Host::new(World::default(), vec![Box::new(bell.clone())]);
    for e in new_to_done()
        .into_iter()
        .filter(|e| !matches!(e, Event::SettingSet { .. }))
    {
        h.handle(0, e).expect("handle");
    }
    assert!(moves(&bell.told()).is_empty());
}

#[test]
fn a_choice_recorded_gives_one_notice_with_the_question_and_the_option_taken() {
    let bell = Bell::default();
    let mut h = Host::new(World::default(), vec![Box::new(bell.clone())]);
    for e in notifying() {
        h.handle(0, e).expect("handle");
    }
    h.handle(0, sync_in_m1("1", false)).expect("sync");
    let choice = crate::model::Decision {
        id: crate::ids::DecisionId(1),
        issue: IssueId::new("ankh", "1"),
        by: AgentId::new("author-1"),
        kind: crate::model::DecisionKind::Choice,
        question: "Which spring".into(),
        options: vec!["the brass one".into(), "the steel one".into()],
        chosen: 1,
        reason: "steel keeps its tension".into(),
        overturned_to: None,
        overturn_reason: String::new(),
        outcome: None,
        ran_as: None,
        cost: None,
        point: None,
    };
    h.handle(0, Event::DecisionMade { decision: choice })
        .expect("decided");
    assert_eq!(
        bell.told(),
        [crate::notice::Notice::Decision {
            issue: IssueId::new("ankh", "1"),
            title: "Mend clock 1".into(),
            question: "Which spring".into(),
            took: "the steel one".into(),
        }]
    );
}

#[derive(Clone, Default)]
struct Disk {
    readings: Arc<Mutex<BTreeMap<MachineId, crate::model::DiskReading>>>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}
impl Disk {
    fn sample(&self, machine: &str, read_ms: u64, free_bytes: u64) {
        self.readings.lock().unwrap().insert(
            MachineId::new(machine),
            crate::model::DiskReading {
                free_bytes,
                read_ms,
            },
        );
    }
    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::Relaxed)
    }
}
impl Part for Disk {
    fn id(&self) -> &'static str {
        "disk"
    }
    fn disk_free(&self) -> BTreeMap<MachineId, crate::model::DiskReading> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.readings.lock().unwrap().clone()
    }
}

fn a_machine_below_its_disk_limit_is_listed_under_problems_until_it_has_room_again() {
    let disk = Disk::default();
    disk.sample("local", 1, 5 * crate::disk::GB);
    let mut h = Host::new(World::default(), vec![Box::new(disk.clone())]);
    h.set_disk_limits(BTreeMap::from([(
        MachineId::new("local"),
        crate::disk::Limits::new(20, None),
    )]));
    h.advance(1).expect("tick");
    assert_eq!(
        h.problems().get("disk on local").map(String::as_str),
        Some(
            "5.0 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
             nothing starts there but a low_disk command"
        )
    );
    disk.sample("local", 2, 25 * crate::disk::GB);
    h.advance(2).expect("tick");
    assert_eq!(h.problems().get("disk on local"), None);
    disk.sample("local", 3, 0);
    h.set_disk_limits(BTreeMap::new());
    h.advance(3).expect("tick");
    assert_eq!(h.problems().get("disk on local"), None);
}

fn a_full_disk_rings_once_per_crossing_on_the_claiming_machine() {
    use crate::{
        Claims,
        disk::GB,
        schedule::tests::{Runs, flow, world},
    };
    let disk = Disk::default();
    let runs = Runs::default();
    let spec = "[[schedule]]\nname='cellar'\non='low_disk'\nrun='ring'\noverlap='allow'";
    let host = |w| {
        let mut h = Host::new(w, vec![Box::new(disk.clone()), Box::new(runs.clone())]);
        h.set_disk_limits(BTreeMap::from([(
            MachineId::new("local"),
            crate::disk::Limits::new(2, None),
        )]));
        h
    };
    let mut h = host(world(spec));
    let sample = |at, free| disk.sample("local", at, free);
    let mut found = Vec::new();
    for (now, reading, edges, clears, requests) in [
        (1, Some((1, 2 * GB)), 0, 0, 0),
        (2, Some((2, 2 * GB - 1)), 1, 0, 1),
        (3, Some((3, GB)), 0, 0, 0),
        (4, None, 0, 0, 0),
        (5, Some((1, 3 * GB)), 0, 0, 0),
        (400_000, Some((6, 3 * GB)), 0, 0, 0),
        (400_001, Some((400_001, GB)), 0, 0, 0),
        (400_002, Some((400_002, 2 * GB)), 0, 1, 0),
        (400_003, Some((400_003, 2 * GB)), 0, 0, 0),
        (400_004, Some((400_004, GB)), 1, 0, 2),
    ] {
        if let Some((read_ms, free)) = reading {
            sample(read_ms, free);
        } else {
            disk.readings.lock().unwrap().clear();
        }
        if now == 3 {
            h = host(World::from_loaded(h.world().objects(), BTreeMap::new()));
            h.handle(
                now,
                flow(&format!("{spec}\n{}", spec.replace("cellar", "loft"))),
            )
            .unwrap();
        }
        let calls = disk.calls();
        let batch = h.flush(now).unwrap().batch;
        assert_eq!(disk.calls(), calls + 1, "at {now}");
        assert_eq!(
            batch
                .changes
                .put
                .contains_key(&crate::objects::ObjectKey::RepositoryFeed(ProjectId::new(
                    "watch"
                ))),
            edges + clears > 0,
            "at {now}"
        );
        let ids: Vec<_> = batch
            .events
            .iter()
            .filter_map(|(_, e)| match e {
                Event::RepositoryChanged { change } => Some(change.id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), edges, "at {now}");
        found.extend(ids);
        assert_eq!(
            batch
                .events
                .iter()
                .filter(|(_, e)| matches!(e, Event::RepositoryObserved { .. }))
                .count(),
            clears,
            "at {now}"
        );
        let actual = runs.take();
        assert_eq!(actual.len(), requests, "at {now}");
        for run in actual {
            assert_eq!(run.lookup("event.machine").as_deref(), Some("local"));
            assert_eq!(run.lookup("event.kind").as_deref(), Some("low_disk"));
            assert_eq!(run.lookup("event.id").as_ref(), found.last());
        }
    }
    assert_ne!(found[0], found[1]);
    h.set_disk_limits(BTreeMap::from([(
        MachineId::new("local"),
        crate::disk::Limits::new(3, None),
    )]));
    h.flush(400_005).unwrap();
    assert!(runs.take().is_empty());
    sample(400_006, GB);
    h.flush(400_006).unwrap();
    assert_eq!(runs.take().len(), 2);
    h.set_disk_limits(BTreeMap::new());
    h.flush(400_007).unwrap();
    assert!(
        h.world().repository_feeds[&ProjectId::new("watch")]
            .disk
            .is_empty()
    );
    let mut paused = host(world(spec));
    paused.set_claims(Some(Claims::default()));
    sample(400_008, GB);
    assert!(paused.flush(400_008).unwrap().batch.events.is_empty());
    assert!(runs.take().is_empty());
    let mut claim = Claims::default();
    claim.projects.insert(ProjectId::new("watch"));
    paused.set_claims(Some(claim.clone()));
    paused.flush(400_009).unwrap();
    assert_eq!(
        runs.take().len(),
        1,
        "a new claimant sees the current reading"
    );
    paused.set_claims(Some(claim));
    paused.flush(400_010).unwrap();
    assert!(
        runs.take().is_empty(),
        "renewal does not repeat the crossing"
    );

    let mut multiple = host(world(spec));
    for event in setup(1).into_iter().take(2) {
        multiple.handle(400_011, event).unwrap();
    }
    multiple.set_disk_limits(
        [
            (MachineId::new("local"), crate::disk::Limits::new(2, None)),
            (MachineId::new("morpork"), crate::disk::Limits::new(2, None)),
        ]
        .into(),
    );
    disk.sample("local", 400_012, GB);
    disk.sample("morpork", 400_012, GB);
    let events = multiple.flush(400_012).unwrap().batch.events;
    let mut crossings = events
        .iter()
        .filter_map(|(_, e)| {
            if let Event::RepositoryChanged { change } = e
                && let crate::repository_change::Detail::LowDisk { machine, .. } = &change.detail
            {
                Some((change.project.to_string(), machine.to_string()))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    crossings.sort();
    assert_eq!(
        crossings,
        [
            ("ankh".into(), "local".into()),
            ("ankh".into(), "morpork".into()),
            ("watch".into(), "local".into())
        ]
    );
    assert_eq!(runs.take().len(), 1);
    assert!(multiple.flush(400_013).unwrap().batch.events.is_empty());
}

/// When the analyst tests run: far enough from 1970 for a 37-day trend read.
const ANALYST_NOW: u64 = 200 * crate::trend::DAY_MS;

/// Takes every effect it is offered, and records it; reports a running cost
/// for the clacks runtime, runs replays, and gives the readings in `readings`.
#[derive(Default)]
struct Recorder {
    refuse_start_until: u64,
    seen: Arc<Mutex<Vec<Effect>>>,
    readings: Arc<Mutex<BTreeMap<AgentId, crate::model::Reading>>>,
}

impl Recorder {
    /// The effects of the kind `pick` matches that it was offered.
    fn offered(seen: &Arc<Mutex<Vec<Effect>>>, pick: impl Fn(&Effect) -> bool) -> Vec<Effect> {
        seen.lock()
            .expect("seen")
            .iter()
            .filter(|e| pick(e))
            .cloned()
            .collect()
    }
}

impl Part for Recorder {
    fn id(&self) -> &'static str {
        "recorder"
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, now_ms: u64) -> Outcome {
        if let Effect::StartAgent {
            issue,
            role: Role::Reviewer,
            ..
        } = effect
            && let Some(r) = _world.issues.get(issue).and_then(|i| i.review_request())
        {
            assert_eq!(r.seats.len(), 1);
            assert_eq!(
                _world.next_unstarted_seat(issue, &[]).unwrap().2,
                r.seats[0]
            );
        }
        self.seen.lock().expect("seen").push(effect.clone());
        if matches!(effect, Effect::StartAgent { .. }) && now_ms < self.refuse_start_until {
            return Outcome::Failed("launch rate limit".into());
        }
        Outcome::Done {
            events: vec![],
            effects: vec![],
        }
    }
    fn cost_runtimes(&self) -> BTreeSet<String> {
        ["clacks".to_string()].into_iter().collect()
    }
    fn takes_replays(&self) -> bool {
        true
    }
    fn readings(&self) -> BTreeMap<AgentId, crate::model::Reading> {
        self.readings.lock().expect("readings").clone()
    }
}

/// A reading that has cost `cents`.
fn costing(cents: u64) -> crate::model::Reading {
    crate::model::Reading {
        context_tokens: 1,
        context_window: None,
        total_tokens: 1,
        cost_cents: Some(cents),
        requests: None,
    }
}

/// Project ankh and the group watch, which analyses it with an analyst on
/// the clacks runtime and an `analyst_budget` of `budget` cents.
fn analysing_world(budget: u64) -> World {
    World::replay(&[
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
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(vec![crate::model::Step::Analyse]),
            agents: [(
                Role::Analyst,
                crate::model::AgentSpec {
                    id: "deep".into(),
                    runtime: "clacks".into(),
                    model: "opus".into(),
                    effort: Some("high".into()),
                    escalate_to: None,
                },
            )]
            .into_iter()
            .collect(),
        },
        Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: None,
            key: "analyst_budget".into(),
            value: crate::settings::Value::Number(budget),
            by: "person".into(),
        },
        Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: None,
            key: crate::replay::REPLAY_BUDGET.into(),
            value: crate::settings::Value::Number(2000),
            by: "person".into(),
        },
    ])
    .0
}

/// A trend read taken at ANALYST_NOW that finds FALLEN below its interval:
/// a month of implement steps at one level, then a week of worse ones.
fn fallen_read() -> Event {
    let mut steps: Vec<crate::scores::StepScore> = (0..30)
        .map(|d| crate::trend::tests::step(ANALYST_NOW, 8.0 + f64::from(d), [1, 2][d as usize % 2]))
        .collect();
    steps.extend(
        [4, 5, 4]
            .iter()
            .enumerate()
            .map(|(n, r)| crate::trend::tests::step(ANALYST_NOW, 1.0 + n as f64 * 0.5, *r)),
    );
    Event::TrendsRead {
        read: Box::new(crate::trend::read(&steps, "rounds_after", ANALYST_NOW)),
    }
}

/// Offering `id` of analyst-1 in watch for ankh's `stage`, changing `change`,
/// standing at `state`.
fn offering_of(
    id: u64,
    stage: &str,
    change: crate::offering::Change,
    state: crate::offering::OfferingState,
) -> Event {
    Event::Offered {
        offering: Box::new(crate::offering::Offering {
            id: crate::ids::OfferingId(id),
            group: GroupId::new("watch"),
            analyst: AgentId::new("analyst-1"),
            project: ProjectId::new("ankh"),
            role: Role::Author,
            stage: stage.into(),
            score_group: format!("{stage}|b1|clacks/opus/high"),
            measure: "rounds_after".into(),
            pattern: "authors miss the rota's edge cases".into(),
            change,
            expects_fix: vec!["1".into()],
            expects_break: Vec::new(),
            offered_ms: ANALYST_NOW,
            state,
            replays: Vec::new(),
            working: None,
            working_cases: Vec::new(),
            holdout: None,
            steps: Vec::new(),
            experiment: None,
            filed: None,
            lesson: None,
            why: None,
        }),
    }
}

fn model_change() -> crate::offering::Change {
    crate::offering::Change::Agent {
        runtime: None,
        model: Some("opus".into()),
        effort: None,
    }
}

fn code_change() -> crate::offering::Change {
    crate::offering::Change::Code {
        title: "Check the rota".into(),
        text: "## What it is for\n\nThe rota.\n".into(),
    }
}

/// Claims for daemon `daemon`: the global stream when `global`, and `issues`.
fn claims_of(daemon: &str, global: bool, issues: &[IssueId]) -> crate::Claims {
    crate::Claims {
        daemon: daemon.into(),
        global,
        issues: issues.iter().cloned().collect(),
        ..crate::Claims::default()
    }
}

/// A host over `world` with a recorder, under `claims`, and what the recorder
/// was offered.
fn recorded(world: World, claims: Option<crate::Claims>) -> (Host, Arc<Mutex<Vec<Effect>>>) {
    let recorder = Recorder::default();
    let seen = recorder.seen.clone();
    let mut h = Host::new(world, vec![Box::new(recorder)]);
    h.set_claims(claims);
    (h, seen)
}

fn start_reviewer(issue: &IssueId, agent: AgentId) -> Event {
    start_on(issue, agent, Role::Reviewer)
}

fn start_on(issue: &IssueId, agent: AgentId, role: Role) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent,
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("clacks".into()),
        model: None,
        session_id: None,
    }
}

fn budget_review() -> (World, crate::review_requests::ReviewRead) {
    use crate::model::Stage;
    let issue = IssueId::new("ankh", "12");
    let reviewer = AgentId::new("reviewer-1");
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: issue.project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        sync_in_m1("12", false),
        the_watch(),
    ] {
        w.apply(&event);
    }
    let i = w.issues.get_mut(&issue).expect("issue");
    i.group = Some(GroupId::new("watch"));
    i.stage = Stage::InReview { round: 1 };
    i.round = 1;
    i.checks_ok = Some(true);
    w.apply_at(10, &start_reviewer(&issue, reviewer.clone()));
    let read = w.review_read(&reviewer).expect("first step");
    (w, read)
}

struct Reads(Arc<Mutex<usize>>);
impl Part for Reads {
    fn id(&self) -> &'static str {
        "changes"
    }
    fn carry_out(&mut self, _: &Effect, _: &World, _: u64) -> Outcome {
        Outcome::NotMine
    }
    fn gather(&self, _: &World, r: &crate::prompt::Request) -> Option<crate::prompt::Read> {
        let calls = self.0.clone();
        let r = r.clone();
        Some(Box::new(move || {
            *calls.lock().unwrap() += 1;
            r.unavailable("copy missing")
        }))
    }
}

fn gathering_a_change() {
    let (mut w, read) = budget_review();
    let id = read.issue;
    let i = w.issues.get_mut(&id).unwrap();
    i.pulls.insert(id.project.clone(), "57".into());
    let calls = Arc::new(Mutex::new(0));
    let recorder = Recorder::default();
    let seen = recorder.seen.clone();
    let mut h = Host::new(w, vec![Box::new(Reads(calls.clone())), Box::new(recorder)]).defer();
    let start = Effect::StartReview {
        issue: id.clone(),
        round: 1,
    };
    let offer = |h: &mut Host| {
        h.run_effects(1, vec![start.clone(), start.clone()])
            .unwrap()
    };
    offer(&mut h);
    assert_eq!(h.queued.len(), 1);
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(*calls.lock().unwrap(), 0);
    let job = h.queued.pop().unwrap();
    h.settle(2, job.run()).unwrap();
    h.run_effects(2, vec![start.clone()]).unwrap();
    assert_eq!(*calls.lock().unwrap(), 1);
    assert!(h.queued.is_empty());
    assert_eq!(Recorder::offered(&seen, |e| e == &start).len(), 1);
    assert!(h.problems.values().any(|s| s.contains("copy missing")));
    let mut approved = h.world.clone();
    let issue = approved.issues.get_mut(&id).unwrap();
    issue.heads.insert(id.project.clone(), "f00d".into());
    let heads = issue.pull_heads();
    issue.reviews.push(crate::model::Review {
        size: None,
        opened: None,
        took_ms: None,
        round: 1,
        reviewer: None,
        approve: true,
        points: vec![],
        states: vec![],
        replies: vec![],
        outcome: None,
        ran_as: None,
        tests: None,
        heads,
    });
    let reads = Arc::new(Mutex::new(0));
    let mut again = Host::new(approved, vec![Box::new(Reads(reads.clone()))]);
    for (approved, read) in [("f00d", 1), ("f00d", 1), ("beef", 2), ("beef", 2)] {
        let issue = again.world.issues.get_mut(&id).unwrap();
        let heads = &mut issue.reviews.last_mut().unwrap().heads;
        heads.get_mut(&id.project).unwrap().head = approved.into();
        again.run_effects(3, vec![start.clone()]).unwrap();
        assert_eq!(*reads.lock().unwrap(), read, "approved at {approved}");
    }
    for head in ["beef", "cafe"] {
        h.world
            .issues
            .get_mut(&id)
            .unwrap()
            .heads
            .insert(id.project.clone(), head.into());
        offer(&mut h);
    }
    let old = h.queued.remove(0);
    h.settle(3, old.run()).unwrap();
    assert!(
        h.world.gathered[&(id.clone(), "review".into())]
            .changes
            .is_none()
    );
    let lost = h.queued.pop().unwrap();
    h.set_claims(Some(claims_of("guild", false, &[])));
    h.settle(4, lost.run()).unwrap();
    assert!(h.world.gathered.is_empty());
    assert_eq!(*calls.lock().unwrap(), 3);
    assert_eq!(Recorder::offered(&seen, |e| e == &start).len(), 1);
}

fn an_arbiter_asked_for_by_an_author_reads_the_change_once() {
    let (mut w, read) = budget_review();
    let id = read.issue;
    w.agents.clear();
    let i = w.issues.get_mut(&id).unwrap();
    i.stage = crate::model::Stage::Working;
    i.pulls.insert(id.project.clone(), "57".into());
    i.questions.push(crate::model::Question {
        n: 1,
        from: AgentId::new("author-1"),
        from_role: Role::Author,
        text: "May the branch change the bell tower?".into(),
        options: Vec::new(),
        stall: false,
        moved: 0,
        ruled: None,
    });
    let calls = Arc::new(Mutex::new(0));
    let recorder = Recorder::default();
    let seen = recorder.seen.clone();
    let mut h = Host::new(w, vec![Box::new(Reads(calls.clone())), Box::new(recorder)]).defer();
    for at in 1..=3 {
        h.recover(at).unwrap();
        for job in std::mem::take(&mut h.queued) {
            h.settle(at, job.run()).unwrap();
        }
    }
    assert_eq!(*calls.lock().unwrap(), 1);
    assert!(
        !Recorder::offered(&seen, |e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        ))
        .is_empty()
    );
}

fn review_budget(scope: crate::settings::Scope, role: Option<Role>, limit: u64) -> Event {
    Event::SettingSet {
        scope,
        role,
        key: "review_requests".into(),
        value: crate::settings::Value::Number(limit),
        by: "person".into(),
    }
}

fn sample(at_ms: u64, total: u64) -> crate::model::SessionRequests {
    crate::model::SessionRequests {
        total,
        hour: None,
        step: None,
        at_ms,
    }
}

#[test]
fn reviewer_request_budget_is_optional_and_resolves_for_the_role() {
    use crate::settings::Scope;
    let (world, read) = budget_review();
    let (mut host, seen) = recorded(world, None);
    let observe = |host: &mut Host, total| {
        if let Some(event) = host.world().review_sample(&read, None, sample(11, total)) {
            host.handle(11, event).expect("usage");
        }
        seen.lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Effect::RequestVerdict { .. }))
            .count()
    };
    assert_eq!(observe(&mut host, 91), 0, "no budget");
    host.handle(11, review_budget(Scope::Global, None, 0))
        .expect("global");
    assert!(
        host.world()
            .review_sample(&read, None, sample(11, 1))
            .is_some(),
        "zero"
    );
    host.handle(
        11,
        review_budget(
            Scope::Project(read.issue.project.clone()),
            Some(Role::Reviewer),
            2,
        ),
    )
    .expect("project");
    assert_eq!(
        host.world()
            .setting_count(&read.issue, Some(Role::Author), "review_requests"),
        Some(0)
    );
    assert_eq!(observe(&mut host, 2), 0, "project reviewer limit");
    assert_eq!(observe(&mut host, 3), 1, "past the limit");
}

#[test]
fn reviewer_request_budget_is_spent_once_per_round() {
    use crate::settings::Scope;
    let (mut w, r) = budget_review();
    let issue = r.issue.clone();
    let reviewer = r.agent.clone();
    w.apply(&review_budget(
        Scope::Project(issue.project.clone()),
        Some(Role::Reviewer),
        2,
    ));
    assert!(
        w.review_sample(&r, None, sample(9, 99)).is_none(),
        "old reading"
    );
    for total in [0, 1, 2] {
        assert!(
            w.review_sample(&r, None, sample(12, total)).is_none(),
            "{total}"
        );
    }
    {
        use crate::model::{FlowState, ReviewState};
        let mut pair = w.clone();
        let next = AgentId::new("reviewer-3");
        pair.issues.get_mut(&issue).unwrap().flow = Some(FlowState {
            stage: "review".into(),
            generation: 7,
            review: Some(ReviewState {
                stage: "review".into(),
                round: 1,
                generation: 7,
                seats: vec!["vimes".into(), "carrot".into()],
                ..Default::default()
            }),
            ..Default::default()
        });
        pair.apply_at(
            11,
            &Event::AgentStage {
                location: None,
                agent: reviewer.clone(),
                stage: "review".into(),
                execution: 7,
                seat: Some("vimes".into()),
            },
        );
        pair.apply_at(12, &start_reviewer(&issue, next.clone()));
        assert_eq!(pair.agents[&next].seat.as_deref(), Some("carrot"));
        let mut sent = 0;
        for agent in [&reviewer, &next, &reviewer, &next] {
            let read = pair.review_read(agent).expect("both reviewers are active");
            if let Some(e) = pair.review_sample(&read, None, sample(13, 3)) {
                sent += pair
                    .apply_at(13, &e)
                    .iter()
                    .filter(|e| matches!(e, Effect::RequestVerdict { .. }))
                    .count();
            }
            assert!(pair.verdict_due(&read));
        }
        assert_eq!(sent, 2);
        let mut restored = World::from_loaded(pair.objects(), BTreeMap::new());
        for agent in [&reviewer, &next] {
            let read = restored.review_read(agent).unwrap();
            assert!(
                restored
                    .review_sample(&read, None, sample(14, 99))
                    .is_none()
            );
        }
        restored.agents.get_mut(&next).unwrap().execution = Some(6);
        assert!(restored.review_read(&next).is_none());
    }
    let owner = claims_of("watch", false, std::slice::from_ref(&issue));
    let crossing = w
        .review_sample(&r, None, sample(13, 3))
        .expect("past the limit");
    let loaded = || World::from_loaded(w.objects(), BTreeMap::new());
    let (mut follower, followed) = recorded(loaded(), Some(claims_of("guild", false, &[])));
    assert!(
        follower
            .world()
            .review_sample(&r, None, sample(13, 3))
            .is_none()
    );
    follower.follow(13, &crossing).expect("follow");
    follower.set_claims(Some(owner.clone()));
    assert!(
        follower
            .world()
            .review_sample(&r, None, sample(14, 4))
            .is_none()
    );
    assert!(
        !followed
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Effect::RequestVerdict { .. }))
    );
    let (mut h, seen) = recorded(loaded(), Some(owner));
    let asks = || {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Effect::RequestVerdict { .. }))
            .count()
    };
    assert_eq!(asks(), 0);
    h.handle(13, crossing.clone()).expect("first crossing");
    h.handle(14, crossing).expect("duplicate");
    assert_eq!(asks(), 1);
    let mut reloaded = World::from_loaded(h.world().objects(), BTreeMap::new());
    assert!(reloaded.review_sample(&r, None, sample(15, 10)).is_none());
    reloaded.apply_at(
        15,
        &Event::AgentChanged {
            agent: reviewer.clone(),
            state: AgentState::Ended,
            lost: false,
        },
    );
    let replacement = AgentId::new("reviewer-2");
    reloaded.apply_at(16, &start_reviewer(&issue, replacement.clone()));
    let retry = reloaded.review_read(&replacement).expect("replacement");
    assert!(
        reloaded
            .review_sample(&retry, None, sample(17, 20))
            .is_none()
    );
    assert!(!reloaded.verdict_due(&r));
    let mut blocked = reviewed(1, false);
    if let Event::ReviewFinished { issue: i, .. } = &mut blocked {
        *i = issue.clone();
    }
    h.handle(18, blocked).expect("revise");
    assert!(!h.world().verdict_due(&r));
    let mut ready = ready_for_review();
    if let Event::PullRequestReady { issue: i, .. } = &mut ready {
        *i = issue.clone();
    }
    h.handle(19, ready).expect("ready");
    h.handle(
        20,
        Event::ChecksFinished {
            issue: issue.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        },
    )
    .expect("checked");
    let second = h.world().review_read(&reviewer).expect("next round");
    assert_eq!(second.round, 2);
    assert!(
        h.world().review_sample(&r, None, sample(21, 31)).is_none(),
        "old step"
    );
    let continued = |at_ms, count| crate::model::SessionRequests {
        step: Some(count),
        ..sample(at_ms, 33 + count)
    };
    assert_eq!(h.world().continued_review_start(&second), Some(19));
    assert!(
        h.world()
            .review_sample(&second, Some(sample(17, 30)), sample(21, 33))
            .is_none(),
        "unknown step count"
    );
    let baseline = h
        .world()
        .review_sample(&second, Some(sample(17, 30)), continued(21, 2))
        .expect("baseline");
    h.handle(21, baseline).expect("record");
    assert_eq!(asks(), 1);
    let next = World::from_loaded(h.world().objects(), BTreeMap::new());
    let verdict = next
        .review_sample(&second, None, continued(22, 3))
        .expect("second crossing");
    h.handle(22, verdict).expect("second verdict");
    assert_eq!(asks(), 2);
    assert!(
        h.world()
            .review_sample(&second, None, continued(23, 6))
            .is_none()
    );
}

fn is_replay(e: &Effect) -> bool {
    matches!(e, Effect::Replay { .. })
}

fn is_analyse(e: &Effect) -> bool {
    matches!(e, Effect::Analyse { .. })
}

#[test]
fn a_daemon_that_follows_runs_no_analysis_or_replay_and_files_only_as_holder() {
    a_daemon_without_the_global_claim_starts_no_analysis_wants_no_trend_read_and_runs_no_replay();
    a_daemon_that_follows_a_holdout_start_runs_no_replay();
    a_daemon_that_follows_a_code_variant_files_no_issue();
    a_filed_issue_whose_variant_was_withdrawn_while_nobody_held_it_is_closed_by_its_next_holder();
}

fn a_daemon_without_the_global_claim_starts_no_analysis_wants_no_trend_read_and_runs_no_replay() {
    let mut world = analysing_world(500);
    world.apply(&fallen_read());
    world.apply(&offering_of(
        1,
        "review",
        model_change(),
        crate::offering::OfferingState::Checking,
    ));
    let now = ANALYST_NOW + crate::trend::DAY_MS;

    let (mut lancre, seen) = recorded(world.clone(), Some(claims_of("lancre", false, &[])));
    lancre.recover(now).expect("recover");
    lancre.advance(now).expect("advance");
    assert!(
        !logged(&lancre).iter().any(|e| matches!(
            e,
            Event::AnalysisStarted { .. } | Event::OfferingReplayStarted { .. }
        )),
        "{:?}",
        logged(&lancre)
    );
    assert!(Recorder::offered(&seen, |e| is_analyse(e) || is_replay(e)).is_empty());
    assert_eq!(lancre.trends_wanted(now), None);

    let (mut ankh, seen) = recorded(world, Some(claims_of("ankh", true, &[])));
    ankh.recover(now).expect("recover");
    assert!(
        logged(&ankh)
            .iter()
            .any(|e| matches!(e, Event::AnalysisStarted { .. })),
        "{:?}",
        logged(&ankh)
    );
    assert!(!Recorder::offered(&seen, is_analyse).is_empty());
    assert_eq!(Recorder::offered(&seen, is_replay).len(), 1);
    assert!(ankh.trends_wanted(now).is_some());
}

fn a_daemon_that_follows_a_holdout_start_runs_no_replay() {
    let mut world = analysing_world(500);
    world.apply(&offering_of(
        1,
        "implement",
        model_change(),
        crate::offering::OfferingState::Holdout,
    ));
    let (mut lancre, seen) = recorded(world, Some(claims_of("lancre", true, &[])));
    lancre
        .follow(
            ANALYST_NOW,
            &Event::OfferingReplayStarted {
                id: crate::ids::OfferingId(1),
                set: crate::cases::Side::Holdout,
                run_ms: ANALYST_NOW,
                tries: 1,
            },
        )
        .expect("follow");
    let o = &lancre.world().offerings[&crate::ids::OfferingId(1)];
    assert_eq!(o.replays.len(), 1, "the start is applied");
    assert!(Recorder::offered(&seen, is_replay).is_empty());
    assert!(logged(&lancre).is_empty(), "{:?}", logged(&lancre));
}

fn a_daemon_that_follows_a_code_variant_files_no_issue() {
    let (mut lancre, seen) = recorded(analysing_world(500), Some(claims_of("lancre", true, &[])));
    lancre
        .follow(
            ANALYST_NOW,
            &offering_of(
                1,
                "implement",
                code_change(),
                crate::offering::OfferingState::Checking,
            ),
        )
        .expect("follow");
    assert!(
        lancre
            .world()
            .offerings
            .contains_key(&crate::ids::OfferingId(1))
    );
    assert!(Recorder::offered(&seen, |e| matches!(e, Effect::File { .. })).is_empty());
}

fn a_filed_issue_whose_variant_was_withdrawn_while_nobody_held_it_is_closed_by_its_next_holder() {
    let issue = IssueId::new("ankh", "77");
    let mut world = analysing_world(500);
    for e in [
        offering_of(
            1,
            "implement",
            code_change(),
            crate::offering::OfferingState::Checking,
        ),
        Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Check the rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 77,
            from_outside: false,
            closed: false,
        },
        Event::IssueFiled {
            unlabelled: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("analyst-1"),
            issue: issue.clone(),
            title: "Check the rota".into(),
            milestone: None,
            unlinked: Vec::new(),
        },
    ] {
        world.apply(&e);
    }
    assert_eq!(
        world.offerings[&crate::ids::OfferingId(1)].filed,
        Some(issue.clone())
    );
    let close = |e: &Effect| matches!(e, Effect::Close { issue: i } if *i == issue);

    let (mut ankh, ankh_seen) = recorded(world.clone(), Some(claims_of("ankh", true, &[])));
    let withdrawn = crate::offering::overturn_offering(
        ankh.world(),
        None,
        crate::ids::OfferingId(1),
        crate::offering::Gate::Offer,
        "Vimes wants no rota checks",
        ANALYST_NOW,
    )
    .expect("a person's withdrawal");
    ankh.handle(ANALYST_NOW, withdrawn.clone()).expect("handle");
    ankh.recover(ANALYST_NOW).expect("recover");
    assert!(Recorder::offered(&ankh_seen, close).is_empty());

    let (mut lancre, seen) = recorded(world, Some(claims_of("lancre", false, &[])));
    lancre.follow(ANALYST_NOW, &withdrawn).expect("follow");
    lancre.recover(ANALYST_NOW).expect("recover");
    assert!(Recorder::offered(&seen, close).is_empty());
    lancre.set_claims(Some(claims_of(
        "lancre",
        false,
        std::slice::from_ref(&issue),
    )));
    lancre.recover(ANALYST_NOW + 1).expect("recover");
    assert_eq!(Recorder::offered(&seen, close).len(), 1);
}

#[test]
fn an_analyst_over_budget_is_stopped_and_a_trend_read_is_wanted_once_a_day() {
    an_analyst_over_its_budget_is_stopped();
    a_trend_read_is_wanted_once_a_day_and_again_only_an_hour_after_no_read_came();
}

fn an_analyst_over_its_budget_is_stopped() {
    let mut world = analysing_world(500);
    world.apply(&fallen_read());
    let recorder = Recorder::default();
    let seen = recorder.seen.clone();
    let readings = recorder.readings.clone();
    let mut h = Host::new(world, vec![Box::new(recorder)]);
    let watch = GroupId::new("watch");
    let started = |agent: &str| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role: Role::Analyst,
        issue: None,
        machine: MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("clacks".into()),
        model: None,
        session_id: None,
    };

    h.advance(ANALYST_NOW).expect("advance");
    let first = h
        .world()
        .analysing(&watch)
        .expect("an analysis")
        .agent
        .clone();
    assert_eq!(first, AgentId::new("analyst-1"));
    h.handle(ANALYST_NOW, started("analyst-1")).expect("start");
    readings.lock().unwrap().insert(first.clone(), costing(300));
    h.advance(ANALYST_NOW + 1).expect("advance");

    h.handle(ANALYST_NOW + 2, started("analyst-2"))
        .expect("start");
    h.handle(
        ANALYST_NOW + 3,
        Event::AgentChanged {
            agent: first.clone(),
            state: AgentState::Ended,
            lost: false,
        },
    )
    .expect("end");
    assert_eq!(
        h.world().agents[&first].used.and_then(|u| u.cost_cents),
        Some(300)
    );
    let second = AgentId::new("analyst-2");
    let analysis = h.world().analysing(&watch).expect("still running");
    assert_eq!(analysis.agent, second);
    assert_eq!(analysis.agents, vec![first.clone(), second.clone()]);

    {
        let mut r = readings.lock().unwrap();
        r.remove(&first);
        r.insert(second.clone(), costing(150));
    }
    h.advance(ANALYST_NOW + 4).expect("advance");
    assert!(h.world().analysing(&watch).is_some(), "{:?}", logged(&h));
    let stop = |e: &Effect| matches!(e, Effect::StopAgent { agent } if *agent == second);
    assert!(Recorder::offered(&seen, stop).is_empty());

    readings
        .lock()
        .unwrap()
        .insert(second.clone(), costing(250));
    h.advance(ANALYST_NOW + 5).expect("advance");
    assert!(
        logged(&h).iter().any(|e| matches!(
            e,
            Event::AnalysisEnded {
                end: crate::offering::AnalysisEnd::Budget { cents: 550, .. },
                ..
            }
        )),
        "{:?}",
        logged(&h)
    );
    assert!(h.world().analysing(&watch).is_none());
    assert_eq!(Recorder::offered(&seen, stop).len(), 1);
}

fn a_trend_read_is_wanted_once_a_day_and_again_only_an_hour_after_no_read_came() {
    let (mut h, _) = recorded(analysing_world(500), None);
    let hour = crate::offering::TRENDS_RETRY_MS;
    let day = crate::trend::DAY_MS;
    let back = (crate::trend::RECENT_DAYS + crate::trend::BASE_DAYS) * day;
    let t = ANALYST_NOW;

    assert_eq!(h.trends_wanted(t), Some((t - back, "rounds_after".into())));
    assert_eq!(h.trends_wanted(t + 1), None, "asked already");
    assert_eq!(h.trends_wanted(t + hour - 1), None, "within the hour");
    assert_eq!(
        h.trends_wanted(t + hour),
        Some((t + hour - back, "rounds_after".into())),
        "no read came in an hour"
    );

    let read_at = t + hour + 1;
    h.handle(
        read_at,
        Event::TrendsRead {
            read: Box::new(crate::trend::read(&[], "rounds_after", read_at)),
        },
    )
    .expect("read");
    assert_eq!(h.trends_wanted(read_at + 2 * hour), None, "read today");
    assert_eq!(h.trends_wanted(read_at + day - 1), None, "not a day yet");
    assert!(h.trends_wanted(read_at + day).is_some(), "a day on");
}

fn idle_and_following_hosts_start_no_selected_session() {
    let id = ankh_one();
    let mut log = setup(1);
    if let Some(Event::GroupCreated { queue_low, .. }) = log.last_mut() {
        *queue_low = Some(0);
    }
    log.extend([
        Event::Held,
        synced("1"),
        Event::IssueFlowsEnabled,
        crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"plan","brief":"Plan the rota."},
                {"name":"implement","checkout":"worktree"},
                {"name":"merge","merge":true}
            ]),
            1,
        ),
        Event::Resumed,
    ]);
    let (w, effects) = World::replay(&log);
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::StartAgent { .. }))
            .count(),
        1
    );
    let selected = &w.issues[&id].selection;
    assert_eq!(selected.stages.len(), 1);
    let reload = || World::from_loaded(w.objects(), Default::default());
    let (mut follower, seen) = recorded(reload(), Some(crate::Claims::default()));
    follower.recover(1).unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert!(follower.flush(2).unwrap().batch.events.is_empty());
    let recorder = Recorder::default();
    let seen = recorder.seen.clone();
    let mut holder = Host::new(
        reload(),
        vec![
            Box::new(Brains),
            Box::new(Terms::default()),
            Box::new(recorder),
        ],
    );
    holder.recover(1).unwrap();
    let batch = holder.flush(2).unwrap().batch;
    assert_eq!(
        batch
            .events
            .iter()
            .filter(|(_, e)| matches!(e, Event::AgentStarted { .. }))
            .count(),
        1
    );
    let resumed = World::from_loaded(holder.world().objects(), Default::default());
    holder.reload(resumed);
    holder.recover(3).unwrap();
    let idle = holder.flush(4).unwrap().batch;
    assert_eq!(&holder.world().issues[&id].selection, selected);
    assert!(idle.events.is_empty());
    assert!(
        Recorder::offered(&seen, |e| matches!(
            e,
            Effect::Brief { .. } | Effect::StartAgent { .. }
        ))
        .is_empty()
    );
    only_the_claimant_closes_an_issue_with_its_finding();
}

fn only_the_claimant_closes_an_issue_with_its_finding() {
    let id = ankh_one();
    let mut log = setup(1);
    if let Some(Event::GroupCreated { queue_low, .. }) = log.last_mut() {
        *queue_low = Some(0);
    }
    log.extend([synced("1"), Event::IssueFlowsEnabled]);
    let mut w = World::replay(&log).0;
    let i = w.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.review_ok = true;
    i.plan = Some(Plan {
        change: Some(crate::finding::Change::Nothing),
        finding: Some("The clock is right.".into()),
        ..Default::default()
    });
    i.selection.closing = Some(crate::finding::Closing {
        comment: crate::finding::Comment::Posted,
        problem: Some("locked".into()),
        retry_ms: Some(50),
        ..Default::default()
    });
    let reload = |w: &World| World::from_loaded(w.objects(), Default::default());
    let pass = |h: &mut Host, n| {
        h.advance(n).unwrap();
        h.recover(n).unwrap();
        crate::view::issue_view(&h.world, &h.world.issues[&id]);
    };
    let (mut follower, others) = recorded(reload(&w), Some(Default::default()));
    let (mut holder, seen) = recorded(reload(&w), None);
    for n in [1, 2, 49] {
        pass(&mut follower, n);
        pass(&mut holder, n);
    }
    assert_eq!(Recorder::offered(&seen, |_| true), [], "before the retry");
    assert!(holder.problems()["finding of ankh#1"].contains("locked"));
    holder.advance(50).unwrap();
    pass(&mut follower, 50);
    let close = [Effect::CloseFinding { issue: id.clone() }];
    assert_eq!(Recorder::offered(&seen, |_| true), close);
    assert_eq!(Recorder::offered(&others, |_| true), []);

    follower.set_claims(None);
    follower.advance(51).unwrap();
    assert_eq!(Recorder::offered(&others, |_| true), close, "taken over");
    let closed = Event::FindingClosed {
        issue: id.clone(),
        plan: 0,
        execution: 0,
    };
    follower.handle(52, closed).unwrap();
    others.lock().unwrap().clear();
    pass(&mut follower, 200);
    assert_eq!(Recorder::offered(&others, |_| true), []);
    assert_eq!(follower.world.issues[&id].stage, Stage::Done);
    assert!(follower.problems().is_empty());
}

fn workflow_action(e: &Effect) -> bool {
    matches!(
        e,
        Effect::StartAgent { .. }
            | Effect::Prepare { .. }
            | Effect::PrepareReview { .. }
            | Effect::RunBugTest { .. }
            | Effect::RequestFix { .. }
            | Effect::StartReview { .. }
            | Effect::RunStage { .. }
            | Effect::Merge { .. }
            | Effect::RunMergeCheck { .. }
            | Effect::RunAfterMerge { .. }
            | Effect::Run { .. }
    )
}

/// Ends each merge check and merge it is asked for only when its job is settled.
#[derive(Clone, Default)]
struct Merger(Arc<Mutex<Vec<Effect>>>, Option<Effect>);

impl Part for Merger {
    fn id(&self) -> &'static str {
        "merger"
    }
    fn carry_out(&mut self, effect: &Effect, world: &World, _: u64) -> Outcome {
        let Some(id) = (match effect {
            Effect::RunMergeCheck { issue, .. } | Effect::Merge { issue } => Some(issue.clone()),
            _ => None,
        }) else {
            return Outcome::NotMine;
        };
        if self.1.as_ref() == Some(effect) {
            return Outcome::done();
        }
        self.1 = Some(effect.clone());
        self.0.lock().unwrap().push(effect.clone());
        let repo = id.project.clone();
        let event = if let Effect::Merge { .. } = effect {
            Event::Merged {
                snapshot: None,
                issue: id,
                repo: Some(repo),
                commit: Some("decaf".into()),
            }
        } else {
            let check = world.projects[&repo].merge_check.clone().unwrap();
            Event::MergeCheckRan {
                execution: check.execution,
                attempt: check.attempt,
                issue: id,
                repo,
                head: check.head,
                main: "c0".into(),
                passed: true,
                tail: String::new(),
            }
        };
        Outcome::later(Work::blocking(move || event))
    }
    fn settled(&mut self, note: Note, _: &World, _: u64) -> Outcome {
        self.1 = None;
        Outcome::Done {
            events: vec![*note.downcast::<Event>().unwrap()],
            effects: vec![],
        }
    }
}

fn a_requested_merge_is_checked_and_merged_once() {
    use crate::merge_check::tests::{run, waiting};
    use crate::world::tests::named;
    for until in [None, Some("review")] {
        let (mut w, id) = waiting("land");
        if until.is_some() {
            let mut workflow = w.workflows[&id].clone();
            workflow.runs = true;
            workflow.until = until.map(str::to_owned);
            workflow.at_ms += 1;
            assert!(w.apply(&Event::WorkflowSet { workflow }).is_empty());
        }
        let control = w.workflows[&id].clone();
        let part = Merger::default();
        let seen = part.0.clone();
        let mut owner = Host::new(w.clone(), vec![Box::new(part.clone())]).defer();
        owner.set_claims(Some(claims_of("watch", false, std::slice::from_ref(&id))));
        let (mut follower, elsewhere) = recorded(w, Some(claims_of("clacks", true, &[])));
        let quiet = |h: &mut Host, now: u64| {
            for t in now..now + 3 {
                h.advance(t).unwrap();
                h.recover(t).unwrap();
                for _ in 0..3 {
                    crate::view::issue_view(h.world(), &h.world().issues[&id]);
                }
            }
            let batch = h.flush(now + 3).unwrap();
            assert!(batch.jobs.is_empty());
            batch.batch.events.len()
        };
        assert_eq!(quiet(&mut owner, 1), 1, "its wait for a person, told once");
        let busy = Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        };
        owner.handle(5, busy).unwrap();
        assert_eq!(quiet(&mut owner, 6), 1);
        assert!(seen.lock().unwrap().is_empty());

        let clicks = [(); 2].map(|()| named(&owner.world, &id, "land"));
        let mut accepted = Vec::new();
        for click in &clicks {
            if crate::version::check_version(&owner.world, None, click).is_ok() {
                accepted.extend(owner.world.events(None, click).unwrap());
                owner.handle(10, accepted[0].clone()).unwrap();
            }
            assert!(
                follower
                    .world
                    .events(None, click)
                    .unwrap_err()
                    .contains("claim")
            );
        }
        assert_eq!(accepted.len(), 1);
        let refused = |click: &crate::Command| owner.world.events(None, click).unwrap_err();
        assert!(refused(&clicks[1]).contains("changed since"));
        assert!(refused(&named(&owner.world, &id, "land")).contains("pending"));
        follower.follow(10, &accepted[0]).unwrap();
        follower.recover(11).unwrap();

        let mut batch = owner.flush(11).unwrap();
        let requests = batch
            .batch
            .events
            .iter()
            .filter(|(_, e)| matches!(e, Event::StageStartRequested { .. }));
        assert_eq!(requests.count(), 1);
        assert_eq!(*seen.lock().unwrap(), [run(&id)]);
        assert_eq!(
            owner.world.start_machine(&run(&id)),
            Some(MachineId::new("morpork"))
        );
        let check = batch.jobs.pop().unwrap();
        assert!(batch.jobs.is_empty());
        assert_eq!(quiet(&mut owner, 12), 0);

        let again = Merger::default();
        let replayed = World::from_loaded(owner.world.objects(), owner.world.catalog.clone());
        let mut restarted = Host::new(replayed, vec![Box::new(again.clone())]).defer();
        restarted.recover(12).unwrap();
        assert_eq!(*again.0.lock().unwrap(), [run(&id)]);

        owner.settle(16, check.run()).unwrap();
        let merge = owner.flush(17).unwrap().jobs.pop().unwrap();
        assert_eq!(quiet(&mut owner, 18), 0);
        owner.settle(22, merge.run()).unwrap();
        owner.flush(23).unwrap();
        assert_eq!(quiet(&mut owner, 24), 0);
        assert_eq!(
            *seen.lock().unwrap(),
            [run(&id), Effect::Merge { issue: id.clone() }]
        );
        let i = &owner.world.issues[&id];
        assert!(i.selection.start.is_none() && !i.after_merge.is_empty());
        assert_eq!(owner.world.workflows[&id], control);
        assert!(Recorder::offered(&elsewhere, workflow_action).is_empty());
    }
}

fn a_stopped_start_gives_up_a_check_that_does_not_run() {
    use crate::merge_check::tests::{ready, run, start, waiting};
    let (mut w, id) = waiting("land");
    let next = IssueId::new("watch", "11");
    let author = AgentId::new("carrot");
    w.apply(&start_on(&id, author.clone(), Role::Author));
    assert_eq!(start(&mut w, &id, "land"), [run(&id)]);
    assert!(ready(&mut w, &next).is_empty());
    let host = |w: &World| {
        let part = Merger::default();
        let seen = part.0.clone();
        let mut h = Host::new(w.clone(), vec![Box::new(part)]).defer();
        h.recover(1).unwrap();
        (h, seen)
    };
    let releases = |h: &mut Host, now: u64| {
        h.recover(now).unwrap();
        h.recover(now + 1).unwrap();
        let batch = h.flush(now + 2).unwrap();
        let events = batch.batch.events;
        let released = |(_, e): &&(u64, Event)| matches!(e, Event::MergeCheckReleased { .. });
        (events.iter().filter(released).count(), batch.jobs)
    };
    let (mut running, seen) = host(&w);
    let mut jobs = running.flush(2).unwrap().jobs;
    let stop = Event::AgentStoppedByPerson { agent: author };
    running.handle(3, stop.clone()).unwrap();
    assert_eq!(releases(&mut running, 4).0, 0);
    assert_eq!(*seen.lock().unwrap(), [run(&id)]);
    running.settle(8, jobs.pop().unwrap().run()).unwrap();
    assert_eq!(*seen.lock().unwrap(), [run(&id), run(&next)]);

    w.apply(&stop);
    let checks = |e: &Effect| matches!(e, Effect::RunMergeCheck { .. });
    assert!(
        !w.missing().start.iter().any(checks),
        "the stopped issue holds it"
    );
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    let (mut restarted, seen) = host(&loaded);
    let (released, jobs) = releases(&mut restarted, 4);
    assert_eq!((released, jobs.len()), (1, 1));
    assert_eq!(*seen.lock().unwrap(), [run(&next)]);
    let holder = restarted.world.projects[&id.project].merge_check.as_ref();
    assert_eq!(holder.unwrap().issue, next);
}

#[test]
fn workflow_manual_wait_does_no_work_on_busy_and_idle_passes() {
    a_stopped_start_gives_up_a_check_that_does_not_run();
    a_requested_merge_is_checked_and_merged_once();
    outstanding_reviews();
    requested_work_is_offered_once();
    let id = ankh_one();
    let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
        &id,
        serde_json::json!([
            {"name":"survey"}, {"name":"build","checkout":"worktree"}, {"name":"ship","merge":true}
        ]),
        1,
    ) else {
        unreachable!()
    };
    workflow.runs = false;
    let mut log = setup(1);
    log.extend([
        Event::Held,
        synced("1"),
        Event::IssueFlowsEnabled,
        Event::WorkflowSet {
            workflow: workflow.clone(),
        },
        Event::Resumed,
    ]);
    let (w, effects) = World::replay(&log);
    assert!(effects.is_empty(), "{effects:?}");
    let (mut h, seen) = recorded(World::from_loaded(w.objects(), Default::default()), None);
    for n in 1..=3 {
        h.recover(n).unwrap();
        h.advance(n).unwrap();
        h.handle(n, synced("1")).unwrap();
        h.flush(n).unwrap();
    }
    let offered = || Recorder::offered(&seen, workflow_action);
    assert_eq!(offered(), []);
    assert!(h.world.issues[&id].group.is_none());
    assert_eq!(h.world.held_slots().count(), 0);
    let view = crate::view::View::new(&h.world, &Default::default());
    let row = &view.issues[0];
    assert!(row.waits.iter().any(|w| w.words == "paused"));
    assert_eq!(row.workflow_stop_state, crate::view::StopState::None);
    let json = serde_json::to_value(row).unwrap();
    assert!(json.get("workflow_stop").is_none());
    assert_eq!(json["workflow_stop_state"], "none");
    assert!(
        json["waits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "workflow_manual")
    );
    workflow.runs = true;
    workflow.at_ms = 4;
    let release = Event::WorkflowSet {
        workflow: workflow.clone(),
    };
    let (mut observer, calls) = recorded(h.world.clone(), Some(Default::default()));
    observer.follow(4, &release).unwrap();
    observer.recover(5).unwrap();
    assert!(Recorder::offered(&calls, |_| true).is_empty());
    h.handle(4, release.clone()).unwrap();
    h.follow(5, &release).unwrap();
    assert!(
        matches!(offered().as_slice(),[Effect::StartAgent{issue,role:Role::Refiner,..}] if issue==&id)
    );
    seen.lock().unwrap().clear();
    let set = |runs, at_ms| Event::WorkflowSet {
        workflow: crate::model::IssueWorkflow {
            runs,
            at_ms,
            ..workflow.clone()
        },
    };
    h.handle(6, set(false, 6)).unwrap();
    h.handle(7, planned(&id)).unwrap();
    h.recover(8).unwrap();
    h.follow(9, &release).unwrap();
    assert!(offered().is_empty());
    assert!(h.world.issues[&id].folder.is_none());
    h.handle(10, set(true, 10)).unwrap();
    assert!(matches!(
        offered().as_slice(),
        [Effect::StartAgent {
            role: Role::Author,
            ..
        }]
    ));
    assert_eq!(
        h.world.start_machine(&offered()[0]),
        Some(MachineId::new("morpork"))
    );
    seen.lock().unwrap().clear();
    h.handle(11, set(false, 11)).unwrap();
    h.handle(12, ready_for_review()).unwrap();
    h.recover(13).unwrap();
    assert!(offered().is_empty());
    assert!(
        crate::view::issue_view(&h.world, &h.world.issues[&id])
            .waits
            .iter()
            .any(|w| w.words == "paused")
    );
    h.handle(14, set(true, 14)).unwrap();
    h.handle(15, set(false, 15)).unwrap();
    h.handle(
        16,
        Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        },
    )
    .unwrap();
    h.recover(17).unwrap();
    assert!(offered().is_empty());
    h.handle(18, set(true, 18)).unwrap();
    h.follow(19, &set(true, 18)).unwrap();
    assert_eq!(offered(), [Effect::Merge { issue: id }]);
    workflow_project_owner_follows_release_once();
    workflow_release_after_submission();
}

fn workflow_release_after_submission() {
    let id = ankh_one();
    for stage in ["review", "bug test", "check", "run", "fix", "merge check"] {
        let next = match stage {
            "run" => serde_json::json!({"name":"inspect","run":"make lamps","on":"morpork"}),
            "check" => {
                serde_json::json!({"name":"inspect","reviewers":["vimes"],"check":"make lamps"})
            }
            "merge check" => {
                serde_json::json!({"name":"land","merge":true,"check":"make lamps","on":"morpork"})
            }
            _ => serde_json::json!({"name":"inspect","reviewers":["vimes"]}),
        };
        let mut stages = vec![
            serde_json::json!({"name":"plan"}),
            serde_json::json!({"name":"implement","checkout":"worktree"}),
            next,
        ];
        if stage != "merge check" {
            stages.push(serde_json::json!({"name":"land","merge":true}));
        }
        let policy = |runs, at| {
            let Event::WorkflowSet { mut workflow } =
                crate::flow::tests::saved(&id, serde_json::json!(stages), at)
            else {
                unreachable!()
            };
            workflow.runs = runs;
            Event::WorkflowSet { workflow }
        };
        let mut events = setup(1);
        events.extend([
            Event::IssueFlowsEnabled,
            Event::Held,
            synced("1"),
            policy(true, 1),
            Event::Resumed,
            planned(&id),
        ]);
        let (mut world, _) = World::replay(&events);
        if stage == "bug test" {
            world
                .issues
                .get_mut(&id)
                .unwrap()
                .plan
                .as_mut()
                .unwrap()
                .bug_test = Some("make lamps".into());
        }
        let mut ready = ready_for_review();
        if let Event::PullRequestReady { pull, tests, .. } = &mut ready {
            if stage != "review" {
                *pull = Some("57".into());
            }
            *tests = world.before_review(&id, false);
            if stage == "run" {
                *tests = Some(crate::tests_changed::ReadyTests {
                    paths: vec![],
                    preparation: vec![],
                    size: vec![],
                    changes: vec![],
                    base: "beef".into(),
                    head: "cafe".into(),
                });
            }
        }
        let ci = Event::ChecksFinished {
            issue: id.clone(),
            passed: stage != "fix",
            failing: vec![],
            on_main: vec![],
        };
        if stage == "check" {
            acknowledged_fix(world.clone(), &ready, policy(false, 4), policy(true, 7));
        }
        let busy = if matches!(stage, "review" | "fix" | "merge check") {
            world.apply(&ready);
            ci
        } else {
            ready
        };
        let (mut host, seen) = recorded(world, None);
        host.handle(2, policy(false, 2)).unwrap();
        host.handle(3, busy).unwrap();
        host.advance(4).unwrap();
        host.recover(5).unwrap();
        let actions = || Recorder::offered(&seen, workflow_action);
        assert!(actions().is_empty(), "{stage} {:?}", actions());
        if stage == "run" {
            let mut waiting = host.world.clone();
            crate::after_merge::tests::checkout(&mut waiting, &id.project);
            let w = &waiting;
            let request = w
                .events(None, &crate::world::tests::named(w, &id, "inspect"))
                .unwrap()
                .remove(0);
            let (mut owner, calls) = recorded(
                w.clone(),
                Some(claims_of("ankh", false, std::slice::from_ref(&id))),
            );
            let (mut observer, other) = recorded(w.clone(), Some(claims_of("quirm", true, &[])));
            for now in 1..=3 {
                owner.recover(now).unwrap();
                owner.flush(now).unwrap();
            }
            assert!(logged(&owner).is_empty());
            assert!(Recorder::offered(&calls, workflow_action).is_empty());
            owner.handle(6, request.clone()).unwrap();
            observer.follow(6, &request).unwrap();
            observer.recover(7).unwrap();
            assert!(Recorder::offered(&other, workflow_action).is_empty());
            assert!(matches!(
                Recorder::offered(&calls, workflow_action).as_slice(),
                [Effect::RunStage { .. }]
            ));
        }
        let release = policy(true, 6);
        host.handle(6, release.clone()).unwrap();
        host.follow(7, &release).unwrap();
        if stage == "review" {
            host.handle(8, start_reviewer(&id, AgentId::new("vimes")))
                .unwrap();
            host.flush(9).unwrap();
        }
        let offered = actions();
        assert!(
            matches!(
                (stage, offered.as_slice()),
                ("review", [Effect::StartReview { .. }])
                    | ("bug test", [Effect::RunBugTest { .. }])
                    | ("check", [Effect::PrepareReview { .. }])
                    | ("run", [Effect::RunStage { .. }])
                    | ("fix", [Effect::RequestFix { .. }])
                    | ("merge check", [Effect::RunMergeCheck { .. }])
            ),
            "{stage} {offered:?}"
        );
    }
}

fn acknowledged_fix(mut world: World, ready: &Event, pause: Event, release: Event) {
    let id = ankh_one();
    let author = AgentId::new("carrot");
    world.apply(&start_on(&id, author.clone(), Role::Author));
    world.apply(ready);
    let failed = Event::ReviewWorkFinished {
        issue: id.clone(),
        repo: id.project.clone(),
        sequence: world.issues[&id].preparation.sequence,
        result: Box::new(crate::stage_check::ResultOf::Dirty {
            reason: "Uncommitted lamp repairs".into(),
        }),
    };
    let mut manual = world.clone();
    manual.apply(&failed);
    manual.apply(&pause);
    let click = crate::world::tests::named(&manual, &id, "implement");
    let request = manual.events(None, &click).unwrap();
    assert!(matches!(
        manual.apply(&request[0]).as_slice(),
        [Effect::RequestFix { .. }]
    ));
    let flow = manual.issues[&id].flow.as_ref().unwrap();
    let current = flow.generation;
    let name = flow.stage.clone();
    for generation in [current + 1, current] {
        manual.apply(&Event::StageTold {
            issue: id.clone(),
            stage: name.clone(),
            generation,
            seat: None,
            upto: manual.applied,
        });
        assert_eq!(
            manual.issues[&id].selection.start.is_none(),
            generation == current
        );
    }
    let reloaded = World::from_loaded(manual.objects(), Default::default());
    assert!(!reloaded.missing().start.iter().any(workflow_action));
    let (mut host, seen) = recorded(world, None);
    host.handle(2, failed).unwrap();
    let actions = || Recorder::offered(&seen, workflow_action);
    assert!(matches!(actions().as_slice(), [Effect::RequestFix { .. }]));
    let flow = host.world.issues[&id].flow.as_ref().unwrap();
    let told = Event::StageTold {
        issue: id.clone(),
        stage: flow.stage.clone(),
        generation: flow.generation,
        seat: None,
        upto: 0,
    };
    host.handle(3, told).unwrap();
    assert!(host.world.issues[&id].told);
    host.handle(4, pause).unwrap();
    let note = crate::Command::Note {
        issue: id.clone(),
        id: "01950000-0000-7000-8000-000000000402".into(),
        kind: "finding".into(),
        text: "The third lamp is lit".into(),
        replaces: None,
        step: None,
    };
    let notes = host.world.events(None, &note).unwrap();
    assert!(matches!(notes.as_slice(), [Event::NoteWritten { .. }]));
    for event in notes {
        host.handle(5, event).unwrap();
    }
    assert!(matches!(
        host.world.issues[&id].stage,
        crate::model::Stage::Fixing { .. }
    ));
    let command = crate::Command::Ready {
        issue: id.clone(),
        pull: None,
        pulls: Default::default(),
        replies: vec![],
    };
    for event in host
        .world
        .events(Some(&author), &command)
        .expect("fix accepted")
    {
        host.handle(6, event).unwrap();
    }
    assert!(host.world.issues[&id].selection.deferred.is_some());
    assert_eq!(actions().len(), 1);
    host.handle(7, release.clone()).unwrap();
    host.follow(8, &release).unwrap();
    let offered = actions();
    assert!(
        matches!(
            offered.as_slice(),
            [Effect::RequestFix { .. }, Effect::PrepareReview { .. }]
        ),
        "{offered:?}"
    );
}

fn workflow_project_owner_follows_release_once() {
    for manual in [true, false] {
        project_release(manual);
    }
}

fn project_release(manual: bool) {
    use crate::after_merge::tests::{merge, outcome, start_named};
    let (mut w, project) = start_named();
    let id = IssueId::new("watch", "12");
    let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
        &id,
        serde_json::json!([
            {"name":"land","merge":true},
            {"name":"deploy","run":"make deploy","on":"morpork"}
        ]),
        1,
    ) else {
        unreachable!()
    };
    workflow.runs = false;
    w.apply(&Event::WorkflowSet {
        workflow: workflow.clone(),
    });
    assert!(merge(&mut w, &project, "12").is_empty());
    crate::after_merge::tests::checkout(&mut w, &project);
    let mut claims = claims_of("quirm", false, &[]);
    claims.projects.insert(project.clone());
    claims
        .others
        .insert(crate::Stream::Issue(id.clone()), "ankh".into());
    let (mut owner, seen) = recorded(w.clone(), Some(claims));
    let (mut issue, closes) =
        recorded(w, Some(claims_of("ankh", false, std::slice::from_ref(&id))));
    owner.recover(1).unwrap();
    workflow.runs = true;
    workflow.at_ms = 2;
    let release = if manual {
        let w = &issue.world;
        w.events(None, &crate::world::tests::named(w, &id, "deploy"))
            .unwrap()
            .remove(0)
    } else {
        Event::WorkflowSet { workflow }
    };
    issue.handle(2, release.clone()).unwrap();
    owner.follow(2, &release).unwrap();
    owner.follow(3, &release).unwrap();
    let finished = outcome(&owner.world, &project, true);
    owner.handle(4, finished.clone()).unwrap();
    issue.follow(4, &finished).unwrap();
    issue.follow(5, &finished).unwrap();
    owner.recover(6).unwrap();
    let jobs = |e: &Effect| matches!(e, Effect::RunAfterMerge { .. } | Effect::Close { .. });
    assert_eq!(
        Recorder::offered(&seen, jobs),
        [Effect::RunAfterMerge { project }]
    );
    assert_eq!(
        Recorder::offered(&closes, jobs),
        [Effect::Close { issue: id }]
    );
}

type SummaryReply = Result<String, crate::summary::Failed>;

/// The issues called about, and the replies to give before the usual one.
#[derive(Clone, Default)]
struct SummaryCalls(
    Arc<Mutex<Vec<IssueId>>>,
    Arc<Mutex<std::collections::VecDeque<SummaryReply>>>,
);

impl Part for SummaryCalls {
    fn id(&self) -> &'static str {
        "scribe"
    }

    fn choices(&self) -> Vec<crate::settings::Choice> {
        vec![crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["scribe".into()],
            default: Some("scribe".into()),
            takes: [(
                "scribe".into(),
                crate::settings::Takes {
                    models: vec!["imp*".into()],
                    ..Default::default()
                },
            )]
            .into(),
            accounts: vec![],
            resumes: vec![],
        }]
    }

    fn summary_model(&self, runtime: &str) -> Option<String> {
        (runtime == "scribe").then(|| "imp".into())
    }

    fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
        let Effect::Summarize(call) = effect else {
            return Outcome::NotMine;
        };
        let calls = self.0.clone();
        let call = call.clone();
        Outcome::later(crate::Work::blocking(move || {
            calls.lock().unwrap().push(call.reservation.issue.clone());
            call
        }))
    }

    fn settled(&mut self, note: Note, world: &World, _: u64) -> Outcome {
        let Ok(call) = note.downcast::<Box<crate::summary::Request>>() else {
            return Outcome::done();
        };
        let mut summary = crate::summary::example();
        summary.stages = call
            .stages
            .iter()
            .map(|s| (s.clone(), "Unknown".into()))
            .collect();
        summary.line = format!("Clock at {}", call.reservation.started_ms);
        let given = self.1.lock().unwrap().pop_front();
        let reply = given.unwrap_or_else(|| {
            Ok(if call.prompt.contains("broken clock") {
                "bad reply".into()
            } else {
                serde_json::to_string(&summary).unwrap()
            })
        });
        Outcome::Done {
            events: world.finish_summary(&call, reply).into_iter().collect(),
            effects: vec![],
        }
    }
}

impl SummaryCalls {
    fn host(&self, world: World) -> Host {
        Host::new(world, vec![Box::new(self.clone())]).defer()
    }

    fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    fn started_again(&self, host: &Host) -> Host {
        self.host(World::from_loaded(
            host.world().objects(),
            Default::default(),
        ))
    }

    fn idle(&self, host: &mut Host, now: u64, case: &str) {
        let before = self.count();
        assert!(host.flush(now).unwrap().jobs.is_empty(), "{case}, {now}");
        assert_eq!(self.count(), before, "{case}, {now}");
    }

    fn dispatch(&self, host: &mut Host, now: u64) -> Job {
        let before = self.count();
        let mut flush = host.flush(now).unwrap();
        assert_eq!(flush.jobs.len(), 1, "{now}");
        assert_eq!(self.count(), before);
        assert_eq!(
            flush
                .batch
                .events
                .iter()
                .filter(|(_, e)| matches!(e, Event::SummaryStarted { .. }))
                .count(),
            1
        );
        let batch = &flush.batch;
        let (events, streams) = (0..)
            .zip(&batch.events)
            .filter(|(_, (_, e))| {
                matches!(
                    e,
                    Event::SummaryStarted { .. } | Event::SummarySettled { .. }
                )
            })
            .map(|(n, e)| (e.clone(), batch.stream_of(n)))
            .unzip();
        let summaries = Batch {
            events,
            streams,
            ..Batch::default()
        };
        assert_eq!(
            summaries.guarded_streams(),
            [crate::Stream::Global].into(),
            "{now}"
        );
        let guards = batch.guarded_streams();
        assert!(guards.contains(&crate::Stream::Global), "{now}");
        assert_eq!(guards, batch.writes(), "{now}");
        flush.jobs.pop().unwrap()
    }

    fn complete(&self, host: &mut Host, now: u64) {
        let job = self.dispatch(host, now);
        host.settle(now, job.run()).unwrap();
        assert_eq!(
            host.logged()
                .iter()
                .filter(|(_, e)| matches!(e, Event::SummarySettled { .. }))
                .count(),
            1
        );
    }
}

fn summary_setting(key: &str, value: crate::settings::Value) -> Event {
    Event::SettingSet {
        scope: crate::settings::Scope::Global,
        role: None,
        key: key.into(),
        value,
        by: "person".into(),
    }
}

#[test]
fn a_summary_its_route_cannot_write_leaves_the_others_going() {
    use crate::route::{Route, Who};
    let calls = SummaryCalls::default();
    let mut host = calls.host(World::default());
    let ids = ["ankh", "quirm"].map(|p| IssueId::new(p, "1"));
    for (n, id) in (1..).zip(&ids) {
        let mut event = synced("1");
        if let Event::IssueSynced { issue, .. } = &mut event {
            *issue = id.clone();
        }
        host.handle(n, event).unwrap();
        let body = host.world().observe_body(id, "").unwrap();
        host.handle(n, body).unwrap();
    }
    let writer = |project: &str, runtime: &str, model: &str| Route {
        id: format!("{project}-notes"),
        roles: vec![Who::Summary],
        projects: vec![ProjectId::new(project)],
        agents: vec![crate::model::AgentSpec {
            id: "nib".into(),
            runtime: runtime.into(),
            model: model.into(),
            effort: None,
            escalate_to: None,
        }],
        ..Route::default()
    };
    let listed = Event::MachineListed {
        machine: host.world().here().clone(),
        listing: Box::new(crate::listing::Listing {
            routes: vec![
                writer("ankh", "golem", "clay"),
                writer("quirm", "scribe", "imp-2"),
            ],
            ..Default::default()
        }),
    };
    host.handle(3, listed).unwrap();
    calls.complete(&mut host, 4);
    assert_eq!(*calls.0.lock().unwrap(), ids[1..]);
    let why = "route ankh-notes: golem writes no summaries";
    assert_eq!(host.problems()["issue summaries"], format!("ankh#1 {why}"));
    assert!(host.flush(5).unwrap().jobs.is_empty());
    let starts = |host: &Host, id: &IssueId| {
        let target = crate::settings::Target::Issue(id.clone());
        crate::text::settings(host.world(), &target, None).unwrap()
    };
    let none = starts(&host, &ids[0]);
    assert!(none.contains(&format!("cannot start: {why}\n")), "{none}");
    let routed = starts(&host, &ids[1]);
    assert!(
        routed.contains("scribe imp-2 (nib of route quirm-notes)\n"),
        "{routed}"
    );
    let set = summary_setting(
        "summary_model",
        crate::settings::Value::Text("golem:clay".into()),
    );
    host.handle(6, set).unwrap();
    assert!(host.flush(6).unwrap().jobs.is_empty());
    let refused = host.problems()["issue summaries"].clone();
    let (_, why) = refused.split_once(' ').unwrap();
    let shown = starts(&host, &ids[1]);
    assert!(
        shown.contains(&format!(
            "cannot start: {why}\n    passed over route quirm-notes"
        )),
        "{why} in {shown}"
    );
}

#[test]
fn summary_fingerprints_call_once() {
    use crate::model::{Stage, StepResult, StepStart};
    let calls = SummaryCalls::default();
    let mut host = Host::new(World::default(), vec![Box::new(calls.clone())]);
    let id = IssueId::new("ankh", "1");
    host.handle(1, synced("1")).unwrap();
    assert!(host.flush(1).unwrap().jobs.is_empty());
    let body = host.world().observe_body(&id, "The clock").unwrap();
    host.handle(2, body).unwrap();
    assert!(host.flush(2).unwrap().jobs.is_empty());
    assert_eq!(calls.count(), 0);
    assert!(host.world().summaries.history.is_empty());
    let mut host = host.defer();
    let committed = host.world().objects();
    let failed = calls.dispatch(&mut host, 2);
    host.reload(World::from_loaded(committed, Default::default()));
    let (work, back) = failed.split();
    host.settle(2, back.with(work.lose("commit failed".into())))
        .unwrap();
    assert_eq!(calls.count(), 0);
    calls.complete(&mut host, 3);
    let mut claims = claims_of("watch", true, &[]);
    claims
        .others
        .insert(crate::Stream::Issue(id.clone()), "guild".into());
    host.set_claims(Some(claims));
    let enter = |stage: &str| Event::StageEntered {
        issue: id.clone(),
        stage: stage.into(),
        source_note: None,
    };
    for (now, stage) in [(4, "plan"), (5, "implement")] {
        host.follow(now, &enter(stage)).unwrap();
        calls.complete(&mut host, now);
    }
    assert_eq!(calls.count(), 3);
    host.follow(6, &enter("plan")).unwrap();
    host.handle(6, synced("2")).unwrap();
    host.follow(6, &enter("plan")).unwrap();
    assert!(host.flush(6).unwrap().jobs.is_empty());
    let idle = host.flush(7).unwrap();
    assert!(idle.jobs.is_empty() && idle.batch.is_empty() && idle.next_ms.is_none());
    let line = |h: &Host| {
        h.world().summaries.history[&id]
            .latest
            .as_ref()
            .unwrap()
            .line
            .clone()
    };
    assert_eq!(line(&host), "Clock at 5");
    let mut title = synced("1");
    if let Event::IssueSynced { title, .. } = &mut title {
        *title = "Watch clock".into();
    }
    host.handle(8, title).unwrap();
    let stale = calls.dispatch(&mut host, 8).run();
    host.handle(9, host.world().observe_body(&id, "broken clock").unwrap())
        .unwrap();
    host.settle(9, stale).unwrap();
    assert_eq!(line(&host), "Clock at 5");
    calls.complete(&mut host, 10);
    assert_eq!(line(&host), "Clock at 5");
    assert!(host.problems()["summary ankh#1"].contains("invalid"));
    assert!(host.flush(11).unwrap().jobs.is_empty());
    assert_eq!(calls.count(), 5);
    let mut steps = World::default();
    steps.open_loop(
        &id,
        None,
        Stage::Merging,
        StepStart::Merge,
        11,
        &mut crate::workflow::Pass::default(),
    );
    let mut step = steps.steps_on(&id).next().unwrap().clone();
    step.by_loop = None;
    step.result = Some(StepResult::Failed("The key broke".into()));
    step.ended_ms = Some(12);
    host.follow(12, &Event::StepEnded { step }).unwrap();
    let lost = calls.dispatch(&mut host, 12);
    let mut next = calls.started_again(&host);
    let due = next.flush(13).unwrap();
    assert!(due.jobs.is_empty());
    assert_eq!(due.next_ms, Some(60_012));
    assert!(next.flush(60_012).unwrap().jobs.is_empty());
    assert!(next.problems()["summary ankh#1"].contains("lost"));
    let (work, back) = lost.split();
    next.settle(60_013, back.with(work.lose("lost".into())))
        .unwrap();
    assert!(next.flush(60_014).unwrap().jobs.is_empty());
    assert_eq!(line(&next), "Clock at 5");
    calls.idle(&mut calls.started_again(&next), 60_015, "lost");
    assert_eq!(calls.count(), 5);
    failed_summaries_say_why_and_unsent_ones_get_one_more_call();
    older_summary_failures_load_and_are_not_called_again();
    an_input_is_called_again_only_for_its_own_unsent_call();
}

/// A world with one issue whose summary waits for its first call.
fn summary_waits() -> (World, IssueId) {
    let id = IssueId::new("ankh", "1");
    let mut world = World::default();
    world.apply(&synced("1"));
    let body = world.observe_body(&id, "The clock").unwrap();
    world.apply(&body);
    (world, id)
}

fn failed_summaries_say_why_and_unsent_ones_get_one_more_call() {
    use crate::settings::Value;
    use crate::summary::{Failed, Failure};
    let (world, id) = summary_waits();
    let failed = |why, unsent, said: &str| {
        Err(Failed {
            why,
            said: Some(said.into()),
            unsent,
        })
    };
    let signed_out = || failed(Failure::Exit, true, "Not logged in\t· Please run /login");
    let told = |h: &Host| -> Vec<String> {
        let kept = h.world().notices.values().flat_map(|owned| &owned.live);
        let mut texts: Vec<_> = kept.map(|live| live.notice.text.clone()).collect();
        texts.sort();
        texts
    };
    let token = format!("ghp_{}", "a".repeat(36));
    let masked = crate::redact::text(&token);
    assert_ne!(masked, token);
    let far = "x".repeat(230);
    let cases = [
        ("answered", None, false, None),
        (
            "signed out",
            Some(signed_out()),
            true,
            Some("model process failed: Not logged in · Please run /login".into()),
        ),
        (
            "started late",
            Some(failed(Failure::Lost, true, "")),
            true,
            Some("call lost before completion".into()),
        ),
        (
            "lost",
            Some(Err(Failure::Lost.into())),
            false,
            Some("call lost before completion".into()),
        ),
        (
            "timed out",
            Some(failed(Failure::Timeout, false, "\r\n Winding \u{7}\nstill")),
            false,
            Some("model timed out: Winding".into()),
        ),
        (
            "silent",
            Some(Err(Failure::Exit.into())),
            false,
            Some("model process failed".into()),
        ),
        (
            "a coloured token",
            Some(failed(
                Failure::Exit,
                false,
                &format!("\u{1b}[31m{token}\u{1b}[0m, \u{1b}(B{token}, \u{9b}1m{token}"),
            )),
            false,
            Some(format!(
                "model process failed: {masked}, {masked}, {masked}"
            )),
        ),
        (
            "tokens after a word and an escape",
            Some(failed(
                Failure::Exit,
                false,
                &[
                    "\u{1b}[0m",
                    "\u{9b}1;31m",
                    "\u{1b}(B",
                    "\u{1b}c",
                    "\u{1b}7",
                    "\u{1b}",
                    "\u{1b}[",
                    "\u{7}",
                    "\u{1b}]0;Watch\u{7}",
                ]
                .map(|escape| format!("key{escape}{token}"))
                .join(" "),
            )),
            false,
            Some(format!(
                "model process failed: {}",
                ["", "", "", "c", "7", "", "", "", ""]
                    .map(|left| format!("key{left}{masked}"))
                    .join(" ")
            )),
        ),
        (
            "a token with an escape in it",
            Some(failed(
                Failure::Exit,
                false,
                &format!(
                    "caf\u{e9} \u{203a} key\u{1b}[1m{}\u{1b}[0m{}",
                    &token[..9],
                    &token[9..]
                ),
            )),
            false,
            Some(format!(
                "model process failed: caf\u{e9} \u{203a} key{masked}"
            )),
        ),
        (
            "a token over the cut",
            Some(failed(Failure::Exit, false, &format!("{far} {token}"))),
            false,
            Some(format!("model process failed: {far} [redacted")),
        ),
        (
            "a login",
            Some(failed(
                Failure::Exit,
                false,
                "no http://vimes:b#d/g@e@proxy.invalid:80 or https://key@watch.invalid/@a",
            )),
            false,
            Some(
                "model process failed: no http://[redacted:login]@proxy.invalid:80 \
                 or https://[redacted:login]@watch.invalid/@a"
                    .into(),
            ),
        ),
    ];
    for (case, reply, again, why) in cases {
        let calls = SummaryCalls::default();
        let mut host = calls.host(world.clone());
        let twice = reply.clone();
        let failure = reply.as_ref().and_then(|r| r.as_ref().err()).map(|f| f.why);
        calls.1.lock().unwrap().extend(reply);
        calls.complete(&mut host, 2);
        let kept = format!("{:?}{:?}", host.logged(), host.world().objects());
        assert!(kept.contains("SummarySettled"), "{case}");
        assert!(!kept.contains(&token), "{case}");
        let line = why.map(|why: String| format!("{id} {why}"));
        let shown = |h: &Host| h.problems().get("summary ankh#1").cloned();
        assert_eq!(shown(&host), line, "{case}");
        calls.idle(&mut host, 3, case);
        let kind = failure.map(|why| format!("summary {id}: {id} {}", why.reason()));
        assert_eq!(told(&host), Vec::from_iter(kind.clone()), "{case}");
        host.reload(World::from_loaded(
            host.world().objects(),
            Default::default(),
        ));
        assert_eq!(shown(&host), line, "{case}");
        calls.idle(&mut host, 4, case);
        let mut next = calls.started_again(&host);
        assert_eq!(shown(&next), line, "{case}");
        if again {
            calls.1.lock().unwrap().extend(twice);
            calls.complete(&mut next, 5);
        }
        calls.idle(&mut next, 6, case);
        assert_eq!(shown(&next), line, "{case}");
        assert_eq!(told(&next), Vec::from_iter(kind), "{case}");
        calls.idle(&mut calls.started_again(&next), 7, case);
        assert_eq!(calls.count(), 1 + usize::from(again), "{case}");
    }

    let calls = SummaryCalls::default();
    let mut host = calls.host(world.clone());
    for key in ["summary clock", "summary ankh#9"] {
        host.set_problem(key, Some("The clock's answer".into()));
    }
    calls.complete(&mut host, 2);
    assert_eq!(
        told(&host),
        [
            "summary ankh#9: ankh#9 summary failed",
            "summary clock: clock summary failed"
        ]
    );

    let calls = SummaryCalls::default();
    let mut host = calls.host(world);
    calls.1.lock().unwrap().push_back(signed_out());
    calls.complete(&mut host, 2);
    let limit = |n| summary_setting("summaries_per_hour", Value::Number(n));
    let mut next = calls.started_again(&host);
    next.handle(3, limit(0)).unwrap();
    calls.idle(&mut next, 3, "no calls allowed");
    let mut next = calls.started_again(&next);
    calls.idle(&mut next, 4, "no calls allowed");
    next.handle(5, limit(20)).unwrap();
    let mut follower = calls.started_again(&next);
    let committed = next.world().objects();
    let (work, back) = calls.dispatch(&mut next, 5).split();
    next.reload(World::from_loaded(committed, Default::default()));
    next.settle(5, back.with(work.lose("commit failed".into())))
        .unwrap();
    assert_eq!(calls.count(), 1);
    let job = calls.dispatch(&mut next, 6);
    let reservation = next.world().summaries.budget.active.clone().unwrap();
    assert!(reservation.retry);
    let started = Event::SummaryStarted { reservation };
    assert!(!follower.world().summaries.pending.is_empty());
    follower.follow(6, &started).unwrap();
    assert!(follower.world().summaries.pending.is_empty());
    next.settle(7, job.run()).unwrap();
    assert!(next.problems().is_empty());
    calls.idle(&mut next, 8, "answered");
    next.handle(9, started).unwrap();
    assert!(next.world().summaries.budget.active.is_none());
    assert_eq!(calls.count(), 2);
}

fn older_summary_failures_load_and_are_not_called_again() {
    use serde_json::json;
    let (world, id) = summary_waits();
    let fingerprint = world.summaries.inputs[&id].fingerprint.clone();
    let row = |attempted: &[&str], failure: &str| json!({"attempted": attempted, "latest": null, "failure": failure});
    let mut reasoned = row(&[&fingerprint], "Exit");
    reasoned["said"] = json!("");
    let mut summarized = row(&[&fingerprint], "Exit");
    summarized["latest"] = json!(crate::summary::example());
    for (case, row) in [
        ("exit with an empty reason", reasoned),
        ("exit after a summary", summarized),
        ("exit", row(&[&fingerprint], "Exit")),
        ("timeout", row(&[&fingerprint], "Timeout")),
        (
            "timeout, then another input's exit",
            row(&[&fingerprint, "~other"], "Exit"),
        ),
    ] {
        let mut world = world.clone();
        let history = serde_json::from_value(row.clone()).unwrap();
        world.summaries.history.insert(id.clone(), history);
        let calls = SummaryCalls::default();
        let mut host = calls.started_again(&Host::new(world, vec![]));
        calls.idle(&mut host, 2, case);
        let mut host = calls.started_again(&host);
        calls.idle(&mut host, 3, case);
        assert_eq!(json!(host.world().summaries.history[&id]), row, "{case}");
        assert!(host.problems().contains_key("summary ankh#1"), "{case}");
        let changed = host.world().observe_body(&id, "The new clock").unwrap();
        host.handle(4, changed).unwrap();
        calls.complete(&mut host, 4);
        assert!(host.problems().is_empty(), "{case}");
        assert_eq!(calls.count(), 1, "{case}");
    }
    let reservation = json!({"issue": id, "fingerprint": fingerprint, "started_ms": 41});
    for older in [
        json!({"SummaryStarted": {"reservation": reservation}}),
        json!({"SummarySettled": {"reservation": reservation, "outcome": {"Err": "Exit"}}}),
    ] {
        let event: Event = serde_json::from_value(older.clone()).unwrap();
        assert_eq!(json!(event), older);
    }
}

fn an_input_is_called_again_only_for_its_own_unsent_call() {
    use crate::summary::{Failed, Failure};
    let failed = |why, unsent| Failed {
        why,
        said: None,
        unsent,
    };
    for (first, second, again) in [
        (failed(Failure::Timeout, false), None, 0),
        (
            failed(Failure::Timeout, false),
            Some(failed(Failure::Exit, false)),
            0,
        ),
        (
            failed(Failure::Timeout, false),
            Some(failed(Failure::Exit, true)),
            0,
        ),
        (
            failed(Failure::Exit, true),
            Some(failed(Failure::Timeout, false)),
            0,
        ),
        (failed(Failure::Exit, true), None, 1),
    ] {
        let case = format!("{first:?}, then {second:?}");
        let (world, id) = summary_waits();
        let calls = SummaryCalls::default();
        let mut host = calls.host(world);
        calls.1.lock().unwrap().push_back(Err(first));
        calls.complete(&mut host, 2);
        let body = |h: &Host, text| h.world().observe_body(&id, text).unwrap();
        host.handle(3, body(&host, "The other clock")).unwrap();
        if let Some(second) = second {
            calls.1.lock().unwrap().push_back(Err(second));
            calls.complete(&mut host, 4);
        }
        host.handle(5, body(&host, "The clock")).unwrap();
        calls.idle(&mut host, 5, &case);
        let before = calls.count();
        let mut next = calls.started_again(&host);
        if again == 1 {
            calls.complete(&mut next, 6);
        }
        calls.idle(&mut next, 7, &case);
        calls.idle(&mut calls.started_again(&next), 8, &case);
        assert_eq!(calls.count(), before + again, "{case}");
    }
}

#[test]
fn summary_budget_is_shared_and_oldest_first() {
    use crate::settings::Value;
    let first = SummaryCalls::default();
    let mut host = first.host(World::default());
    let mut order = Vec::new();
    for n in (0..30).rev() {
        let mut event = synced(&n.to_string());
        let id = IssueId::new(if n % 2 == 0 { "ankh" } else { "quirm" }, n.to_string());
        if let Event::IssueSynced { issue, .. } = &mut event {
            *issue = id.clone();
        }
        host.handle(n, event).unwrap();
        host.handle(n, host.world().observe_body(&id, "").unwrap())
            .unwrap();
        order.push(id);
    }
    order.reverse();
    let limit = |n| summary_setting("summaries_per_hour", Value::Number(n));
    let model = |name: &str| summary_setting("summary_model", Value::Text(name.into()));
    host.handle(31, limit(0)).unwrap();
    assert!(host.flush(31).unwrap().jobs.is_empty());
    host.handle(32, limit(20)).unwrap();
    for bad in ["other:imp", "large"] {
        host.handle(32, model(bad)).unwrap();
        assert!(host.flush(32).unwrap().jobs.is_empty(), "{bad}");
        assert!(host.problems().contains_key("issue summaries"), "{bad}");
    }
    host.handle(33, model("scribe:imp")).unwrap();
    for _ in 0..20 {
        first.complete(&mut host, 100);
    }
    let full = host.flush(100).unwrap();
    assert!(full.jobs.is_empty());
    assert_eq!(full.next_ms, Some(3_600_100));
    assert_eq!(*first.0.lock().unwrap(), order[..20]);
    let second = SummaryCalls::default();
    let mut next = second.host(World::from_loaded(
        host.world().objects(),
        Default::default(),
    ));
    host.set_claims(Some(claims_of("watch", false, &[])));
    next.set_claims(Some(claims_of("guild", true, &[])));
    let still_full = next.flush(3_600_099).unwrap();
    assert!(still_full.jobs.is_empty());
    assert_eq!(still_full.next_ms, full.next_ms);
    assert!(host.flush(3_600_100).unwrap().jobs.is_empty());
    for _ in 0..10 {
        second.complete(&mut next, 3_600_100);
    }
    assert_eq!(*second.0.lock().unwrap(), order[20..]);
    let idle = next.flush(3_600_101).unwrap();
    assert!(idle.jobs.is_empty() && idle.next_ms.is_none());
    assert_eq!(first.count(), 20);
}

fn requested_work_is_offered_once() {
    closed_request_is_committer_only();
    use crate::world::tests::{named, prepared_watch, started, stopped_after_plan, waiting_fix};
    let id = IssueId::new("ankh", "12");
    let (w, _) = World::replay(&stopped_after_plan());
    let request = w
        .events(None, &named(&w, &id, "implement"))
        .unwrap()
        .remove(0);
    let (mut moved, offered) = recorded(w.clone(), None);
    moved.handle(1, request.clone()).unwrap();
    assert!(moved.world().issues[&id].selection.start.is_some());
    let movement = moved
        .world()
        .check(
            None,
            &crate::Command::Move {
                issue: id.clone(),
                stage: "review".into(),
                guard: crate::version::Guard::FORCE,
            },
        )
        .unwrap()
        .unwrap();
    moved.handle(2, movement).unwrap();
    moved.handle(3, prepared_watch()).unwrap();
    moved.recover(4).unwrap();
    let item = &moved.world().issues[&id];
    assert!(item.selection.start.is_none());
    assert_eq!(item.move_wait(), Some("waiting for a pull request"));
    assert!(matches!(
        Recorder::offered(&offered, workflow_action).as_slice(),
        [Effect::Prepare { .. }]
    ));
    assert_eq!(
        Recorder::offered(&offered, |e| matches!(e, Effect::ReleaseFolder { .. })).len(),
        1
    );
    let (mut follower, elsewhere) = recorded(w.clone(), Some(claims_of("clacks", true, &[])));
    follower.follow(1, &request).unwrap();
    follower.recover(2).unwrap();
    follower.follow(3, &prepared_watch()).unwrap();
    follower.flush(4).unwrap();
    assert!(Recorder::offered(&elsewhere, workflow_action).is_empty());
    let recorder = Recorder {
        refuse_start_until: 10,
        ..Default::default()
    };
    let offers = recorder.seen.clone();
    let mut limited = Host::new(w.clone(), vec![Box::new(recorder)]);
    limited.handle(1, request.clone()).unwrap();
    limited.handle(2, prepared_watch()).unwrap();
    assert!(
        limited
            .problems()
            .values()
            .any(|s| s == "launch rate limit")
    );
    assert!(limited.world.issues[&id].selection.start.is_some());
    limited.recover(10).unwrap();
    limited.recover(11).unwrap();
    assert!(
        !limited
            .problems()
            .values()
            .any(|s| s == "launch rate limit")
    );
    limited
        .handle(12, started("carrot", Role::Author, "12"))
        .unwrap();
    limited.recover(13).unwrap();
    assert!(limited.world.issues[&id].selection.start.is_none());
    assert!(matches!(
        Recorder::offered(&offers, workflow_action).as_slice(),
        [
            Effect::Prepare { .. },
            Effect::StartAgent { .. },
            Effect::StartAgent { .. }
        ]
    ));
    let mut failed = Host::new(w.clone(), vec![]);
    failed.handle(1, request.clone()).unwrap();
    assert!(!failed.problems().is_empty());
    let (mut h, seen) = recorded(
        w,
        Some(claims_of("watch", false, std::slice::from_ref(&id))),
    );
    h.handle(1, request).unwrap();
    assert_eq!(
        logged(&h)
            .iter()
            .filter(|e| matches!(e, Event::StageStartRequested { .. }))
            .count(),
        1
    );
    let passes = |h: &mut Host, n| {
        h.flush(n).unwrap();
        h.recover(n + 1).unwrap();
        h.handle(n + 2, Event::Held).unwrap();
        h.handle(n + 3, Event::Resumed).unwrap();
        h.flush(n + 4).unwrap();
    };
    passes(&mut h, 2);
    assert!(matches!(
        Recorder::offered(&seen, workflow_action).as_slice(),
        [Effect::Prepare { .. }]
    ));
    assert!(
        h.world
            .events(None, &named(&h.world, &id, "implement"))
            .is_err()
    );
    let mut stopped = h.world.clone();
    stopped.apply(&started("angua", Role::Refiner, "12"));
    stopped.apply(&Event::AgentStoppedByPerson {
        agent: AgentId::new("angua"),
    });
    assert!(stopped.issues[&id].selection.start.is_none());
    stopped.apply(&Event::IssueStartedByPerson { issue: id.clone() });
    assert!(!stopped.apply(&prepared_watch()).iter().any(workflow_action));
    h.handle(7, prepared_watch()).unwrap();
    passes(&mut h, 8);
    h.handle(13, started("carrot", Role::Author, "12")).unwrap();
    h.handle(14, prepared_watch()).unwrap();
    assert!(matches!(
        Recorder::offered(&seen, workflow_action).as_slice(),
        [
            Effect::Prepare { .. },
            Effect::StartAgent {
                role: Role::Author,
                ..
            }
        ]
    ));

    let id = ankh_one();
    let (mut h, seen) = recorded(waiting_fix(true), None);
    let request = h
        .world
        .events(None, &named(&h.world, &id, "implement"))
        .unwrap()
        .remove(0);
    h.handle(1, request).unwrap();
    passes(&mut h, 2);
    assert!(
        h.world
            .events(None, &named(&h.world, &id, "implement"))
            .is_err()
    );
    let first = h.world.issues[&id].tells_from;
    h.handle(7, crate::world::tests::failure("lamps")).unwrap();
    passes(&mut h, 8);
    assert!(h.world.issues[&id].selection.start.is_none());
    let offered = Recorder::offered(&seen, workflow_action);
    assert!(matches!(offered.as_slice(), [Effect::RequestFix { .. }]));
    let replacement = h
        .world
        .events(None, &named(&h.world, &id, "implement"))
        .unwrap()
        .remove(0);
    h.handle(13, replacement).unwrap();
    let current = h.world.issues[&id].tells_from;
    assert!(current > first);
    h.handle(
        14,
        Event::Told {
            issue: id.clone(),
            upto: first,
        },
    )
    .unwrap();
    assert!(h.world.issues[&id].selection.start.is_some());
    passes(&mut h, 15);
    h.handle(
        20,
        Event::Told {
            issue: id.clone(),
            upto: current,
        },
    )
    .unwrap();
    h.recover(21).unwrap();
    assert!(h.world.issues[&id].selection.start.is_none());
    assert!(h.world.issues[&id].told);
    assert_eq!(
        Recorder::offered(&seen, workflow_action),
        [offered.clone(), offered].concat()
    );
}

fn closed_request_is_committer_only() {
    use crate::world::tests::named;
    let id = IssueId::new("ankh", "12");
    for case in [
        "start",
        "restart",
        "lost",
        "held",
        "reopen",
        "slot",
        "takeover",
        "missing runtime",
        "missing runner",
    ] {
        let slow = Slow::default();
        let mut h = deferred(&slow);
        let mut closed = synced("12");
        if let Event::IssueSynced { closed, .. } = &mut closed {
            *closed = true;
        }
        h.handle(1, closed).unwrap();
        h.world.readers = Some("/srv/readers".into());
        let mut claims = claims_of("watch", false, &[]);
        claims.projects.insert(id.project.clone());
        h.set_claims(Some(claims));
        assert!(h.world.decides(&crate::Stream::Issue(id.clone())));
        assert!(!h.world.acts_on(&Effect::StartAgent {
            issue: id.clone(),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            folder: None
        }));
        if matches!(case, "slot" | "takeover") {
            h.world
                .slots
                .entry(MachineId::new("local"))
                .or_default()
                .sessions = Some(1);
        }
        let (mut follower, seen) = recorded(h.world.clone(), Some(claims_of("clacks", false, &[])));
        let raced = named(&follower.world, &id, "implement");
        let submissions = [
            h.world.events(None, &named(&h.world, &id, "plan")),
            follower.world.events(None, &raced),
        ];
        assert_eq!(submissions.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(submissions[1].as_ref().unwrap_err().contains("claim"));
        let request = submissions.into_iter().next().unwrap().unwrap().remove(0);
        if case.starts_with("missing") {
            let parts: Vec<Box<dyn Part>> = if case == "missing runtime" {
                vec![]
            } else {
                vec![Box::new(Brains)]
            };
            let mut missing = Host::new(h.world.clone(), parts);
            missing.handle(2, request).unwrap();
            assert!(
                missing.problems().contains_key("discuss ankh#12 at plan"),
                "{case}"
            );
            assert!(missing.world.issues[&id].selection.start.is_none());
            assert!(missing.world.agents.is_empty());
            continue;
        }
        h.handle(2, request.clone()).unwrap();
        assert_eq!(
            logged(&h)
                .iter()
                .chain(logged(&follower).iter())
                .filter(|e| matches!(e, Event::StageStartRequested { .. }))
                .count(),
            1
        );
        if case == "takeover" {
            assert_eq!(h.discussion_slots.len(), 1);
            let parked = h.flush(2).unwrap();
            assert!(parked.jobs.is_empty());
            slow.journal.commit(&parked.batch);
            let slot = h.discussion_slots.keys().next().unwrap().clone();
            assert!(h.world.room_for(&slot));
            assert!(h.world.requests.contains_key(&slot));
            h.world
                .groups
                .get_mut(&GroupId::new("watch"))
                .unwrap()
                .queue_low = Some(0);
            let mut claims = claims_of("watch", true, &[]);
            claims.projects.insert(id.project.clone());
            h.set_claims(Some(claims));
            h.recover(2).unwrap();
            assert_eq!(
                logged(&h)
                    .iter()
                    .filter(|e| matches!(e,Event::SlotGranted {slot:s,ticket:Some(_)} if *s==slot))
                    .count(),
                1
            );
            assert!(h.discussion_slots.is_empty());
        }
        if case == "slot" {
            let (slot, ticket) = h.world.requests.iter().next().unwrap();
            let grant = Event::SlotGranted {
                slot: slot.clone(),
                ticket: Some(*ticket),
            };
            h.follow(2, &grant).unwrap();
            h.follow(2, &grant).unwrap();
        }
        follower.follow(2, &request).unwrap();
        follower.recover(3).unwrap();
        assert!(
            Recorder::offered(&seen, |e| matches!(
                e,
                Effect::Discuss { .. } | Effect::Run { .. }
            ))
            .is_empty()
        );
        assert!(h.world.events(None, &raced).is_err());
        let mut batch = h.flush(3).unwrap();
        slow.journal.commit(&batch.batch);
        assert_eq!(batch.jobs.len(), 1, "{case}");
        let job = batch.jobs.pop().unwrap();
        match case {
            "restart" => {
                let w =
                    World::from_loaded(h.world.objects().without_done_plans(), Default::default());
                let mut again = Host::new(w, vec![Box::new(Brains)]).defer();
                assert!(again.flush(4).unwrap().jobs.is_empty());
                assert!(
                    again
                        .problems()
                        .values()
                        .any(|why| why.contains("interrupted"))
                );
                assert!(again.world.issues[&id].selection.start.is_none());
                continue;
            }
            "lost" => h.set_claims(Some(claims_of("watch", false, &[]))),
            "held" => h.follow(4, &Event::Held).unwrap(),
            "reopen" => h.handle(4, synced("12")).unwrap(),
            _ => {}
        }
        h.settle(5, job.run()).unwrap();
        let batch = h.flush(6).unwrap();
        slow.journal.commit(&batch.batch);
        assert!(slow.ran.lock().unwrap().is_empty());
        for job in batch.jobs {
            h.settle(7, job.run()).unwrap();
        }
        assert_eq!(
            slow.ran.lock().unwrap().len(),
            usize::from(matches!(case, "start" | "slot" | "takeover")),
            "{case}"
        );
        if matches!(case, "start" | "slot" | "takeover") {
            assert!(h.world.agents.values().any(|a| a.discussion == Some(1)));
            assert!(h.flush(8).unwrap().jobs.is_empty());
            assert!(h.world.issues[&id].selection.start.is_none());
            assert!(h.world.requests.is_empty() && h.world.active_slots.is_empty());
            if matches!(case, "slot" | "takeover") {
                let machine = MachineId::new("local");
                assert!(!h.world.slot_free(&machine));
                let agent = h.world.agents.keys().next().unwrap().clone();
                h.handle(
                    9,
                    Event::AgentChanged {
                        agent,
                        state: AgentState::Ended,
                        lost: false,
                    },
                )
                .unwrap();
                h.recover(10).unwrap();
                assert!(h.world.slot_free(&machine));
                assert!(h.flush(11).unwrap().jobs.is_empty());
                if case == "takeover" {
                    assert!(h.world.grants.is_empty());
                }
            }
        } else if case == "held" {
            assert!(h.problems().values().any(|why| why.contains("held")));
            assert!(h.world.issues[&id].selection.start.is_none());
        }
    }
}

fn outstanding_reviews() {
    disputed_sibling();
    delayed_review_run();
    use crate::world::tests::{named, review_submission, seat_ack, started};
    let id = IssueId::new("ankh", "12");
    let (mut w, _) = World::replay(&review_submission());
    let click = |w: &World| w.events(None, &named(w, &id, "review")).unwrap().remove(0);
    let saved = w.workflows[&id].clone();
    let mut full = w.clone();
    let machine = full.reader_place(&full.issues[&id], Role::Reviewer).0;
    full.slots.entry(machine).or_default().sessions = Some(0);
    assert!(
        full.events(None, &named(&full, &id, "review"))
            .unwrap_err()
            .contains("slot")
    );
    let request = click(&w);
    let (mut follower, elsewhere) = recorded(w.clone(), Some(claims_of("clacks", true, &[])));
    follower.follow(1, &request).unwrap();
    follower.recover(2).unwrap();
    assert!(Recorder::offered(&elsewhere, workflow_action).is_empty());
    let mut failed = Host::new(w.clone(), vec![]);
    failed.handle(1, request.clone()).unwrap();
    assert!(!failed.problems().is_empty());
    w.apply(&request);
    let mut lost = w.clone();
    let mut withdrawal = crate::world::tests::observed(&id, "cafe");
    let Event::PullReadiness { withdrawn, .. } = &mut withdrawal else {
        unreachable!()
    };
    *withdrawn = true;
    lost.apply(&withdrawal);
    assert!(lost.issues[&id].review_request().is_none());
    assert!(!lost.missing().start.iter().any(workflow_action));
    let mut changed = w.clone();
    changed.apply(&Event::PullHead {
        issue: id.clone(),
        repo: id.project.clone(),
        number: "57".into(),
        head: "feed".into(),
    });
    assert!(changed.issues[&id].review_request().is_none());
    assert!(!changed.missing().start.iter().any(workflow_action));
    let mut stopped = w.clone();
    stopped.apply(&Event::AgentStoppedByPerson {
        agent: AgentId::new("carrot"),
    });
    assert!(stopped.issues[&id].review_request().is_none());
    for e in seat_ack(&w, &id, "angua", Some("angua")) {
        w.apply(&e);
    }
    let rev = w
        .issues
        .get_mut(&id)
        .unwrap()
        .flow
        .as_mut()
        .unwrap()
        .review
        .as_mut()
        .unwrap();
    rev.seats = ["angua", "vimes", "detritus", "cheery", "nobby"]
        .map(String::from)
        .into();
    let generation = rev.generation;
    let vote = |seat: &str, dispute: bool| Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: "review".into(),
        generation,
        round: 1,
        seat: seat.into(),
        agent: None,
        verdict: if dispute {
            crate::event::Verdict::Block {
                points: vec!["lamps".into()],
            }
        } else {
            crate::event::Verdict::Approve
        },
        failed: vec![],
        open: vec![],
        dispute,
        report: None,
    };
    w.apply(&vote("vimes", false));
    let pending = crate::admission::Key::Seat {
        issue: id.clone(),
        role: Role::Reviewer,
        stage: "review".into(),
        seat: Some("detritus".into()),
    };
    w.checking
        .insert(AgentId::new("detritus"), Some((pending, Some(generation))));
    let (mut h, seen) = recorded(
        w,
        Some(claims_of("watch", false, std::slice::from_ref(&id))),
    );
    h.recover(1).unwrap();
    assert!(Recorder::offered(&seen, workflow_action).is_empty());
    let event = click(&h.world);
    let Event::StageStartRequested { request, .. } = &event else {
        unreachable!()
    };
    assert_eq!(request.seats, ["cheery", "nobby"]);
    h.handle(2, event).unwrap();
    assert!(
        h.world
            .events(None, &named(&h.world, &id, "review"))
            .is_err()
    );
    let passes = |h: &mut Host, t| {
        let mut events = h.flush(t).unwrap().batch.events;
        h.recover(t + 1).unwrap();
        h.handle(t + 2, Event::Held).unwrap();
        h.handle(t + 3, Event::Resumed).unwrap();
        events.extend(h.flush(t + 4).unwrap().batch.events);
        events
            .iter()
            .filter(|(_, e)| matches!(e, Event::StageStartRequested { .. }))
            .count()
    };
    assert_eq!(passes(&mut h, 3), 1);
    for (t, seat) in [(10, "nobby"), (20, "cheery")] {
        for e in seat_ack(&h.world, &id, seat, Some(seat)) {
            h.handle(t, e).unwrap();
        }
        assert_eq!(passes(&mut h, t + 1), 0);
    }
    let offers = Recorder::offered(&seen, workflow_action);
    assert_eq!(offers.len(), 2, "{offers:?}");
    for e in offers {
        assert!(matches!(
            e,
            Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
        ));
        assert_eq!(
            h.world.start_machine(&e),
            Some(h.world.reader_place(&h.world.issues[&id], Role::Reviewer).0)
        );
    }
    assert!(h.world.issues[&id].review_request().is_none());
    for seat in ["nobby", "cheery"] {
        assert_eq!(
            h.world
                .steps_on(&id)
                .filter(|s| s.stage == "review" && s.seat.as_deref() == Some(seat))
                .count(),
            1
        );
    }
    h.world.checking.clear();
    h.handle(26, started("detritus", Role::Reviewer, "12"))
        .unwrap();
    for seat in ["angua", "detritus", "nobby", "cheery"] {
        h.handle(27, vote(seat, seat == "cheery")).unwrap();
    }
    assert_eq!(passes(&mut h, 28), 0);
    assert_eq!(Recorder::offered(&seen, workflow_action).len(), 2);
    let ruling = click(&h.world);
    h.handle(34, ruling).unwrap();
    assert_eq!(passes(&mut h, 35), 1);
    for e in seat_ack(&h.world, &id, "vetinari", None) {
        h.handle(40, e).unwrap();
    }
    assert_eq!(passes(&mut h, 41), 0);
    assert_eq!(h.world.workflows[&id], saved);
    assert!(h.world.issues[&id].review_request().is_none());
    assert!(matches!(
        Recorder::offered(&seen, workflow_action).as_slice(),
        [
            _,
            _,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        ]
    ));
}

fn disputed_sibling() {
    use crate::stage_check::{
        Action,
        tests::{add_check, check, finish},
    };
    use crate::world::tests::{named, review_submission, seat_ack};
    let id = IssueId::new("ankh", "12");
    let mut log = review_submission();
    let Event::WorkflowSet { workflow: pair } = crate::flow::tests::saved(
        &id,
        serde_json::json!([
            {"name":"plan"},
            {"name":"plan-review","reviewers":["vimes"],"rounds":2,"on_revise":"plan"},
            {"name":"implement","checkout":"worktree"},
            {"name":"review","reviewers":["angua"]},
            {"name":"audit","after":"implement","reviewers":["cheery"]},
            {"name":"merge","after":["review","audit"],"merge":true}
        ]),
        1,
    ) else {
        unreachable!()
    };
    for e in &mut log {
        if let Event::WorkflowSet { workflow } = e {
            workflow.stages.clone_from(&pair.stages);
        }
    }
    let start = |w: &World, stage: &str| w.events(None, &named(w, &id, stage)).unwrap().remove(0);
    let disputed = |w: &World| {
        w.issues[&id]
            .review_for(Some("audit"))
            .is_some_and(|r| r.arbitrating)
    };
    let dispute_audit = |w: &mut World| {
        assert!(matches!(
            w.apply(&start(w, "audit")).as_slice(),
            [Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }]
        ));
        for e in seat_ack(w, &id, "cheery", Some("cheery")) {
            w.apply(&e);
        }
        let b = w.issues[&id].review_for(Some("audit")).unwrap();
        let dispute = Event::SeatReviewRecorded {
            issue: id.clone(),
            stage: b.stage.clone(),
            generation: b.generation,
            round: b.round,
            seat: "cheery".into(),
            agent: None,
            verdict: crate::Verdict::Block {
                points: vec!["lamps".into()],
            },
            failed: vec![1],
            open: vec![],
            dispute: true,
            report: None,
        };
        assert!(!w.apply(&dispute).iter().any(workflow_action));
        assert!(disputed(w));
    };
    let (mut ordered, _) = World::replay(&log);
    ordered.apply(&start(&ordered, "review"));
    for e in seat_ack(&ordered, &id, "angua", Some("angua")) {
        ordered.apply(&e);
    }
    ordered.apply(&Event::AgentChanged {
        agent: AgentId::new("angua"),
        state: AgentState::Ended,
        lost: false,
    });
    dispute_audit(&mut ordered);

    add_check(&mut log, &id, "review", false);
    let (mut w, _) = World::replay(&log);
    dispute_audit(&mut w);
    assert!(disputed(&w));
    assert!(matches!(
        w.apply(&start(&w, "review")).as_slice(),
        [Effect::PrepareReview { .. }]
    ));
    assert!(
        matches!(&w.issues[&id].preparing().unwrap().action,Action::Check{stage,..} if stage=="review")
    );
    assert!(matches!(
        w.missing()
            .start
            .iter()
            .filter(|e| workflow_action(e))
            .collect::<Vec<_>>()
            .as_slice(),
        [Effect::PrepareReview { .. }]
    ));
    let mut failed = w.clone();
    assert!(
        !finish(&mut failed, &id, check("cafe", false))
            .iter()
            .chain(&failed.missing().start)
            .any(workflow_action)
    );
    assert!(disputed(&failed));
    assert!(failed.issues[&id].review_request().is_none());
    assert!(failed.issues[&id].fix[0].contains("review check failed"));
    assert!(matches!(
        finish(&mut w, &id, check("cafe", true)).as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    assert_eq!(w.next_unstarted_seat(&id, &[]).unwrap().0, "review");
    assert!(disputed(&w));
    let w = ordered;
    assert!(disputed(&w));
    assert_eq!(w.issues[&id].active_review().unwrap().stage, "review");
    let (mut h, seen) = recorded(w, None);
    h.recover(1).unwrap();
    assert!(Recorder::offered(&seen, workflow_action).is_empty());
    h.handle(2, start(&h.world, "audit")).unwrap();
    h.recover(3).unwrap();
    h.flush(4).unwrap();
    assert_eq!(
        h.world
            .launch(&GroupId::new("watch"), Role::Arbiter, &id, None)
            .unwrap()
            .stage
            .as_deref(),
        Some("audit")
    );
    for e in seat_ack(&h.world, &id, "vetinari", None) {
        h.handle(5, e).unwrap();
    }
    h.recover(6).unwrap();
    assert!(matches!(
        Recorder::offered(&seen, workflow_action).as_slice(),
        [Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }]
    ));
    assert!(h.world.issues[&id].review_request().is_none());
    assert!(
        !h.world.issues[&id]
            .active_review()
            .unwrap()
            .seat_done("angua")
    );
}

fn delayed_review_run() {
    use crate::world::tests::{named, observed, review_submission};
    let id = IssueId::new("ankh", "12");
    let (w, _) = World::replay(&review_submission());
    let request = w.events(None, &named(&w, &id, "review")).unwrap().remove(0);
    for replace in [true, false] {
        let mut h = Host::new(w.clone(), vec![Box::new(Brains), Box::<Terms>::default()]).defer();
        h.handle(1, request.clone()).unwrap();
        let mut gather = h.flush(1).unwrap();
        assert_eq!(gather.jobs.len(), 1);
        let read = gather.jobs.pop().unwrap();
        assert_eq!(read.part, GATHER);
        h.settle(2, read.run()).unwrap();
        h.recover(2).unwrap();
        let mut batch = h.flush(3).unwrap();
        assert_eq!(batch.jobs.len(), 1);
        let job = batch.jobs.pop().unwrap();
        assert_eq!(job.part, "brains");
        assert!(job.origin.request.is_some());
        let mut draft = observed(&id, "cafe");
        let Event::PullReadiness { observation, .. } = &mut draft else {
            unreachable!()
        };
        observation.draft = true;
        h.handle(4, draft).unwrap();
        h.settle(5, job.run()).unwrap();
        assert!(
            h.problems()
                .values()
                .any(|why| why.contains("no longer eligible")),
            "{:?}",
            h.problems()
        );
        assert!(h.requested_work.is_empty());
        h.recover(6).unwrap();
        assert!(h.flush(7).unwrap().jobs.is_empty());
        assert!(!h.world.agents.values().any(|a| a.role == Role::Reviewer));
        h.handle(8, observed(&id, "cafe")).unwrap();
        h.recover(9).unwrap();
        h.recover(10).unwrap();
        let mut retry = h.flush(11).unwrap();
        assert_eq!(retry.jobs.len(), 1);
        if replace {
            let i = h.world.issues.get_mut(&id).unwrap();
            i.flow.as_mut().unwrap().review.as_mut().unwrap().round += 1;
            i.round += 1;
            h.handle(12, observed(&id, "cafe")).unwrap();
            assert!(h.world.issues[&id].review_request().is_none());
        }
        h.settle(13, retry.jobs.pop().unwrap().run()).unwrap();
        let starts = logged(&h)
            .into_iter()
            .filter_map(|e| match e {
                Event::AgentStarted {
                    agent,
                    role: Role::Reviewer,
                    ..
                } => Some(agent),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(starts.len(), usize::from(!replace), "{:?}", h.problems());
        if let Some(agent) = starts.first() {
            let r = h.world.issues[&id].review_request().unwrap();
            h.handle(
                14,
                Event::AgentStage {
                    agent: agent.clone(),
                    stage: r.stage.clone(),
                    execution: r.execution,
                    seat: Some("angua".into()),
                    location: None,
                },
            )
            .unwrap();
        }
        h.recover(15).unwrap();
        assert!(h.flush(16).unwrap().jobs.is_empty());
        assert!(h.world.issues[&id].review_request().is_none());
        assert_eq!(
            h.world
                .agents
                .values()
                .filter(|a| a.role == Role::Reviewer)
                .count(),
            starts.len()
        );
    }
}

#[test]
fn unheld_pull_follows_issue_and_pull_state() {
    use crate::model::Stage;
    use crate::unheld::{Observation, PullId};

    #[derive(Clone, Default)]
    struct Seen {
        batch: Arc<Mutex<Vec<Observation>>>,
        calls: Arc<Mutex<u64>>,
        effects: Arc<Mutex<Vec<String>>>,
    }
    impl Part for Seen {
        fn id(&self) -> &'static str {
            "seen"
        }
        fn observations(&mut self) -> Vec<Observation> {
            *self.calls.lock().unwrap() += 1;
            std::mem::take(&mut *self.batch.lock().unwrap())
        }
        fn delivers_notices(&self) -> bool {
            true
        }
        fn carry_out(&mut self, e: &Effect, _: &World, _: u64) -> Outcome {
            if matches!(
                e,
                Effect::StartReview { .. }
                    | Effect::Merge { .. }
                    | Effect::Close { .. }
                    | Effect::Notify { .. }
            ) {
                self.effects.lock().unwrap().push(e.describe());
            }
            Outcome::done()
        }
    }
    let seen = Seen::default();
    let mut w = World {
        held: true,
        ..Default::default()
    };
    w.apply(&setup(1)[0]);
    w.apply(&synced("12"));
    let ready = |key: &str, number: &str| Event::PullRequestReady {
        issue: IssueId::new("ankh", key),
        pull: Some(number.into()),
        pulls: BTreeMap::new(),
        replies: Vec::new(),
        tests: None,
    };
    w.apply(&ready("12", "57"));
    let mut h = Host::new(w, vec![Box::new(seen.clone())]);
    let pull = |host: &str, repo: &str, number: &str, branch: Option<&str>| Observation::Pull {
        id: PullId {
            host: host.into(),
            repo: repo.into(),
            number: number.into(),
        },
        branch: branch.map(String::from),
    };
    let open = pull("fake", "city/ankh", "57", Some("issue-12"));
    let pass = |h: &mut Host, batch: Vec<Observation>, count: usize| {
        *seen.batch.lock().unwrap() = batch;
        let before = *seen.calls.lock().unwrap();
        h.advance(before + 1).unwrap();
        assert_eq!(*seen.calls.lock().unwrap(), before + 1);
        let shown = h.view().problems;
        assert_eq!(
            shown
                .keys()
                .filter(|k| k.starts_with("unheld pull "))
                .count(),
            count,
            "{shown:?}"
        );
        assert!(seen.effects.lock().unwrap().is_empty());
    };
    pass(&mut h, vec![open.clone()], 0);
    h.handle(1, sync_in_m1("12", true)).unwrap();
    pass(&mut h, vec![], 1);
    let key = "unheld pull fake city/ankh#57";
    assert_eq!(h.view().problems[key], "branch issue-12");
    let status = crate::text::text(h.world(), h.problems());
    assert_eq!(
        status.matches(&format!("{key}: branch issue-12")).count(),
        1
    );
    pass(
        &mut h,
        vec![
            open.clone(),
            open,
            pull("other", "city/ankh", "57", Some("issue-12")),
            pull("fake", "city/watch", "57", Some("issue-12")),
            pull("fake", "city/ankh", "58", Some("issue-99")),
        ],
        1,
    );
    h.world.apply(&synced("13"));
    h.world.apply(&ready("13", "57"));
    h.world
        .issues
        .get_mut(&IssueId::new("ankh", "13"))
        .unwrap()
        .stage = Stage::Fixing { round: 1 };
    pass(&mut h, vec![], 0);
    h.handle(5, ready("13", "59")).unwrap();
    pass(&mut h, vec![], 1);
    pass(&mut h, vec![pull("fake", "city/ankh", "57", None)], 0);
    h.handle(6, ready("13", "63")).unwrap();
    let replaced = "unheld pull fake city/ankh#59";
    let lamps = |branch| pull("fake", "city/ankh", "59", branch);
    pass(&mut h, vec![lamps(Some("lamps"))], 1);
    pass(&mut h, vec![lamps(None)], 0);
    pass(&mut h, vec![], 0);
    assert!(!crate::text::text(h.world(), h.problems()).contains(replaced));
    pass(&mut h, vec![lamps(Some("lamps"))], 1);
    assert_eq!(h.view().problems[replaced], "branch lamps");
    assert_eq!(
        crate::text::text(h.world(), h.problems())
            .matches(&format!("{replaced}: branch lamps"))
            .count(),
        1
    );
    pass(&mut h, vec![lamps(None)], 0);

    h.world.apply(&crate::flow::tests::format_file(
        "ankh",
        "branch='lamps/{n}'",
    ));
    h.world.apply(&synced("16"));
    h.handle(
        7,
        start_on(
            &IssueId::new("ankh", "16"),
            AgentId::new("author-2"),
            Role::Author,
        ),
    )
    .unwrap();
    pass(
        &mut h,
        vec![pull("fake", "city/ankh", "64", Some("lamps/16"))],
        0,
    );
    h.world.apply(&synced("14"));
    let id = IssueId::new("ankh", "14");
    let author = AgentId::new("author-1");
    h.handle(8, start_on(&id, author.clone(), Role::Author))
        .unwrap();
    h.world.apply(&Event::AgentChanged {
        agent: author,
        state: AgentState::Ended,
        lost: false,
    });
    h.world.apply(&sync_in_m1("14", true));
    h.world.apply(&crate::flow::tests::format_file(
        "ankh",
        "branch='watch-{n}'",
    ));
    assert_eq!(
        h.world.project_flow(&id.project).facts.branch(&id.key),
        "watch-14"
    );
    pass(
        &mut h,
        vec![
            pull("fake", "city/ankh", "60", Some("lamps/14")),
            pull("fake", "city/ankh", "65", Some("watch-14")),
            pull("fake", "city/ankh", "61", Some("issue-14")),
            pull("fake", "city/ankh", "62", Some("lamps/15")),
        ],
        1,
    );
    assert_eq!(
        h.view().problems["unheld pull fake city/ankh#60"],
        "branch lamps/14"
    );
    h.world.apply(&ready("14", "60"));
    h.world
        .issues
        .get_mut(&id)
        .unwrap()
        .merged
        .insert(id.project.clone());
    pass(&mut h, vec![], 0);

    let tree_at = |path: &str, dirty| Observation::Worktree {
        project: id.project.clone(),
        machine: MachineId::new("morpork"),
        folder: FolderId::new("old-slot"),
        path: path.into(),
        dirty,
    };
    let tree = |dirty| tree_at("/srv/ankh/pool/../watch/", dirty);
    let sibling = "/srv/ankh/yard";
    pass(
        &mut h,
        vec![tree(true), tree(true), tree_at(sibling, true)],
        0,
    );
    let work = "unheld worktree old-slot on morpork";
    let second = format!("{work} (2)");
    let check_sibling = |h: &Host| {
        assert_eq!(h.view().problems[&second], "uncommitted changes");
        assert!(
            crate::text::text(h.world(), h.problems())
                .contains(&format!("{second}: uncommitted changes in {sibling}"))
        );
    };
    assert_eq!(h.view().problems[work], "uncommitted changes");
    check_sibling(&h);
    let folder = FolderId::new("f1");
    h.world.apply(&setup(1)[1]);
    let f = h.world.folders.get_mut(&folder).unwrap();
    f.holder = Some(IssueId::new("ankh", "13"));
    f.work = Some("/srv/ankh/watch".into());
    pass(&mut h, vec![], 0);
    assert!(!h.problems().contains_key(work));
    check_sibling(&h);
    h.world.folders.get_mut(&folder).unwrap().work = Some("/srv/ankh/other".into());
    pass(&mut h, vec![tree(true)], 0);
    assert!(h.problems().contains_key(work));
    pass(&mut h, vec![tree(false), tree_at(sibling, true)], 0);
    assert!(!h.problems().contains_key(work));
    check_sibling(&h);
    pass(&mut h, vec![tree_at(sibling, false)], 0);
    assert!(!h.problems().contains_key(&second));
    pass(&mut h, vec![tree(true)], 0);
    h.handle(
        9,
        Event::ProjectRemoved {
            project: id.project.clone(),
        },
    )
    .unwrap();
    pass(&mut h, vec![], 0);
    assert!(!h.problems().contains_key(work));
}

#[test]
fn host_tests_moves_stop_once_release_once_and_wait_for_placement() {
    use crate::milestone_run::Action;
    let id = ankh_one();
    let author = AgentId::new("author-1");
    let mut history = setup(1);
    history.extend([
        synced("1"),
        planned(&id),
        start_on(&id, author.clone(), Role::Author),
    ]);
    let (world, _) = World::replay(&history);
    let movement = |world: &World| {
        world
            .check(
                None,
                &crate::Command::Move {
                    issue: id.clone(),
                    stage: "ready".into(),
                    guard: crate::version::Guard::FORCE,
                },
            )
            .unwrap()
            .unwrap()
    };
    let event = movement(&world);
    let (mut follower, seen) = recorded(world.clone(), Some(Default::default()));
    follower.follow(1, &event).unwrap();
    follower.recover(2).unwrap();
    assert!(
        Recorder::offered(&seen, |e| matches!(
            e,
            Effect::StopAgent { .. } | Effect::ReleaseFolder { .. } | Effect::StartAgent { .. }
        ))
        .is_empty()
    );
    let moved_host = || {
        let stop = Unstoppable::default();
        let stops = stop.stops.clone();
        let recorder = Recorder::default();
        let seen = recorder.seen.clone();
        let mut h = Host::new(
            world.clone(),
            vec![
                Box::new(stop),
                Box::new(Brains),
                Box::new(Terms::default()),
                Box::new(recorder),
            ],
        );
        h.handle(10, event.clone()).unwrap();
        (h, stops, seen)
    };
    let (mut h, stops, seen) = moved_host();
    let milestone = |action| Event::MilestoneRunSet {
        project: id.project.clone(),
        milestone: MilestoneId::new("m1"),
        action,
        until: None,
        until_stage: None,
    };
    for time in [11, 59_999, 60_009] {
        h.recover(time).unwrap();
        assert_eq!(
            stops.lock().unwrap().as_slice(),
            std::slice::from_ref(&author)
        );
        assert!(h.problems().contains_key("stop author-1"));
    }
    h.recover(60_010).unwrap();
    assert_eq!(stops.lock().unwrap().len(), 2);
    let mut blocked = synced("1");
    if let Event::IssueSynced { depends_on, .. } = &mut blocked {
        depends_on.push(IssueId::new("ankh", "2"));
    }
    let starts = |h: &Host| {
        h.logged()
            .iter()
            .filter(|(_, e)| {
                matches!(
                    e,
                    Event::AgentStarted {
                        role: Role::Author,
                        ..
                    }
                )
            })
            .count()
    };
    let ended = Event::AgentChanged {
        agent: author.clone(),
        state: AgentState::Ended,
        lost: false,
    };
    for (gate, stop, release) in [
        (
            "issue",
            Event::AgentStoppedByPerson {
                agent: author.clone(),
            },
            Event::IssueStartedByPerson { issue: id.clone() },
        ),
        ("milestone", milestone(Action::Stop), milestone(Action::Run)),
    ] {
        let (mut gated, calls, offered) = moved_host();
        gated.handle(11, stop).unwrap();
        gated.handle(12, ended.clone()).unwrap();
        gated.recover(13).unwrap();
        gated.recover(60_020).unwrap();
        assert_eq!(starts(&gated), 0, "{gate}");
        gated.handle(60_021, release).unwrap();
        gated.recover(60_022).unwrap();
        gated.recover(120_040).unwrap();
        assert_eq!(starts(&gated), 1, "{gate}");
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            std::slice::from_ref(&author),
            "{gate}"
        );
        assert_eq!(
            Recorder::offered(&offered, |e| matches!(e, Effect::ReleaseFolder { .. })).len(),
            1,
            "{gate}"
        );
    }
    for e in [Event::Held, ended, blocked, Event::Resumed] {
        h.handle(60_020, e).unwrap();
        h.recover(60_021).unwrap();
        assert_eq!(starts(&h), 0);
    }
    h.handle(60_030, synced("1")).unwrap();
    h.recover(120_040).unwrap();
    assert_eq!(starts(&h), 1);
    assert_eq!(stops.lock().unwrap().len(), 2);
    assert!(!h.problems().contains_key("stop author-1"));
    assert_eq!(
        Recorder::offered(&seen, |e| matches!(e, Effect::ReleaseFolder { .. })).len(),
        1
    );
    assert!(
        Recorder::offered(&seen, |e| matches!(
            e,
            Effect::Prepare { .. } | Effect::Merge { .. }
        ))
        .is_empty()
    );

    struct DeferredStop(Arc<Mutex<usize>>);
    impl Part for DeferredStop {
        fn id(&self) -> &'static str {
            "stop"
        }
        fn carry_out(&mut self, e: &Effect, _: &World, _: u64) -> Outcome {
            if !matches!(e, Effect::StopAgent { .. }) {
                return Outcome::NotMine;
            }
            let calls = self.0.clone();
            Outcome::later(Work::blocking(move || *calls.lock().unwrap() += 1))
        }
    }
    let calls = Arc::new(Mutex::new(0));
    let mut h = Host::new(world.clone(), vec![Box::new(DeferredStop(calls.clone()))]).defer();
    h.handle(1, event).unwrap();
    assert_eq!(h.reload(world.clone()).len(), 1);
    assert_eq!(h.world().issues, world.issues);
    assert_eq!(*calls.lock().unwrap(), 0);

    struct Write(Arc<Mutex<usize>>);
    impl Part for Write {
        fn id(&self) -> &'static str {
            "write"
        }
        fn carry_out(&mut self, e: &Effect, w: &World, _: u64) -> Outcome {
            let Effect::Merge { issue } = e else {
                return Outcome::NotMine;
            };
            let i = &w.issues[issue];
            let calls = self.0.clone();
            Outcome::Later {
                events: vec![Event::MergeIssued {
                    issue: issue.clone(),
                    attempt: crate::model::MergeAttempt {
                        execution: i.selection.merge_execution,
                        serial: w.applied,
                        repo: issue.project.clone(),
                        number: i.pulls[&issue.project].clone(),
                        head: i.heads[&issue.project].clone(),
                    },
                }],
                work: Work::blocking(move || *calls.lock().unwrap() += 1),
            }
        }
    }
    let mut merging = world;
    let i = merging.issues.get_mut(&id).unwrap();
    i.stage = crate::model::Stage::Merging;
    i.review_ok = true;
    i.checks_ok = Some(true);
    i.pulls.insert(id.project.clone(), "57".into());
    i.heads.insert(id.project.clone(), "cafe".into());
    let mut h = Host::new(merging.clone(), vec![Box::new(Write(calls.clone()))]).defer();
    assert!(crate::moves::may_move(h.world(), &h.world().issues[&id], "plan").is_ok());
    h.run_effects(2, vec![Effect::Merge { issue: id.clone() }])
        .unwrap();
    let batch = h.take_batch();
    assert!(matches!(
        &batch.events[..],
        [(_, Event::MergeIssued { .. })]
    ));
    assert!(h.world().moves_of(&h.world().issues[&id]).is_empty());
    let loaded = World::from_loaded(h.world().objects(), h.world().catalog.clone());
    assert!(crate::moves::may_move(&loaded, &loaded.issues[&id], "plan").is_err());
    assert_eq!(h.reload(merging).len(), 1);
    assert!(crate::moves::may_move(h.world(), &h.world().issues[&id], "plan").is_ok());
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[test]
fn milestone_gate_uses_the_project_sync_once() {
    use crate::schedule::tests::own::{Desk, moves};
    let ankh = ProjectId::new("ankh");
    let (one, two) = ("Night Watch 1", "Night Watch 2");
    let listed = |title: &str, open| Event::MilestoneSynced {
        project: ankh.clone(),
        milestone: MilestoneId::new(title),
        due: None,
        number: None,
        open,
    };
    let text = format!(
        "[[schedule]]\nname='run'\nevery='day'\nat='01:00'\n\
         milestone={{run='{two}',when_empty='{one}'}}\n\
         [[schedule]]\nname='pause'\nevery='day'\nat='01:00'\n\
         milestone={{pause='{one}',when_empty='{one}'}}\n\
         [[schedule]]\nname='free'\nevery='day'\nat='02:00'\nmilestone={{pause='{one}'}}"
    );
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/ankh".into(),
            code_host: None,
            repo: None,
        },
        listed(one, true),
        listed(two, true),
        Event::ProjectFileRead {
            project: ankh.clone(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), text)].into(),
        },
    ] {
        w.apply(&event);
    }
    let desk = Desk::default();
    let count = |n: Option<usize>| {
        desk.look(|b| b.counts = n.map(|n| [(MilestoneId::new(one), n)].into()));
    };
    let mut h = Host::new(w.clone(), vec![Box::new(desk.clone())]);
    let pass = |h: &mut Host, at| {
        let batch = h.flush(at).expect("flush").batch;
        let events = batch.events.into_iter().map(|(_, e)| e);
        (events.collect::<Vec<_>>(), desk.look(|b| b.reads))
    };
    const HOUR: u64 = 3_600_000;
    pass(&mut h, 0);
    assert!(!h.next.contains_key(GATE));
    let (asked, reads) = pass(&mut h, HOUR);
    assert!(moves(&asked).is_empty() && reads == 0);
    assert_eq!(h.next.get(GATE), Some(&HOUR), "it wakes for the read");
    let (failed, reads) = pass(&mut h, HOUR + 1);
    assert!(failed.is_empty(), "a read that failed decides nothing");
    assert_eq!(reads, 1, "one read for both");
    for idle in 2..5 {
        assert_eq!(pass(&mut h, HOUR + idle), (vec![], 1), "{idle}");
    }
    assert!(!h.next.contains_key(GATE));
    count(Some(1));
    desk.look(|b| b.sync = true);
    let (busy, reads) = pass(&mut h, HOUR + 5);
    assert!(moves(&busy).is_empty() && reads == 2);
    assert_eq!(busy.len(), 2, "each says once what it waits for");
    desk.look(|b| b.sync = true);
    assert_eq!(pass(&mut h, HOUR + 6), (vec![], 3), "nothing changed");

    h.handle(HOUR + 7, Event::Held).expect("held");
    count(Some(0));
    desk.look(|b| b.sync = true);
    assert!(moves(&pass(&mut h, HOUR + 7).0).is_empty(), "held");
    let saved = h.world().objects();
    h.handle(HOUR + 8, Event::Resumed).expect("resumed");
    let mut all = pass(&mut h, HOUR + 8).0;
    all.extend(pass(&mut h, HOUR + 9).0);
    assert_eq!(moves(&all), [[one], [two]], "each target once");
    assert!(moves(&pass(&mut h, HOUR + 10).0).is_empty());
    let before = desk.look(|b| b.reads);
    let (free, reads) = pass(&mut h, 2 * HOUR);
    assert!(moves(&free).is_empty() && reads == before, "already paused");
    assert!(matches!(
        h.world()
            .schedule_runs
            .values()
            .next_back()
            .unwrap()
            .note
            .as_deref(),
        Some("Night Watch 1 already paused or stopped")
    ));

    let mut world = World::from_loaded(saved, BTreeMap::new());
    world.apply(&Event::Resumed);
    let mut follower = Host::new(world, vec![Box::new(desk.clone())]);
    follower.world.claims = Some(crate::claims::Claims {
        daemon: "carrot".into(),
        others: [(crate::Stream::Project(ankh.clone()), "vimes".into())].into(),
        ..Default::default()
    });
    desk.look(|b| (b.sync, b.reads) = (true, 0));
    for at in 11..14 {
        assert_eq!(pass(&mut follower, HOUR + at), (vec![], 1), "{at}");
    }
    for change in &all {
        follower.follow(HOUR + 8, change).expect("followed");
    }
    let runs = |h: &Host| h.world().milestone_runs.clone();
    assert_eq!(runs(&follower), runs(&h));
    assert_eq!(desk.look(|b| b.starts), 0);
}
