//! The objects a batch reports: exactly those whose value changed, and a world
//! started from the objects is the world their events replay to.

use super::*;
use crate::objects::{Changes, ObjectKey, Snapshot};

/// Every fixture's log, and a few with a hold and a person's stop at the end.
fn logs() -> Vec<Vec<Event>> {
    let mut selected = refining().log;
    selected.extend([
        crate::flow::tests::saved(
            &twelve(),
            serde_json::json!([
                {"name":"plan","brief":"Inspect the roster."},
                {"name":"cast","checkout":"worktree"},
                {"name":"land","merge":true}
            ]),
            1,
        ),
        Event::IssueFlowsEnabled,
        Event::StageEntered {
            issue: twelve(),
            stage: "plan".into(),
            source_note: None,
        },
        Event::PlanWritten {
            issue: twelve(),
            plan: crate::model::Plan {
                labels: vec!["lamps".into()],
                functions: vec!["light_lamp".into()],
                ..Default::default()
            },
        },
        Event::PlanCompared {
            issue: twelve(),
            revision: 1,
        },
        Event::PlanPublished {
            issue: twelve(),
            result: crate::plans::Published {
                created: [crate::plans::Entry::Label("lamps".into())].into(),
                ..Default::default()
            },
        },
        Event::PlanObserved {
            issue: twelve(),
            started: u64::MAX,
            seen: Default::default(),
            absent: [crate::plans::Entry::Label("lamps".into())].into(),
        },
    ]);
    let mut moved = fixing();
    moved.person(&move_to(twelve(), StageWord::New));
    let mut stopped = in_review().log;
    stopped.extend([
        Event::Held,
        Event::AgentStoppedByPerson {
            agent: agent("reviewer-1"),
        },
        Event::Resumed,
        Event::IssueStartedByPerson { issue: twelve() },
    ]);
    let mut limited = in_review().log;
    limited.extend([
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: agent("arbiter-9"),
            group: crate::ids::GroupId::new("watch"),
            role: crate::model::Role::Arbiter,
            issue: Some(twelve()),
            machine: crate::ids::MachineId::new(crate::world::LOCAL),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("hex".into()),
            model: None,
            session_id: None,
        },
        Event::AgentChanged {
            agent: agent("arbiter-9"),
            state: crate::model::AgentState::Errored {
                line: "You've hit your 5-hour limit · resets 5:40pm".into(),
                limit: true,
            },
            lost: false,
        },
    ]);
    let mut experimented = done().log;
    {
        use crate::experiment::*;
        let id = crate::ids::ExperimentId(1);
        experimented.insert(
            0,
            Event::ExperimentStarted {
                experiment: Box::new(Experiment {
                    id,
                    project: crate::ids::ProjectId::new("watch"),
                    variant: Variant::Brief {
                        role: crate::model::Role::Author,
                        text: "Lock the gate at dusk.".into(),
                    },
                    share: 50,
                    judge: Judge {
                        score: "rounds".into(),
                        better: Better::Lower,
                    },
                    size: 5,
                    budget: Budget::default(),
                    origin: Origin::Gate("gate-3".into()),
                    replay: Vec::new(),
                    started_ms: 0,
                    members: Vec::new(),
                    spent_cents: 0,
                    state: State::Running,
                    result: None,
                    decision: None,
                    ended_ms: None,
                }),
            },
        );
        experimented.extend([
            Event::ExperimentAssigned {
                experiment: id,
                issue: twelve(),
                arm: Arm::Variant,
            },
            Event::ExperimentEnded {
                experiment: id,
                result: Box::new(ExperimentResult {
                    control: ArmResult::default(),
                    variant: ArmResult::default(),
                    difference: Some(800),
                    interval: Some((300, 1300)),
                    spent_cents: 120,
                    kept: true,
                    why: "above zero".into(),
                }),
            },
            Event::DecisionMade {
                decision: crate::model::Decision {
                    id: crate::ids::DecisionId(40),
                    issue: twelve(),
                    by: ExperimentRef::Split(id).by(),
                    kind: crate::model::DecisionKind::Experiment {
                        experiment: ExperimentRef::Split(id),
                    },
                    question: "whether experiment 1 keeps its variant".into(),
                    options: OPTIONS.iter().map(|o| (*o).to_string()).collect(),
                    chosen: 0,
                    reason: "above zero".into(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    cost: Some(crate::model::Cost::Low),
                    point: None,
                    outcome: None,
                    ran_as: None,
                },
            },
        ]);
    }
    let mut schedules: Vec<Vec<Event>> = Vec::new();
    let mut host = crate::schedule::tests::Runs::default().host(World::default());
    let project = crate::ids::ProjectId::new("watch");
    host.handle(
        1,
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    )
    .unwrap();
    for (at, text) in [(1, "hour"), (2, "30m"), (3, "")] {
        let definitions = if text.is_empty() {
            Default::default()
        } else {
            crate::schedule::personal(&format!("[[schedule]]\nproject='watch'\nname='bells'\nevery='{text}'\nrun='ring'\ndebounce='5s'").parse().unwrap()).unwrap()
        };
        host.handle(at, Event::PersonalSchedulesSet { definitions })
            .unwrap();
        host.advance(at).unwrap();
        if !text.is_empty() {
            host.handle(
                at,
                Event::ScheduleChanged {
                    project: project.clone(),
                    name: "bells".into(),
                    change: Box::new(crate::schedule::Change::Triggered {
                        cause: crate::schedule::Cause::Signal("vimes".into()),
                    }),
                },
            )
            .unwrap();
        }
        schedules.push(host.logged().iter().map(|(_, e)| e.clone()).collect());
    }
    let space = "[[schedule]]\nname='space'\non='low_disk'\nmachine='re:^(?P<where>local)$'\ndebounce='5s'\nrun='ring'";
    host.handle(4, crate::schedule::tests::flow(space)).unwrap();
    host.handle(
        4,
        Event::RepositoryChanged {
            change: Box::new(crate::repository_change::Change {
                project: project.clone(),
                id: "disk-watch-1".into(),
                at_ms: 4,
                source: crate::repository_change::Source::Machine,
                detail: crate::repository_change::Detail::LowDisk {
                    machine: crate::ids::MachineId::new("local"),
                    free_bytes: 1,
                    disk_free_min: 2,
                },
            }),
        },
    )
    .unwrap();
    let entry = &host.world().schedule_queues[&project].entries["space"];
    assert_eq!(entry.since.unwrap().at_ms, 4);
    let waiting = entry.waiting.as_ref().unwrap();
    assert_eq!(
        waiting.causes,
        [crate::schedule::Cause::Signal("disk-watch-1".into())]
    );
    assert_eq!(waiting.payload.as_ref().unwrap().captures["where"], "local");
    assert_eq!(host.world().repository_feeds[&project].disk.len(), 1);
    use crate::milestone_run::Action;
    use crate::schedule::{Change, ResultOfRun};
    let hand_over = |change| Event::ScheduleChanged {
        project: project.clone(),
        name: "space".into(),
        change: Box::new(change),
    };
    let night = crate::ids::MilestoneId::new("Night Watch 1");
    let sent = |run: &str| crate::schedule_issue::Sent {
        run: run.into(),
        at_ms: 5,
    };
    for event in [
        Event::MilestoneSynced {
            project: project.clone(),
            milestone: night.clone(),
            due: Some("2026-12-24".into()),
            number: Some(7),
            open: true,
        },
        hand_over(Change::Waits {
            why: "waits, as Night Watch 1 has 2 open issues"
                .to_string()
                .into(),
        }),
        hand_over(Change::IssueSent {
            tracker: "fake ankh-morpork/watch".into(),
            sent: sent("first"),
        }),
        hand_over(Change::IssueSettled {
            tracker: "fake ankh-morpork/watch".into(),
            run: "another".into(),
            key: Some("8".into()),
        }),
        hand_over(Change::IssueSettled {
            tracker: "fake ankh-morpork/watch".into(),
            run: "first".into(),
            key: Some("9".into()),
        }),
        hand_over(Change::IssueSent {
            tracker: "fake ankh-morpork/watch".into(),
            sent: sent("second"),
        }),
        hand_over(Change::Milestones {
            action: Action::Run,
            until: None,
            until_stage: Some("plan-review".into()),
            milestones: vec![night.clone()],
        }),
        hand_over(Change::Finished {
            id: 99,
            result: ResultOfRun::Skipped("nothing to do".to_string().into()),
        }),
    ] {
        host.handle(5, event).unwrap();
    }
    let kept = World::from_loaded(host.world().objects(), Default::default());
    let queue = &kept.schedule_queues[&project];
    assert_eq!(queue, &host.world().schedule_queues[&project]);
    assert!(queue.entries["space"].waits.is_some());
    let opened = &queue.opened["space"]["fake ankh-morpork/watch"];
    assert_eq!(
        opened.last.as_deref(),
        Some("9"),
        "the answer of its own create"
    );
    assert_eq!(opened.sent, Some(sent("second")));
    assert_eq!(kept.milestones[&project][&night].number, Some(7));
    assert_eq!(kept.milestone_runs, host.world().milestone_runs);
    let old: crate::schedule::Catalog = serde_json::from_value(serde_json::json!({
        "Hogswatch": "2026-12-24", "Night Watch 1": null
    }))
    .unwrap();
    let due: Vec<_> = old.values().map(|m| (m.due.as_deref(), m.number)).collect();
    assert_eq!(due, [(Some("2026-12-24"), None), (None, None)]);
    let old: crate::schedule::Queue = serde_json::from_value(serde_json::json!({
        "serial": 3, "entries": {}
    }))
    .unwrap();
    assert!(old.opened.is_empty());
    schedules.push(host.logged().iter().map(|(_, e)| e.clone()).collect());
    let mut pending = crate::world::tests::stopped_after_plan();
    let (world, _) = World::replay(&pending);
    let id = crate::ids::IssueId::new("ankh", "12");
    let requested = world
        .events(None, &crate::world::tests::named(&world, &id, "implement"))
        .unwrap();
    let wire = serde_json::to_string(&requested).unwrap();
    assert!(
        wire.contains("StageStartRequested")
            && wire.contains("implement")
            && !wire.contains("/srv")
    );
    assert_eq!(
        world.stream(&requested[0]),
        crate::Stream::Issue(id.clone())
    );
    pending.extend(requested);
    let (mut replayed, _) = World::replay(&pending);
    let mut loaded = World::from_loaded(replayed.objects(), Default::default());
    assert_eq!(replayed.issues[&id].selection, loaded.issues[&id].selection);
    let selection = serde_json::to_value(&loaded.issues[&id].selection).unwrap();
    assert_eq!(selection["requests"], 1);
    assert_eq!(selection["start"]["stage"], "implement");
    assert_eq!(replayed.missing().start, loaded.missing().start);
    let prepared = crate::world::tests::prepared_watch();
    assert_eq!(replayed.apply(&prepared), loaded.apply(&prepared));
    let mut review = crate::world::tests::review_submission();
    let (w, _) = World::replay(&review);
    let request = w
        .events(None, &crate::world::tests::named(&w, &id, "review"))
        .unwrap();
    let wire = serde_json::to_string(&request).unwrap();
    assert!(
        wire.contains("angua")
            && wire.contains("cafe")
            && !wire.contains("/srv")
            && !wire.contains("secret")
    );
    review.extend(request);
    for consumed in [false, true] {
        let (w, _) = World::replay(&review);
        let loaded = World::from_loaded(w.objects(), Default::default());
        assert_eq!(loaded.issues[&id].selection, w.issues[&id].selection);
        assert_eq!(loaded.missing().start, w.missing().start);
        assert_eq!(loaded.issues[&id].review_request().is_none(), consumed);
        if !consumed {
            review.extend(crate::world::tests::seat_ack(
                &w,
                &id,
                "angua",
                Some("angua"),
            ));
        }
    }
    let mut all = vec![
        review,
        pending,
        selected,
        experimented,
        limited,
        cased(),
        refining().log,
        ready().log,
        working(&["w1", "w2"]).log,
        in_review().log,
        fixing().log,
        arbitration().log,
        merging().log,
        done().log,
        guild_half_merged().log,
        moved.log,
        stopped,
    ];
    all.extend(schedules);
    all
}

/// An issue in review beside project watch's eval cases: one kept with its canary, one
/// not run once, and one found whose run holds a command slot.
fn cased() -> Vec<Event> {
    use crate::cases::{Found, Listed, TextFrom};
    use crate::tests_changed::{BugRun, RunOutcome, TestRun};
    let watch = crate::ids::ProjectId::new("watch");
    let found = |key: &str| Event::CaseFound {
        project: watch.clone(),
        key: key.into(),
        found: Found {
            pull: format!("1{key}"),
            pull_ref: format!("refs/pull/1{key}/head"),
            head: format!("head-{key}"),
            merge: format!("merge-{key}"),
            base: format!("base-{key}"),
            tests: vec!["tests/check.sh".into()],
            merged_ms: 0,
        },
    };
    let ran = |key: &str, base: RunOutcome, head: RunOutcome| Event::CaseRan {
        project: watch.clone(),
        key: key.into(),
        run: BugRun {
            command: "sh tests/check.sh".into(),
            base: format!("base-{key}"),
            head: format!("head-{key}"),
            at_base: TestRun {
                outcome: base,
                tail: "the base said so".into(),
            },
            at_head: TestRun {
                outcome: head,
                tail: "the head said so".into(),
            },
        },
    };
    let text = |key: &str| Event::CaseText {
        project: watch.clone(),
        key: key.into(),
        from: Ok(TextFrom::Merge),
    };
    let mut log = in_review().log;
    log.extend([
        Event::SettingSet {
            scope: crate::settings::Scope::Project(watch.clone()),
            role: None,
            key: crate::cases::CASE_TEST.into(),
            value: crate::settings::Value::Text("sh tests/check.sh".into()),
            by: "person".into(),
        },
        Event::CasesAsked {
            project: watch.clone(),
        },
        Event::CasesListed {
            project: watch.clone(),
            at_ms: 1_000,
            listed: ["1", "2", "3"]
                .iter()
                .enumerate()
                .map(|(n, k)| Listed {
                    key: (*k).to_string(),
                    pulls: vec![format!("1{k}")],
                    merged_ms: 10 + n as u64,
                })
                .collect(),
        },
        found("1"),
        text("1"),
        ran("1", RunOutcome::Failed, RunOutcome::Passed),
        found("2"),
        text("2"),
        ran("2", RunOutcome::NotRun, RunOutcome::NotRun),
        found("3"),
    ]);
    let (w, _) = World::replay(&log);
    let effect = crate::Effect::RunCase {
        project: watch,
        key: "3".into(),
    };
    let slot = w.slot_for(&effect).unwrap();
    log.push(Event::SlotRequested {
        slot: slot.clone(),
        ticket: 1,
    });
    log.push(Event::SlotGranted {
        slot,
        ticket: Some(1),
    });
    log
}

/// Each event of `log` with a time a second after the one before.
fn timed(log: &[Event]) -> Vec<(u64, &Event)> {
    (1..)
        .map(|n| 1_700_000_000_000 + n * 1_000)
        .zip(log)
        .collect()
}

#[test]
fn each_batch_reports_what_changed_and_a_world_started_from_its_objects_is_the_replayed_one() {
    each_batch_reports_exactly_the_objects_whose_value_changed();
    a_world_started_from_its_objects_is_the_replayed_one();
}

#[test]
fn a_merge_and_a_move_back_to_new_report_the_objects_they_settle_or_remove() {
    a_merge_reports_the_issue_and_the_rounds_it_settled_but_not_its_plan();
    confirmed_pulls_survive_reload();
    a_move_to_plan_keeps_rounds_unless_replaying_a_legacy_move();
}

#[test]
fn a_done_issue_held_out_acts_reads_back_and_reopens_as_the_whole_one() {
    a_world_loaded_with_done_issues_held_out_acts_as_the_whole_one();
    a_held_out_issue_read_back_shows_as_the_whole_one();
    a_reopen_of_a_held_out_issue_removes_its_kept_plan_and_rounds();
}

#[test]
fn the_cases_log_and_an_agents_start_keep_what_they_record() {
    the_cases_log_holds_a_canary_a_try_and_a_held_slot();
    a_loop_agents_start_records_its_effort();
}

fn each_batch_reports_exactly_the_objects_whose_value_changed() {
    for log in logs() {
        let mut w = World::default();
        let mut snapshot = Snapshot::of(&w);
        let mut kept = w.objects();
        let events = timed(&log);
        let mut rest = &events[..];
        let mut size = 1;
        while !rest.is_empty() {
            let (batch, after) = rest.split_at(size.min(rest.len()));
            for (at, e) in batch {
                w.apply_at(*at, e);
            }
            let reported = snapshot.diff(&w);
            let now = w.objects();
            assert_eq!(reported, Changes::between(&kept, &now), "after {batch:?}");
            kept.apply(&reported);
            assert_eq!(kept, now, "the changes bring a store up to date");
            rest = after;
            size += 1;
        }
        assert!(
            snapshot.diff(&w).is_empty(),
            "nothing new: nothing reported"
        );
    }
}

fn a_merge_reports_the_issue_and_the_rounds_it_settled_but_not_its_plan() {
    let mut l = merging();
    let mut snapshot = Snapshot::of(&l.w);
    l.apply(Event::Merged {
        snapshot: None,
        commit: None,
        issue: twelve(),
        repo: Some(pid("watch")),
    });
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Done);
    let keys = snapshot.diff(&l.w).keys();
    assert!(keys.contains(&ObjectKey::Issue(twelve())), "{keys:?}");
    assert!(
        !keys.iter().any(|k| matches!(k, ObjectKey::Plan(_))),
        "{keys:?}"
    );
    assert!(
        l.w.issues[&twelve()]
            .reviews
            .iter()
            .all(|r| r.outcome.is_some())
            && keys.iter().any(|k| matches!(k, ObjectKey::Round(..))),
        "{keys:?}"
    );
    assert!(l.w.issues[&twelve()].plan.is_some() && !l.w.issues[&twelve()].reviews.is_empty());
}

fn confirmed_pulls_survive_reload() {
    let mut w = merging().w;
    let repo = pid("watch");
    let id = watch("9");
    let mut issue = w.issues[&twelve()].clone();
    issue.id = id.clone();
    issue.title = "Light the lamps".into();
    issue.labels = Some(vec!["lamps".into()]);
    issue.paths = vec![crate::history::Paths {
        repo: repo.clone(),
        pull: "57".into(),
        head: "beef".into(),
        files: vec!["watch.rs".into()],
    }];
    w.issues.insert(id.clone(), issue.clone());
    for (at, text) in [(1, "first"), (2, "all lit")] {
        w.apply_at(
            at,
            &Event::NoteWritten {
                note: crate::model::Note {
                    id: format!("report-{at}"),
                    issue: id.clone(),
                    kind: crate::model::NoteKind::Result,
                    by: None,
                    stage: Some("review".into()),
                    round: Some(1),
                    step: None,
                    session: None,
                    heads: Default::default(),
                    replaces: None,
                    at,
                    at_ms: at,
                    text: text.into(),
                },
            },
        );
    }
    let record = w.snapshot_merge(&issue, &repo, "57", "beef", None);
    assert_eq!(
        record.review.as_ref().unwrap().result.as_deref(),
        Some("all lit")
    );
    assert_eq!(record.files, Some(vec!["watch.rs".into()]));
    for (pull, head) in [("57", ""), ("57", "feed"), ("58", "beef")] {
        assert!(
            w.snapshot_merge(&issue, &repo, pull, head, None)
                .files
                .is_none()
        );
    }
    let mut landed = record.clone();
    landed.files = Some(vec!["landing.rs".into()]);
    landed.title = "Later title".into();
    landed.commit = Some("cafe".into());
    landed.at_ms = 12;
    let report = Event::Landed {
        project: repo.clone(),
        upto: "cafe".into(),
        baseline: Some("cafe".into()),
        commits: vec![],
        history: vec![landed],
    };
    let merged = Event::Merged {
        issue: id.clone(),
        repo: Some(repo.clone()),
        commit: None,
        snapshot: Some(Box::new(record.clone())),
    };
    for order in [[&merged, &report], [&report, &merged]] {
        let mut copy = w.clone();
        let mut snap = Snapshot::of(&copy);
        for (index, event) in order.into_iter().chain(order).enumerate() {
            copy.apply_at(10, event);

            assert_eq!(
                snap.diff(&copy)
                    .keys()
                    .iter()
                    .filter(|k| matches!(k, ObjectKey::Merge(_)))
                    .count(),
                usize::from(index < 2)
            );
        }
        assert_eq!(copy.history.len(), 2);
        let loaded = World::from_loaded(copy.objects().without_done_plans(), BTreeMap::new());
        assert!(loaded.held_out.contains_key(&id));
        let mut expected = record.clone();
        expected.at_ms = 12;
        expected.commit = Some("cafe".into());
        assert_eq!(
            loaded.merged(&repo, &Default::default(), None, None),
            [expected]
        );
        assert!(
            loaded
                .merged(&repo, &[id.clone()].into(), None, None)
                .is_empty()
        );
    }
    let mut missing = w.clone();
    let mut confirmation = merged.clone();
    if let Event::Merged {
        snapshot: Some(s), ..
    } = &mut confirmation
    {
        s.files = None;
    }
    missing.apply_at(10, &confirmation);
    missing.apply_at(12, &report);
    let combined = missing.merged(&repo, &Default::default(), None, Some("landing.rs"));
    assert_eq!(combined.len(), 1);
    assert_eq!(combined[0].title, "Light the lamps");
    let mut legacy = w;
    legacy.apply(&Event::Merged {
        issue: id,
        repo: Some(repo),
        commit: None,
        snapshot: None,
    });
    assert!(legacy.history.is_empty());
    assert!(closed_by_a_person().w.history.is_empty());
}

fn a_move_to_plan_keeps_rounds_unless_replaying_a_legacy_move() {
    let mut l = fixing();
    let mut legacy = l.w.clone();
    let mut snapshot = Snapshot::of(&l.w);
    let rounds = l.w.issues[&twelve()].reviews.clone();
    l.person(&move_to(twelve(), StageWord::New));
    let changes = snapshot.diff(&l.w);
    assert!(changes.removed.contains(&ObjectKey::Plan(twelve())));
    assert!(!changes.removed.contains(&ObjectKey::Round(twelve(), 0)));
    assert_eq!(l.w.issues[&twelve()].reviews, rounds);
    assert_loaded(&l);

    let mut snapshot = Snapshot::of(&legacy);
    legacy.apply(&Event::Moved {
        issue: twelve(),
        stage: Stage::New,
    });
    let changes = snapshot.diff(&legacy);
    assert!(changes.removed.contains(&ObjectKey::Plan(twelve())));
    assert!(changes.removed.contains(&ObjectKey::Round(twelve(), 0)));
}

/// In review with two rounds, then closed by a person in the tracker: a done
/// issue with a plan and rounds, which a reopen works again.
fn closed_by_a_person() -> Logged {
    let mut l = fixing();
    l.apply(Event::IssueSynced {
        labels: None,
        issue: twelve(),
        title: "issue watch#12".into(),
        milestone: None,
        depends_on: vec![],
        order: 12,
        from_outside: false,
        closed: true,
    });
    l
}

fn reopen() -> Event {
    synced(twelve(), 12)
}

fn a_world_loaded_with_done_issues_held_out_acts_as_the_whole_one() {
    let mut all = logs();
    all.push(closed_by_a_person().log);
    let mut held = 0;
    for log in all {
        let (replayed, _) = World::default().replay_at(timed(&log));
        let loaded = replayed.objects().without_done_plans();
        held += loaded.held_out.len();
        let w = World::from_loaded(loaded, BTreeMap::new());
        let none = BTreeMap::new();
        assert_eq!(w.missing(), replayed.missing());
        assert_eq!(
            crate::text::text(&w, &none),
            crate::text::text(&replayed, &none)
        );
        assert_eq!(View::new(&w, &none), View::new(&replayed, &none));
        for g in replayed.groups.values() {
            let ids = |w: &World| -> Vec<(IssueId, String)> {
                w.closed_by_persons(g)
                    .iter()
                    .map(|i| (i.id.clone(), i.title.clone()))
                    .collect()
            };
            assert_eq!(ids(&w), ids(&replayed), "the investigator's closed list");
        }
        let (mut a, mut b) = (w, replayed);
        let next = Event::IssueSynced {
            labels: None,
            issue: watch("14"),
            title: "Mend the clacks tower".into(),
            milestone: None,
            depends_on: vec![twelve()],
            order: 9,
            from_outside: false,
            closed: false,
        };
        assert_eq!(a.apply_at(1, &next), b.apply_at(1, &next));
        assert_eq!(a.missing(), b.missing());
    }
    assert!(held > 0, "some fixture holds a done issue with a plan");
}

fn a_held_out_issue_read_back_shows_as_the_whole_one() {
    let l = closed_by_a_person();
    let (replayed, _) = World::default().replay_at(timed(&l.log));
    let whole = replayed.objects();
    let mut w = World::from_loaded(whole.clone().without_done_plans(), BTreeMap::new());
    assert!(w.issues[&twelve()].plan.is_none());
    let read = crate::Loaded {
        objects: whole
            .objects
            .into_iter()
            .filter(|(k, o)| match (k, o) {
                (ObjectKey::Issue(i) | ObjectKey::Plan(i) | ObjectKey::Round(i, _), _) => {
                    *i == twelve()
                }
                (_, crate::Object::Agent(a)) => a.issue == Some(twelve()),
                (_, crate::Object::Decision(d)) => d.issue == twelve(),
                _ => false,
            })
            .collect(),
        held_out: BTreeMap::new(),
        after: Default::default(),
    };
    w.with_held_out(&twelve(), read);
    let none = Err("no tracker here".to_string());
    let shown = crate::text::issue(&w, &twelve(), &none);
    assert!(
        shown.as_deref().is_some_and(|t| t.contains("Plan")),
        "{shown:?}"
    );
    assert_eq!(shown, crate::text::issue(&replayed, &twelve(), &none));
    assert!(w.held_out.contains_key(&twelve()));
}

fn a_reopen_of_a_held_out_issue_removes_its_kept_plan_and_rounds() {
    let l = closed_by_a_person();
    let at = 1_800_000_000_000;
    let (replayed, _) = World::default().replay_at(timed(&l.log));
    let whole = replayed.objects();
    let loaded = whole.clone().without_done_plans();
    let h = loaded.held_out[&twelve()];
    assert!(h.plan && h.rounds >= 1, "{h:?}");
    let mut store = whole;
    let mut w = World::from_loaded(loaded, BTreeMap::new());
    let mut snapshot = Snapshot::of(&w);
    w.apply_at(at, &reopen());
    assert_eq!(w.issues[&twelve()].stage, Stage::New);
    let changes = snapshot.diff(&w);
    assert!(changes.removed.contains(&ObjectKey::Plan(twelve())));
    for n in 0..h.rounds {
        assert!(changes.removed.contains(&ObjectKey::Round(twelve(), n)));
    }
    store.apply(&changes);
    let mut full = replayed;
    full.apply_at(at, &reopen());
    assert_eq!(store, full.objects());
    let again = World::from_loaded(store.clone().without_done_plans(), BTreeMap::new());
    assert!(again.issues[&twelve()].plan.is_none());
    assert!(again.issues[&twelve()].reviews.is_empty());
    assert!(again.held_out.is_empty());
}

fn the_cases_log_holds_a_canary_a_try_and_a_held_slot() {
    let (w, _) = World::default().replay_at(timed(&cased()));
    let cases: Vec<_> = w.cases.values().collect();
    assert!(cases.iter().any(|c| c.canary_of.is_some()), "{cases:?}");
    assert!(
        cases.iter().any(|c| c.key == "2" && c.tried.is_some()),
        "{cases:?}"
    );
    let effect = crate::Effect::RunCase {
        project: crate::ids::ProjectId::new("watch"),
        key: "3".into(),
    };
    let slot = w.slot_for(&effect).unwrap();
    assert!(
        cases.iter().any(|c| c.key == "3" && c.slot.is_none()),
        "{cases:?}"
    );
    assert_eq!(w.holders(&slot.machine, true), [effect.describe()]);
    let loaded = World::from_loaded(w.objects(), BTreeMap::new());
    assert_eq!(loaded.holders(&slot.machine, true), [effect.describe()]);
}

fn a_world_started_from_its_objects_is_the_replayed_one() {
    let (mut active, mut execution) = crate::schedule::tests::matched_execution();
    let loaded = World::from_loaded(active.objects(), Default::default());
    assert_eq!(loaded.schedule_runs, active.schedule_runs);
    execution.log = Some(execution.log_key());
    for event in execution.finish(crate::schedule::ResultOfRun::Passed, 5) {
        active.apply(&event);
    }
    let loaded = World::from_loaded(active.objects(), Default::default());
    assert_eq!(loaded.schedule_runs, active.schedule_runs);
    assert_eq!(loaded.texts, active.texts);
    assert!(World::default().schedule_runs.is_empty());
    for log in logs() {
        let (replayed, _) = World::default().replay_at(timed(&log));
        let loaded = World::from_loaded(replayed.objects(), BTreeMap::new());
        assert_eq!(loaded, replayed, "every kept field");
        assert_eq!(loaded.missing(), replayed.missing());
        let none = BTreeMap::new();
        assert_eq!(
            crate::text::text(&loaded, &none),
            crate::text::text(&replayed, &none)
        );
        assert_eq!(View::new(&loaded, &none), View::new(&replayed, &none));
        let (mut a, mut b) = (loaded, replayed);
        let next = Event::IssueSynced {
            labels: None,
            issue: watch("14"),
            title: "Mend the clacks tower".into(),
            milestone: None,
            depends_on: vec![],
            order: 9,
            from_outside: false,
            closed: false,
        };
        assert_eq!(a.apply_at(1, &next), b.apply_at(1, &next));
        assert_eq!(a, b);
    }
}

fn a_loop_agents_start_records_its_effort() {
    let mut w = World::replay(&in_review().log).0;
    w.apply(&Event::AgentStarted {
        agent: agent("arbiter-3"),
        group: crate::ids::GroupId::new("watch"),
        role: crate::model::Role::Arbiter,
        issue: Some(twelve()),
        machine: crate::ids::MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("night".into()),
        model: Some("deep".into()),
        session_id: Some("vimes-1".into()),
        effort: Some("high".into()),
        brief: Some("sha256:abc".into()),
        base: Some("c0ffee".into()),
        issue_text: Some("sha256:def".into()),
    });
    let a = &w.agents[&agent("arbiter-3")];
    assert_eq!(a.effort.as_deref(), Some("high"));
    assert_eq!(a.runtime.as_deref(), Some("night"));
    assert_eq!(a.model.as_deref(), Some("deep"));
    assert_eq!(a.session_id.as_deref(), Some("vimes-1"));
    assert_eq!(a.base.as_deref(), Some("c0ffee"));
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(loaded.agents[&agent("arbiter-3")], *a);
}

#[test]
fn a_settings_revision_survives_unset_and_recreate_in_one_millisecond() {
    use crate::settings::{Scope, Value};
    use crate::version::Target;
    let target = Target::Setting {
        target: crate::settings::Target::Global,
        role: None,
        key: "sync_every".into(),
    };
    let set = |key: &str, value| Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: key.into(),
        value: Value::Number(value),
        by: "person".into(),
    };
    let unset = Event::SettingUnset {
        scope: Scope::Global,
        role: None,
        key: "sync_every".into(),
        by: "person".into(),
    };
    let mut world = World::default();
    let mut rows = world.objects();
    let mut snapshot = Snapshot::of(&world);
    let mut past = vec![];
    let mut versions = vec![crate::version::version(&world, None, &target).unwrap()];
    for (event, advance) in [
        (set("sync_every", 30), true),
        (set("ci_every", 90), false),
        (unset, true),
        (set("sync_every", 30), true),
    ] {
        world.apply_at(42, &event);
        rows.apply(&snapshot.diff(&world));
        past.push(event);
        let token = crate::version::version(&world, None, &target).unwrap();
        let loaded = World::from_loaded(rows.clone(), Default::default());
        let replayed = World::default()
            .replay_at(past.iter().map(|event| (42, event)))
            .0;
        assert_eq!(
            crate::version::version(&loaded, None, &target).unwrap(),
            token
        );
        assert_eq!(
            crate::version::version(&replayed, None, &target).unwrap(),
            token
        );
        if advance {
            assert!(!versions.contains(&token), "{versions:?}");
            versions.push(token);
        } else {
            assert_eq!(versions.last(), Some(&token));
        }
    }
}
