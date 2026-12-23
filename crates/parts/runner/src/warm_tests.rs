use std::sync::{Arc, Mutex};

use super::*;
use crate::fake::{CHECK, Call, FAIL_PROGRAM, FakeRunner};
use temet_work_core::Host;
use temet_work_core::launch::{InitialInput, WarmBrief};
use temet_work_core::model::{FolderKind, Step};
use temet_work_core::settings::{Choice, Value};
use temet_work_core::warm::{Fork, Warm};

const START: u64 = 1_000 * 60_000;

/// A runtime whose warm sessions run `pre-read`, the briefs it was given and the program that
/// trusts a folder.
struct Quill(Arc<Mutex<Vec<WarmBrief>>>, &'static str);

fn program(words: &[&str]) -> Program {
    Program {
        argv: words.iter().map(ToString::to_string).collect(),
        env: vec![],
    }
}

impl Part for Quill {
    fn id(&self) -> &'static str {
        "quill"
    }

    fn choices(&self) -> Vec<Choice> {
        vec![Choice {
            key: "runtime".into(),
            allowed: vec!["quill".into()],
            default: Some("quill".into()),
            takes: Default::default(),
            accounts: vec![],
            resumes: vec![],
        }]
    }

    fn warm_builders(&self) -> WarmBuilders {
        let (briefs, trust) = (self.0.clone(), self.1);
        let build = move |b: &WarmBrief| {
            briefs.lock().unwrap().push(b.clone());
            Ok(ScheduleProgram {
                readiness: Some(program(&["temet-work", "readiness", "quill"])),
                program: program(&["pre-read", &b.session]),
                trust: Some(program(&[trust, "trust-folder", "quill"])),
            })
        };
        [("quill".to_string(), Arc::new(build) as _)].into()
    }
}

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn set(key: &str, value: Value) -> Event {
    Event::SettingSet {
        scope: Scope::Project(watch()),
        role: None,
        key: key.into(),
        value,
        by: "file".into(),
    }
}

struct Yard {
    host: Host,
    fake: FakeRunner,
    briefs: Arc<Mutex<Vec<WarmBrief>>>,
}

impl Yard {
    /// A project whose only session stage the group does is planning, with warm sessions on.
    fn new(fake: FakeRunner, world: World, deferred: bool, trust: &'static str) -> Self {
        let fake = fake.prints("-c", "done\n");
        let briefs = Arc::default();
        let mut runners = Runners::default();
        runners.add(Box::new(fake.clone()));
        let parts: Vec<Box<dyn Part>> = vec![
            Box::new(Quill(Arc::clone(&briefs), trust)),
            Box::new(runners),
        ];
        let host = Host::new(world, parts);
        Self {
            host: if deferred { host.defer() } else { host },
            fake,
            briefs,
        }
    }

    fn on(fake: FakeRunner, deferred: bool) -> Self {
        Self::trusting(fake, deferred, "temet-work")
    }

    fn trusting(fake: FakeRunner, deferred: bool, trust: &'static str) -> Self {
        let world = World {
            readers: Some("/srv/readers".into()),
            log: Some("/srv/log".into()),
            ..World::default()
        };
        let mut yard = Self::new(fake, world, deferred, trust);
        for e in [
            Event::ProjectAdded {
                project: watch(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("w1"),
                project: watch(),
                machine: MachineId::new(LOCAL),
                path: "/srv/slots/w1".into(),
                kind: FolderKind::Worktree {
                    checkout: "/srv/watch".into(),
                },
            },
            Event::GroupCreated {
                group: temet_work_core::ids::GroupId::new("night"),
                name: "Night watch".into(),
                projects: vec![watch()],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: Some([Step::Refine].into()),
                agents: Default::default(),
            },
            set("warm", Value::Flag(true)),
        ] {
            yard.host.handle(START, e).unwrap();
        }
        yard
    }

    fn warm(&self) -> Warm {
        let key = (watch(), "plan".to_string());
        self.host
            .world()
            .warm
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    fn phase(&self) -> Option<Phase> {
        self.warm().session.map(|s| s.phase)
    }

    fn started(&self) -> Vec<Start> {
        self.fake.starts().lock().unwrap().clone()
    }

    fn stops(&self) -> usize {
        let calls = self.fake.calls();
        let calls = calls.lock().unwrap();
        calls.iter().filter(|c| matches!(c, Call::Stop(_))).count()
    }

    /// Runs the jobs of one batch at `now`.
    fn step(&mut self, now: u64) {
        for job in self.host.flush(now).unwrap().jobs {
            self.host.settle(now, job.run()).unwrap();
        }
    }
}

fn why(phase: Option<Phase>) -> String {
    match phase {
        Some(Phase::Failed { why, .. }) => why,
        other => panic!("not failed: {other:?}"),
    }
}

#[test]
fn a_warm_session_reads_in_the_readers_folder_with_no_credentials_and_is_stopped_after_its_turn() {
    let mut yard = Yard::on(FakeRunner::default(), false);
    yard.host.advance(START).unwrap();
    let id = yard.warm().session.unwrap().id;
    assert_eq!(yard.phase(), Some(Phase::Reading));
    let [start] = yard.started().try_into().unwrap();
    assert_eq!(start.program.argv, ["pre-read", &id]);
    assert_eq!(start.cwd, yard.briefs.lock().unwrap()[0].folder);
    assert_eq!(start.labels["warm"], id);
    assert_eq!(start.labels["log"], "/srv/log");
    assert!(!start.labels.contains_key("agent") && !start.labels.contains_key("issue"));
    for key in [
        AGENT_VAR,
        SECRET_VAR,
        PERSON_VAR,
        DAEMON_VAR,
        "TEMET_WORK_SOCKET",
    ] {
        let given = start.program.env.iter().rev().find(|(k, _)| k == key);
        assert_eq!(given.map(|(_, v)| v.as_str()), Some(""), "{key}");
    }
    let task = yard.briefs.lock().unwrap()[0].task.clone();
    assert_eq!(task, temet_work_core::warm::TASK);
    let commands: Vec<String> = yard
        .fake
        .calls()
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            Call::Exec { program, .. } if program.argv[0] == "temet-work" => {
                Some(program.argv[1].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(commands, ["trust-folder", "readiness"]);

    yard.host.advance(START + 1).unwrap();
    assert_eq!(yard.phase(), Some(Phase::Ready));
    assert_eq!(yard.stops(), 1);
    let events = yard.host.logged().len();
    for at in 2..30 {
        yard.host.advance(START + at).unwrap();
    }
    assert_eq!(yard.host.logged().len(), events, "nothing more to do");
    assert_eq!((yard.started().len(), yard.stops()), (1, 1));
}

#[test]
fn a_warm_session_that_goes_wrong_is_stopped_once_and_not_started_again() {
    let within = READ_WITHIN_MS;
    let key = format!("ghp_{}", "a1".repeat(18));
    let raw = format!("usage limit reached\n{key} {}", "clacks ".repeat(90));
    for (case, at, says) in [
        ("late", within, "after 15 minutes"),
        ("limit", 1, "usage limit reached"),
        ("prompt", 1, "stopped at a prompt"),
        ("ended", 1, "terminal ended"),
        ("off", 1, "not wanted"),
        ("start", 0, "did not start"),
        ("folder", 0, "cannot prepare"),
        ("trust", 0, "cannot trust"),
        ("not ready", 0, "not ready"),
    ] {
        let mut fake = FakeRunner::default();
        match case {
            "start" => fake.fail_next_start(RunnerError::Unreached("no clacks".into())),
            "folder" => fake = fake.exec_fails(RunnerError::Other("no clacks".into())),
            "not ready" => fake = fake.prints("readiness", "wait"),
            _ => {}
        }
        let trust = if case == "trust" {
            FAIL_PROGRAM
        } else {
            "temet-work"
        };
        let mut yard = Yard::trusting(fake, false, trust);
        yard.host.advance(START).unwrap();
        if at > 0 {
            let terminal = TerminalId(yard.warm().session.unwrap().terminal.unwrap());
            match case {
                "late" => yard.fake.work(&terminal),
                "limit" => yard.fake.end_in_reported_error(&terminal, &raw),
                "prompt" => yard.fake.block(&terminal, "permission"),
                "ended" => yard.fake.end_program(&terminal),
                _ => {
                    yard.fake.work(&terminal);
                    yard.host
                        .handle(START, set("warm", Value::Flag(false)))
                        .unwrap();
                }
            }
            if case == "late" {
                let due = yard.host.advance(START + 1).map(|_| yard.phase());
                assert_eq!(due, Ok(Some(Phase::Reading)), "it still reads");
            }
            yard.host.advance(START + at).unwrap();
        }
        yard.host.advance(START + at + 1).unwrap();
        let said = why(yard.phase());
        assert!(said.contains(says), "{case}: {said}");
        let kept: Vec<String> = yard
            .host
            .logged()
            .iter()
            .filter_map(|(_, e)| match e {
                Event::WarmChanged { session } => match &session.phase {
                    Phase::Stopping { failed } => failed.clone(),
                    Phase::Failed { why, .. } => Some(why.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let stopped = usize::from(at > 0 && case != "ended");
        assert_eq!(kept.len(), 1 + stopped, "{case}: {kept:?}");
        for text in kept {
            assert_eq!(text, said, "{case}");
            assert!(text.chars().count() <= 256 && !text.contains(['\n', '\r']));
            assert!(!text.contains(&key), "{case}: {text}");
        }
        let events = yard.host.logged().len();
        for more in 2..30 {
            yard.host.advance(START + at + more).unwrap();
        }
        assert_eq!(yard.host.logged().len(), events, "{case}: no loop");
        let started = usize::from(!matches!(case, "folder" | "trust" | "not ready"));
        assert_eq!(yard.started().len(), started, "{case}");
        assert_eq!(yard.stops(), stopped, "{case}");
    }
}

#[test]
fn a_stop_that_fails_is_tried_again_with_a_growing_wait() {
    let mut fake = FakeRunner::default();
    for _ in 0..3 {
        fake.fail_next_stop(RunnerError::Other("no clacks".into()));
    }
    let mut yard = Yard::on(fake, false);
    yard.host.advance(START).unwrap();
    let mut tried = Vec::new();
    let mut before = 0;
    for minute in 0..12 {
        for second in [1, 30] {
            yard.host
                .advance(START + minute * 60_000 + second * 1_000)
                .unwrap();
        }
        if yard.stops() > before {
            assert_eq!(yard.stops(), before + 1);
            before = yard.stops();
            tried.push(minute);
        }
        if minute == 0 {
            assert_eq!(yard.phase(), Some(Phase::Stopping { failed: None }));
            let problem = yard
                .host
                .problems()
                .values()
                .any(|p| p.contains("stop warm"));
            assert!(problem, "{:?}", yard.host.problems());
        }
    }
    assert_eq!(tried, [0, 1, 3, 7]);
    assert_eq!(yard.phase(), Some(Phase::Ready));
}

#[test]
fn a_change_while_the_folder_is_prepared_starts_no_terminal() {
    for case in ["none", "held", "off", "checkout", "account", "claim"] {
        let mut yard = Yard::on(FakeRunner::default(), true);
        let prepared = yard.host.flush(START).unwrap().jobs;
        assert_eq!(yard.phase(), Some(Phase::Starting), "{case}");
        let events = match case {
            "held" => vec![Event::Held],
            "off" => vec![set("warm", Value::Flag(false))],
            "checkout" => vec![
                Event::FolderRemoved {
                    folder: FolderId::new("w1"),
                },
                Event::FolderAdded {
                    folder: FolderId::new("w2"),
                    project: watch(),
                    machine: MachineId::new(LOCAL),
                    path: "/srv/slots/w2".into(),
                    kind: FolderKind::Worktree {
                        checkout: "/srv/elsewhere".into(),
                    },
                },
            ],
            "account" => vec![
                Event::AccountSet {
                    account: "vimes".into(),
                    runtime: "quill".into(),
                    machine: MachineId::new(LOCAL),
                    folder: "/srv/vimes".into(),
                },
                set("account", Value::Text("vimes".into())),
            ],
            _ => vec![],
        };
        for e in events {
            yard.host.handle(START + 1, e).unwrap();
        }
        if case == "claim" {
            yard.host
                .set_claims(Some(temet_work_core::Claims::default()));
        }
        for job in prepared {
            yard.host.settle(START + 2, job.run()).unwrap();
        }
        yard.step(START + 3);
        let starts = yard.started().len();
        assert_eq!(starts, usize::from(case == "none"), "{case}");
        match case {
            "none" => assert_eq!(yard.phase(), Some(Phase::Reading)),
            "claim" => assert_eq!(yard.phase(), Some(Phase::Starting)),
            _ => drop(why(yard.phase())),
        }
    }
}

#[test]
fn a_restart_carries_a_reading_session_on_and_ignores_what_is_not_its_own() {
    for (case, want) in [
        ("listed", Some(Phase::Ready)),
        ("gone", None),
        ("other log", None),
        ("other terminal", None),
    ] {
        let mut yard = Yard::on(FakeRunner::default(), false);
        yard.host.advance(START).unwrap();
        let s = yard.warm().session.unwrap();
        let mut again = Yard::new(FakeRunner::default(), yard.host.world().clone(), false, "");
        let mut update = Update {
            terminal: TerminalId(s.terminal.clone().unwrap()),
            labels: yard.started()[0].labels.clone(),
            status: Status::Between,
            doing: None,
            turns: Some(1),
        };
        match case {
            "other log" => drop(update.labels.insert("log".into(), "/srv/other".into())),
            "other terminal" => update.terminal = TerminalId("stolen".into()),
            _ => {}
        }
        let listed = if case == "gone" { vec![] } else { vec![update] };
        again.fake.list_next(listed);
        again.host.advance(START + 1).unwrap();
        again.host.advance(START + 2).unwrap();
        match want {
            Some(phase) => assert_eq!(again.phase(), Some(phase), "{case}"),
            None => assert_ne!(again.phase(), Some(Phase::Ready), "{case}"),
        }
        assert!(again.started().is_empty(), "{case}");
    }
    let mut yard = Yard::on(FakeRunner::default(), true);
    yard.host.flush(START).unwrap();
    let mut again = Yard::new(FakeRunner::default(), yard.host.world().clone(), false, "");
    again.host.advance(START + 1).unwrap();
    assert!(why(again.phase()).contains("interrupted"));
    assert!(again.started().is_empty());
}

#[test]
fn a_session_out_of_reach_fails_once_holds_no_place_and_goes_only_with_its_project() {
    use temet_work_core::listing::{ListedFolder, ListedGroup, ListedProject, Listing};
    for listed in [true, false] {
        let mut yard = Yard::on(FakeRunner::default(), false);
        yard.host.advance(START).unwrap();
        let far = MachineId::new("pseudopolis");
        let mut w = yard.host.world().clone();
        let last = w.warm.values_mut().next().unwrap();
        last.session.as_mut().unwrap().spec.machine = far.clone();
        let id = last.session.as_ref().unwrap().id.clone();
        let own = Listing {
            projects: vec![ListedProject {
                id: watch(),
                host: "fake".into(),
                name: "ankh-morpork/watch".into(),
                paused: false,
            }],
            folders: vec![ListedFolder {
                project: watch(),
                machine: MachineId::new(LOCAL),
                slot: "w1".into(),
                path: "/srv/slots/w1".into(),
                kind: FolderKind::Worktree {
                    checkout: "/srv/watch".into(),
                },
                clones: false,
            }],
            groups: vec![ListedGroup {
                id: temet_work_core::ids::GroupId::new("night"),
                name: "Night watch".into(),
                projects: vec![watch()],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                queue_low: None,
                investigate_every: None,
                does: vec![Step::Refine],
                agents: Default::default(),
            }],
            settings: vec![(
                (Scope::Project(watch()), None, "warm".into()),
                Value::Flag(true),
            )],
            ..Listing::default()
        };
        let own = if listed { own } else { Listing::default() };
        w.listings.insert(MachineId::new(LOCAL), own);
        w.listings.insert(far.clone(), Listing::default());
        let mut host = Yard::new(FakeRunner::default(), w.clone(), false, "");
        let mut claims = temet_work_core::Claims {
            global: true,
            ..Default::default()
        };
        claims.projects.insert(watch());
        host.host.set_claims(Some(claims));
        host.host.advance(START + READ_WITHIN_MS - 1).unwrap();
        assert_eq!(host.phase(), Some(Phase::Reading), "listed {listed}");
        assert_eq!(host.host.world().slots_in_use(&far), 1);
        let mut events = 0;
        for more in 0..20 {
            host.host.advance(START + READ_WITHIN_MS + more).unwrap();
            let now = host.host.logged().len();
            assert!(more < 2 || now == events, "listed {listed}: it goes on");
            events = now;
        }
        let end = host.host.world();
        assert_eq!(end.slots_in_use(&far), 0, "listed {listed}");
        assert_eq!(end.slots_in_use(&MachineId::new(LOCAL)), 0);
        assert!(end.requests.is_empty() && end.active_slots.is_empty());
        assert!(host.started().is_empty(), "listed {listed}");
        assert_eq!(host.stops(), 0, "no terminal is in reach");
        let failures = host.host.logged().iter().filter(|(_, e)| {
            matches!(e, Event::WarmChanged { session }
                if session.id == id && matches!(session.phase, Phase::Failed { .. }))
        });
        assert_eq!(failures.count(), 1);
        if listed {
            assert!(why(host.phase()).contains("out of this daemon's reach"));
            assert_eq!(host.warm().session.unwrap().id, id, "none was made again");
        } else {
            assert!(!end.projects.contains_key(&watch()));
            assert!(end.warm.is_empty(), "the row goes with its project");
        }
        let loaded = World::from_loaded(end.objects(), end.catalog.clone());
        assert_eq!(loaded.warm, end.warm);
        let logged = host.host.logged().iter().map(|(at, e)| (*at, e));
        assert_eq!(w.replay_at(logged).0.warm, end.warm);
    }
}

#[test]
fn an_agent_starts_as_a_fork_with_its_whole_first_prompt_or_fresh_when_the_check_fails() {
    for checked in [false, true] {
        for works in [true, false] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../target/tw-test")
                .join(format!("runner-fork-{}", std::process::id()));
            let fake = FakeRunner::default().prints("-c", "done\n");
            let mut part = Runners::default().prompt_dir(dir.clone());
            part.add(Box::new(fake.clone()));
            let mut yard = Yard::on(FakeRunner::default(), false);
            yard.host.handle(START, Event::IssueFlowsEnabled).unwrap();
            yard.host.advance(START).unwrap();
            yard.host.advance(START + 1).unwrap();
            let issue = IssueId::new("watch", "12");
            yard.host
                .handle(
                    START + 2,
                    Event::IssueSynced {
                        labels: None,
                        issue: issue.clone(),
                        title: "Mend the lamp".into(),
                        milestone: None,
                        depends_on: vec![],
                        order: 1,
                        from_outside: false,
                        closed: false,
                    },
                )
                .unwrap();
            let mut w = yard.host.world().clone();
            let group = temet_work_core::ids::GroupId::new("night");
            let mut launch = w.launch(&group, Role::Refiner, &issue, None).unwrap();
            let Some(Fork { session, .. }) = launch.fork.clone() else {
                panic!("a fork");
            };
            launch.initial = Some(InitialInput {
                check: CHECK,
                definition: None,
            });
            launch.check = checked.then(|| {
                Box::new(temet_work_core::launch::Readiness {
                    program: program(&["temet-work", "readiness", "quill"]),
                    resuming: None,
                    cleanup: None,
                    session: None,
                })
            });
            let check = if works { "temet-work" } else { FAIL_PROGRAM };
            let run = Effect::Run {
                launch: Box::new(launch),
                runtime: "quill".into(),
                program: program(&["fresh"]),
                before: None,
                resume: Some(Box::new(ResumeRun::Fork {
                    warm: session.clone(),
                    check: program(&[check, "has-session"]),
                    program: program(&["forked"]),
                })),
            };
            let mut outcome = part.carry_out(&run, &w, START + 3);
            let mut events = Vec::new();
            while let Outcome::Later { events: e, work } = outcome {
                for e in e {
                    w.apply(&e);
                    events.push(e);
                }
                outcome = part.settled(work.wait(), &w, START + 3);
            }
            let Outcome::Done { events: last, .. } = outcome else {
                panic!("{outcome:?}");
            };
            for e in last {
                w.apply(&e);
                events.push(e);
            }
            let start = fake.starts().lock().unwrap()[0].clone();
            assert_eq!(start.program.argv, [if works { "forked" } else { "fresh" }]);
            assert!(start.labels.contains_key("first"), "its brief is typed in");
            let secret = |(k, v): &(String, String)| k == SECRET_VAR && !v.is_empty();
            assert!(start.program.env.iter().any(secret), "its own secret");
            let agent = w.agents.values().next().unwrap();
            assert_eq!(agent.forked_from.is_some(), works);
            assert_eq!(agent.resumed_from, None);
            let told = events.iter().filter(|e| match e {
                Event::SessionForked { warm, .. } => works && *warm == session,
                Event::SessionNotForked { warm, .. } => !works && *warm == session,
                Event::SessionResumed { .. } | Event::SessionNotResumed { .. } => panic!("{e:?}"),
                _ => false,
            });
            assert_eq!(told.count(), 1, "{events:?}");
            let left = w.launch(&group, Role::Refiner, &IssueId::new("watch", "12"), None);
            let usable = w.warm[&(watch(), "plan".into())].session.clone().unwrap();
            assert_eq!(usable.phase == Phase::Ready, works, "{left:?}");
            drop(part);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn a_session_that_continues_another_stage_starts_as_its_own_stages_agent() {
    use temet_work_core::launch::{AgentFile, Continues};
    for checked in [false, true] {
        for works in [true, false] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../target/tw-test")
                .join(format!("runner-continues-{}", std::process::id()));
            let fake = FakeRunner::default()
                .prints("role-file", "angua\n")
                .prints("-c", "done\n");
            let mut part = Runners::default().prompt_dir(dir.clone());
            part.add(Box::new(fake.clone()));
            let mut w = Yard::on(FakeRunner::default(), false).host.world().clone();
            let issue = IssueId::new("watch", "12");
            let group = temet_work_core::ids::GroupId::new("night");
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: "Mend the lamp".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            let from = AgentId::new("refiner-1");
            w.apply(&Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: from.clone(),
                group: group.clone(),
                role: Role::Refiner,
                issue: Some(issue.clone()),
                machine: MachineId::new(LOCAL),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some("quill".into()),
                model: None,
                session_id: Some("old".into()),
            });
            w.apply(&Event::AgentChanged {
                agent: from.clone(),
                state: AgentState::Ended,
                lost: true,
            });
            let mut launch = w.launch(&group, Role::Refiner, &issue, None).unwrap();
            assert!(launch.resume.is_some(), "{:?}", launch.fresh);
            launch.continues = Some(Continues {
                stage: "plan".into(),
                folder: "/srv/watch".into(),
                too_large: 200_000,
            });
            launch.initial = Some(InitialInput {
                check: CHECK,
                definition: Some(AgentFile {
                    path: "agents/angua.md".into(),
                    checkout: None,
                    options: vec!["--agent".into(), String::new()],
                    add_dir: "--add-dir".into(),
                }),
            });
            launch.check = checked.then(|| {
                Box::new(temet_work_core::launch::Readiness {
                    program: program(&["temet-work", "readiness", "quill"]),
                    resuming: None,
                    cleanup: None,
                    session: None,
                })
            });
            let check = if works { "temet-work" } else { FAIL_PROGRAM };
            let run = Effect::Run {
                launch: Box::new(launch),
                runtime: "quill".into(),
                program: program(&["fresh"]),
                before: None,
                resume: Some(Box::new(ResumeRun::Try {
                    from: from.clone(),
                    session_id: "copy".into(),
                    check: program(&[check, "has-session"]),
                    program: program(&["copied", "now light it"]),
                })),
            };
            let mut outcome = part.carry_out(&run, &w, START + 3);
            let mut events = Vec::new();
            while let Outcome::Later { events: e, work } = outcome {
                for e in e {
                    w.apply(&e);
                    events.push(e);
                }
                outcome = part.settled(work.wait(), &w, START + 3);
            }
            let Outcome::Done { events: last, .. } = outcome else {
                panic!("{outcome:?}");
            };
            events.extend(last);
            let start = fake.starts().lock().unwrap()[0].clone();
            let argv: &[&str] = if works {
                &["copied", "--agent", "angua", "now light it"]
            } else {
                &["fresh", "--agent", "angua"]
            };
            assert_eq!(start.program.argv, argv, "checked {checked}");
            let typed = start.labels.contains_key("first");
            assert_eq!(typed, !works, "a copy has its brief in its program");
            let told = events.iter().filter(|e| match e {
                Event::SessionResumed {
                    from: f,
                    session_id,
                    ..
                } => works && *f == from && session_id == "copy",
                Event::SessionNotResumed { from: f, .. } => !works && *f == from,
                _ => false,
            });
            assert_eq!(told.count(), 1, "{events:?}");
            drop(part);
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
