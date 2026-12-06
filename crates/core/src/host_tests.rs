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
        Outcome::Done {
            events: vec![],
            effects: vec![Effect::Run {
                launch: Box::new(launch),
                runtime: "brains".into(),
                program,
                before: None,
                resume: None,
            }],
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
                agent: launch.agent.clone(),
                group: launch.group.clone(),
                role: launch.brief.role,
                issue: launch.brief.issue.clone(),
                machine: launch.machine.clone(),
                folder: launch.folder.clone(),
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
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: key.parse().unwrap_or(0),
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
fn each_event_is_applied_at_the_time_it_is_logged_with() {
    let mut h = host(Vec::new());
    let issue = IssueId::new("ankh", "1");
    h.handle(5_000, synced("1")).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(5_000));
    // The same again changes nothing, so the time stays.
    h.handle(7_000, synced("1")).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(5_000));
    let renamed = Event::IssueSynced {
        issue: issue.clone(),
        title: "Mend the clock tower".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        closed: false,
    };
    h.handle(9_000, renamed).expect("handle");
    assert_eq!(h.world().updated.at(&issue), Some(9_000));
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
    // The project came from the configuration after the host started: the next
    // round has it.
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

#[test]
fn a_synced_issue_starts_a_refiner_through_the_parts_and_logs_it() {
    let mut h = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("handle");
    let agent = h
        .world()
        .agents
        .get(&AgentId::new("refiner-1"))
        .expect("refiner-1");
    assert_eq!(agent.issue, Some(IssueId::new("ankh", "1")));
    // A reader with no `machine` setting runs on this machine.
    assert_eq!(agent.machine, MachineId::new(crate::world::LOCAL));
    assert!(h.problems().is_empty(), "{:?}", h.problems());
    let logged = logged(&h);
    assert_eq!(logged.len(), 5);
    assert!(matches!(logged[4], Event::AgentStarted { .. }));
}

#[test]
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
                agent: me.clone(),
                group: GroupId::new("watch"),
                role: Role::Investigator,
                issue: None,
                machine: MachineId::new(crate::world::LOCAL),
                folder: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
        ],
        "one start, the second tick none"
    );
    // Its word ends the investigation at once, stamped with the host's clock.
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

#[test]
fn agents_are_numbered_by_role_in_the_order_they_start() {
    let mut h = host(vec![Box::new(Brains), Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("one");
    h.handle(2, synced("2")).expect("two");
    let ids: Vec<&str> = h.world().agents.keys().map(|a| a.0.as_str()).collect();
    assert_eq!(ids, ["refiner-1", "refiner-2"]);
}

#[test]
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

#[test]
fn issue_text_no_part_reads_is_refused_with_the_reason() {
    let mut h = host(vec![Box::new(Terms::default())]);
    h.handle(1, synced("1")).expect("handle");
    assert_eq!(
        h.issue_text(&IssueId::new("ankh", "1")),
        Err("no part in this build reads issue text".into())
    );
}

#[test]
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

#[test]
fn a_batch_holds_its_events_with_their_times_and_the_objects_they_changed() {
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

#[test]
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

#[test]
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
    // refiner-1's stop after its plan fails, and author-1's after a person
    // closes the issue in its tracker.
    feed(&mut h, [synced("1"), planned(&ankh_one())]);
    feed(
        &mut h,
        [Event::IssueSynced {
            issue: ankh_one(),
            title: "Mend clock 1".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![],
            order: 1,
            closed: true,
        }],
    );
    let line = |h: &Host, agent: &str| h.problems().get(&format!("stop {agent}")).cloned();
    let timed_out = Some("the request timed out".to_string());
    assert_eq!(line(&h, "author-1"), timed_out);
    assert_eq!(line(&h, "refiner-1"), timed_out);

    // A tick asks for both stops again; both fail, and both lines stay.
    h.advance(2).expect("tick");
    assert_eq!(line(&h, "author-1"), timed_out);
    assert_eq!(line(&h, "refiner-1"), timed_out);

    // The next poll reports author-1 ended, with no stop of it carried out:
    // its line goes, and refiner-1's, which still runs, stays.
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

#[test]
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

    // The next round asks for its stop again and starts no other author.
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

    // Once it has ended its line goes, and a fresh author starts in the
    // issue's folder, with none of `starts` used.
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
                        agent: launch.agent.clone(),
                        group: launch.group.clone(),
                        role: launch.brief.role,
                        issue: launch.brief.issue.clone(),
                        machine: launch.machine.clone(),
                        folder: launch.folder.clone(),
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

#[test]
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

#[test]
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
    // The batch was not kept: the daemon starts again from what was, and the
    // work it decided on is settled as lost, never run.
    // The refiner's start and the close.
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

#[test]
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

#[test]
fn work_that_fails_lists_its_effect_as_a_problem_until_it_is_done() {
    let slow = Slow::default();
    let mut h = deferred(&slow);
    let close = |key: &str| Effect::Close {
        issue: IssueId::new("ankh", key),
    };
    // Offered by the loop, not a command: what fails is listed.
    let (part, outcome) = h.offer(&close("13"), 0);
    let mut stack = Vec::new();
    h.take(
        &mut stack,
        part,
        Origin {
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

#[test]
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

#[test]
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
    // Status and the view list it under Problems, as they list a given-up issue.
    let status = crate::text::text(h.world(), h.problems());
    assert!(
        status.contains(&format!("Problems\n  {key}: {line}\n")),
        "{status}"
    );
    let view = crate::view::View::new(h.world(), h.problems());
    assert_eq!(view.problems.get(key), Some(&line));
    // A later file that does not parse either takes its place, at its commit.
    h.handle(3, read("bad3333333333333", "[merge]\nhow = \"fast\"\n"))
        .expect("logged");
    h.advance(4).expect("advanced");
    let listed: Vec<&String> = h
        .problems()
        .keys()
        .filter(|k| crate::files::of_a_project_file(k))
        .collect();
    assert_eq!(listed, ["ankh's .temet-work/config.toml at bad333333333"]);
    // A file that is applied takes the line away.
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

#[test]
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
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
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
    }
}

fn reviewed(round: u8, approve: bool) -> Event {
    Event::ReviewFinished {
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
        },
        Event::Merged {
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

#[test]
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

#[test]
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

#[test]
fn a_host_started_on_a_log_gives_no_notice_for_what_it_holds() {
    let bell = Bell::default();
    let (world, _) = World::replay(&new_to_done());
    let mut h = Host::new(world, vec![Box::new(bell.clone())]);
    h.advance(0).expect("advance");
    h.advance(1_000).expect("advance");
    assert!(bell.told().is_empty(), "{:?}", bell.told());
}

#[test]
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

#[test]
fn a_problem_line_that_appears_gives_one_notice_and_one_that_stays_none() {
    let (bell, feed) = (Bell::default(), Feed::default());
    let mut h = Host::new(
        World::default(),
        vec![Box::new(bell.clone()), Box::new(feed.clone())],
    );
    let set = |p: Option<&str>| *feed.problem.lock().expect("problem") = p.map(String::from);
    let told = || bell.told().len();
    h.advance(0).expect("the first batch");
    set(Some("the tracker cannot be reached"));
    h.advance(1).expect("advance");
    assert_eq!(
        bell.told(),
        [crate::notice::Notice::problem(
            "feed",
            "the tracker cannot be reached"
        )]
    );
    for n in 2..12 {
        if n == 5 {
            set(Some("the tracker still cannot be reached"));
        }
        h.advance(n).expect("advance");
    }
    assert_eq!(
        told(),
        1,
        "a line that stays, or changes its text, gives none"
    );
    set(None);
    h.advance(12).expect("advance");
    set(Some("the tracker cannot be reached"));
    h.advance(13).expect("advance");
    assert_eq!(told(), 2, "a line that came back after it was cleared");
    // The delivering part's own problem never gives a notice.
    *bell.problem.lock().expect("problem") = Some("notify env:HOOK: status 500".into());
    h.advance(14).expect("advance");
    assert_eq!(told(), 2);
    assert!(h.problems().contains_key("bell"));
}

#[test]
fn problems_there_when_the_host_starts_give_no_notice() {
    let (bell, feed) = (Bell::default(), Feed::default());
    *feed.problem.lock().expect("problem") = Some("the tracker cannot be reached".into());
    let mut h = Host::new(
        World::default(),
        vec![Box::new(bell.clone()), Box::new(feed.clone())],
    );
    h.advance(0).expect("advance");
    h.advance(1).expect("advance");
    assert!(bell.told().is_empty());
}

#[test]
fn an_issue_that_starts_waiting_on_a_person_to_merge_gives_one_notice() {
    let bell = Bell::default();
    let mut h = Host::new(World::default(), vec![Box::new(bell.clone())]);
    let mut events = new_to_done();
    events.insert(
        2,
        Event::SettingSet {
            scope: crate::settings::Scope::Project(ProjectId::new("ankh")),
            role: None,
            key: "merged_by".into(),
            value: crate::settings::Value::Text("person".into()),
            by: "person".into(),
        },
    );
    // The author names pull request 57; the daemon does not merge it.
    for e in &mut events {
        if let Event::PullRequestReady { pulls, .. } = e {
            pulls.insert(ProjectId::new("ankh"), "57".into());
        }
    }
    let merged = events.pop().expect("the merge");
    for e in events {
        h.handle(0, e).expect("handle");
    }
    assert_eq!(
        h.world().issues[&IssueId::new("ankh", "1")].stage,
        Stage::Merging
    );
    let waits = |told: &[crate::notice::Notice]| {
        told.iter()
            .filter(|n| matches!(n, crate::notice::Notice::ToMerge { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        waits(&bell.told()),
        [crate::notice::Notice::ToMerge {
            issue: IssueId::new("ankh", "1"),
            title: "Mend clock 1".into(),
            repo: ProjectId::new("ankh"),
            number: "57".into(),
        }]
    );
    // Further batches while it waits tell nothing more; the merge is a stage change.
    h.advance(1_000).expect("advance");
    h.handle(2_000, merged).expect("merged");
    assert_eq!(waits(&bell.told()).len(), 1);
    assert_eq!(
        moves(&bell.told()).last(),
        Some(&(Stage::Merging, Stage::Done))
    );
}

/// Gives the free space it holds as this machine's disk reading.
struct Disk(Arc<Mutex<u64>>);

impl Part for Disk {
    fn id(&self) -> &'static str {
        "disk"
    }
    fn disk_free(&self) -> BTreeMap<MachineId, crate::model::DiskReading> {
        let free_bytes = *self.0.lock().expect("lock");
        BTreeMap::from([(
            MachineId::new(crate::world::LOCAL),
            crate::model::DiskReading {
                free_bytes,
                read_ms: 0,
            },
        )])
    }
}

#[test]
fn a_machine_below_its_disk_limit_is_listed_under_problems_until_it_has_room_again() {
    let free = Arc::new(Mutex::new(5 * crate::disk::GB));
    let mut h = Host::new(World::default(), vec![Box::new(Disk(Arc::clone(&free)))]);
    h.set_disk_limits(BTreeMap::from([(MachineId::new("local"), 20)]));
    h.advance(1).expect("tick");
    assert_eq!(
        h.problems().get("disk on local").map(String::as_str),
        Some(
            "5.0 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
             no new agent starts there"
        )
    );
    *free.lock().expect("lock") = 25 * crate::disk::GB;
    h.advance(2).expect("tick");
    assert_eq!(h.problems().get("disk on local"), None);
    // A machine with no limit is never listed, however full.
    *free.lock().expect("lock") = 0;
    h.set_disk_limits(BTreeMap::new());
    h.advance(3).expect("tick");
    assert_eq!(h.problems().get("disk on local"), None);
}

/// What the parts in the analyst tests were offered, and what they answer: a
/// close gives the issue back closed, as a tracker does, and each other effect
/// of the analyst's work is done.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    fn all(&self) -> Vec<String> {
        self.0.lock().expect("lock").clone()
    }

    fn of(&self, word: &str) -> usize {
        self.all().iter().filter(|e| e.contains(word)).count()
    }
}

struct Recorder(Seen);

impl Part for Recorder {
    fn id(&self) -> &'static str {
        "recorder"
    }
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        self.0.0.lock().expect("lock").push(effect.describe());
        match effect {
            Effect::Close { issue } => Outcome::Done {
                events: vec![Event::IssueSynced {
                    issue: issue.clone(),
                    title: "Reviewers repeat the lint".into(),
                    milestone: None,
                    depends_on: vec![],
                    order: 9,
                    closed: true,
                }],
                effects: vec![],
            },
            Effect::Replay { .. } | Effect::File { .. } | Effect::StopAgent { .. } => {
                Outcome::done()
            }
            _ => Outcome::NotMine,
        }
    }
}

fn recording(world: World, claims: crate::Claims) -> (Host, Seen) {
    let seen = Seen::default();
    let mut host = Host::new(world, vec![Box::new(Recorder(seen.clone()))]);
    host.set_claims(Some(claims));
    (host, seen)
}

fn global() -> crate::Claims {
    crate::Claims {
        daemon: "vimes".into(),
        global: true,
        ..crate::Claims::default()
    }
}

#[test]
fn an_analyst_over_its_budget_is_stopped() {
    use crate::variant::tests::{NOW, analysing, watch};
    let (world, analyst) = analysing();
    let (mut host, seen) = recording(world, global());
    host.handle(
        NOW,
        Event::AnalysisCosted {
            group: watch(),
            cents: 99,
        },
    )
    .expect("handled");
    assert!(host.world().analysing(&watch()).is_some(), "still under 100 cents");
    host.handle(
        NOW,
        Event::AnalysisCosted {
            group: watch(),
            cents: 100,
        },
    )
    .expect("handled");
    let ended = logged(&host);
    assert!(
        ended.iter().any(|e| matches!(
            e,
            Event::AnalysisEnded {
                reason: crate::eval::EndReason::Budget,
                ..
            }
        )),
        "{ended:?}"
    );
    assert_eq!(seen.of(&format!("stop {analyst}")), 1, "{:?}", seen.all());
}

/// A world just after a variant won the working set, with the holdout replay not
/// started.
fn won_the_working_set() -> (World, crate::ids::VariantId) {
    use crate::variant::tests::*;
    let (mut w, analyst) = analysing();
    let id = offered(&mut w, &analyst, &offer(vec![rewrite("AGENTS.md")], &["w1"], &[]));
    step(&mut w);
    report_working(&mut w, id, win());
    w.apply(&Event::VariantJudged {
        id,
        gate: crate::eval::VariantGate::Working,
        went_on: true,
        why: "it won".into(),
        at_ms: NOW,
    });
    (w, id)
}

#[test]
fn a_daemon_that_follows_a_holdout_start_runs_no_replay() {
    use crate::variant::tests::NOW;
    let (world, id) = won_the_working_set();
    let start = Event::VariantReplayStarted {
        id,
        set: crate::eval::CaseSet::Holdout,
        run_ms: 7,
    };
    // The daemon that logs it, holding the global claim, runs the replay.
    let (mut committer, seen) = recording(world.clone(), global());
    committer.handle(NOW, start.clone()).expect("handled");
    assert_eq!(seen.of("replay variant"), 1, "{:?}", seen.all());
    // Another daemon holding the global claim by now follows it and runs none.
    let (mut follower, seen) = recording(world, global());
    follower.follow(NOW, &start).expect("followed");
    assert_eq!(seen.of("replay variant"), 0, "{:?}", seen.all());
    assert_eq!(
        follower
            .world()
            .variants
            .values()
            .map(|v| v.tries(crate::eval::CaseSet::Holdout))
            .sum::<u32>(),
        1,
        "the start is in its world all the same"
    );
}

#[test]
fn a_daemon_that_follows_a_code_variant_files_no_issue() {
    use crate::eval::{Offer, OfferKind};
    use crate::variant::tests::{NOW, analysing};
    let (world, analyst) = analysing();
    let code = Offer {
        stage: crate::model::Step::Review,
        pattern: "a check the reviewer repeats".into(),
        kind: OfferKind::Code {
            title: "Reviewers repeat the lint".into(),
            text: "text".into(),
        },
        expects_fix: vec![crate::ids::CaseId::new("w1")],
        expects_break: vec![],
    };
    let event = world.offer_variant(Some(&analyst), &code).expect("accepted");
    let (mut committer, seen) = recording(world.clone(), global());
    committer.handle(NOW, event.clone()).expect("handled");
    assert_eq!(seen.of("file \"Reviewers repeat the lint\""), 1, "{:?}", seen.all());
    let (mut follower, seen) = recording(world, global());
    follower.follow(NOW, &event).expect("followed");
    assert_eq!(seen.of("file "), 0, "{:?}", seen.all());
}

#[test]
fn a_filed_issue_whose_variant_was_withdrawn_while_nobody_held_it_is_closed_by_its_next_holder() {
    use crate::eval::{Offer, OfferKind, VariantGate};
    use crate::variant::tests::{NOW, analysing, watch};
    let (mut world, analyst) = analysing();
    let code = Offer {
        stage: crate::model::Step::Review,
        pattern: "a check the reviewer repeats".into(),
        kind: OfferKind::Code {
            title: "Reviewers repeat the lint".into(),
            text: "text".into(),
        },
        expects_fix: vec![crate::ids::CaseId::new("w1")],
        expects_break: vec![],
    };
    let event = world.offer_variant(Some(&analyst), &code).expect("accepted");
    world.apply_at(NOW, &event);
    let nine = IssueId::new("ankh", "9");
    world.apply(&Event::IssueFiled {
        group: watch(),
        agent: analyst,
        issue: nine.clone(),
        title: "Reviewers repeat the lint".into(),
        milestone: None,
    });
    world.apply(&Event::IssueSynced {
        issue: nine.clone(),
        title: "Reviewers repeat the lint".into(),
        milestone: None,
        depends_on: vec![],
        order: 9,
        closed: false,
    });
    let id = crate::ids::VariantId(1);
    let overturn = world
        .overturn_variant(None, id, VariantGate::Offer, "not worth it")
        .expect("a person may");
    // The daemon holding the global claim follows the withdrawal; no daemon holds
    // the issue, so nothing closes it.
    let (mut host, seen) = recording(world, global());
    host.follow(NOW, &overturn).expect("followed");
    host.recover(NOW).expect("recovered");
    assert_eq!(seen.of("close "), 0, "{:?}", seen.all());
    // A daemon takes the issue's claim: its next round closes it, once.
    host.set_claims(Some(crate::Claims {
        issues: [nine.clone()].into(),
        ..global()
    }));
    host.recover(NOW + 1).expect("recovered");
    assert_eq!(seen.of("close "), 1, "{:?}", seen.all());
    host.recover(NOW + 2).expect("recovered");
    assert_eq!(seen.of("close "), 1, "it repeats safely: {:?}", seen.all());
}
