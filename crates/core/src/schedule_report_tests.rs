use super::fake::Bells;
use super::*;
use crate::schedule::Cause;
use crate::schedule::tests::{flow, world};
use crate::schedule_run::{Phase, Verdict};
use crate::{Host, ObjectKey, Part};

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn changed(name: &str, change: Change) -> Event {
    fake::changed(&watch(), name, change)
}

fn subject(id: &str, detail: crate::repository_change::Detail) -> Event {
    Event::RepositoryChanged {
        change: Box::new(crate::repository_change::Change {
            project: watch(),
            id: id.into(),
            at_ms: 1,
            source: crate::repository_change::Source::Channel,
            detail,
        }),
    }
}

fn closed(number: &str) -> crate::repository_change::Detail {
    crate::repository_change::Detail::Closed(crate::repository_change::Ticket {
        number: number.into(),
        milestone: None,
    })
}

fn begin(h: &mut Host, name: &str, at: u64) -> Execution {
    fake::begin(h, &watch(), name, at).unwrap()
}

fn trigger(h: &mut Host, name: &str, at: u64) {
    let cause = Cause::Signal(format!("yard-{at}"));
    h.handle(at, changed(name, Change::Triggered { cause }))
        .unwrap();
}

fn end(h: &mut Host, e: Execution, result: ResultOfRun, at: u64) -> Execution {
    fake::end(h, e, result, at).unwrap()
}

fn failed() -> ResultOfRun {
    ResultOfRun::Failed("the `bell` rope broke\nprivate output".to_string().into())
}

#[test]
fn schedule_report_targets() {
    use crate::repository_change::Detail;
    for (option, why) in [
        ("report_on='pull:12'", "event or issue:KEY"),
        ("report_on='issue:'", "event or issue:KEY"),
        ("report_on='issue:../12'", "event or issue:KEY"),
        ("report_on=12", "nonempty text"),
        ("report_on='event'\nreport_to='event'", "another name"),
        ("keep=0", "whole number"),
        ("keep='two'", "whole number"),
    ] {
        let row = format!("[[schedule]]\nname='bell'\nevery='hour'\nrun='ring'\n{option}");
        let book = crate::flow::parse(&row).unwrap().schedules;
        assert!(
            book.problems[0].contains(why),
            "{option} {:?}",
            book.problems
        );
        let mine = format!("{row}\nproject='watch'").parse().unwrap();
        assert!(crate::schedule::personal(&mine).unwrap_err().contains(why));
    }
    let issue = |key: &str| Some((false, "fake", "ankh-morpork/watch", key.to_owned()));
    let pull = |key: &str| Some((true, "fake", "ankh-morpork/watch", key.to_owned()));
    let number = || "12".to_string();
    let push = Detail::Push(crate::repository_change::Push {
        branch: "main".into(),
        before: "a".repeat(40),
        after: "b".repeat(40),
        commits: vec![],
        complete: true,
    });
    for (on, option, details, place) in [
        (
            "closed",
            "report_on='event'",
            vec![closed("7"), closed("12")],
            issue("12"),
        ),
        (
            "merged",
            "report_to='event'",
            vec![Detail::Merged {
                number: number(),
                branch: None,
            }],
            pull("12"),
        ),
        (
            "merged",
            "report_on='issue:WATCH-12'",
            vec![Detail::Merged {
                number: number(),
                branch: None,
            }],
            issue("WATCH-12"),
        ),
        (
            "merged",
            "",
            vec![Detail::Merged {
                number: number(),
                branch: None,
            }],
            None,
        ),
        ("push", "report_on='event'", vec![push], None),
    ] {
        let spec =
            format!("[[schedule]]\nname='bell'\non='{on}'\nrun='ring'\ndebounce='1s'\n{option}");
        let mut h = Host::new(world(&spec), vec![Box::new(Bells)]);
        h.flush(0).unwrap();
        for (n, detail) in details.into_iter().enumerate() {
            h.handle(1, subject(&format!("yard-{n}"), detail)).unwrap();
        }
        let e = begin(&mut h, "bell", 2000);
        let got = e.report_on.as_ref().map(|p| {
            (
                p.source.pull,
                p.source.service.as_str(),
                p.source.name.as_str(),
                p.key.clone(),
            )
        });
        assert_eq!(got, place, "{on} {option}");
        let pulls = place.as_ref().is_some_and(|p| p.0);
        let ended = end(&mut h, e, ResultOfRun::Passed, 3000);
        let orders = h.world().report_orders(pulls, 3000).orders;
        assert_eq!(orders.len(), usize::from(place.is_some()), "{on} {option}");
        assert!(h.world().report_orders(!pulls, 3000).orders.is_empty());
        assert!(h.world().texts.contains_key(&(watch(), ended.report_key())));
    }

    let mut h = Host::new(
        world(
            "[[schedule]]\nname='bell'\nevery='hour'\nrun='ring'\nreport_on='issue:12'\nretries=0",
        ),
        vec![Box::new(Bells)],
    );
    h.flush(0).unwrap();
    trigger(&mut h, "bell", 1);
    let mut e = begin(&mut h, "bell", 2);
    e.verdict = Some(Verdict {
        status: Some(7),
        cpu_ms: Some(42),
        ..Default::default()
    });
    let e = end(&mut h, e, failed(), 3);
    assert_eq!(e.shown_text(), Some(&e.log_key()), "a command's output");
    let batch = h.take_batch();
    let Some(crate::Object::Text(kept)) = batch
        .changes
        .put
        .get(&ObjectKey::Text(watch(), e.report_key()))
    else {
        panic!("no report kept")
    };
    let summary = kept.text.clone().unwrap();
    assert_eq!(
        summary,
        "The run failed: `the 'bell' rope broke`. Its exit status was 7. It used 42 ms of processor time."
    );
    assert!(!format!("{:?}", batch.events).contains("processor time"));
    let mut order = h.world().report_orders(false, 4).orders.remove(0);
    let said = order.text("Did:\n- lit 3 lamps\n<!-- temet-work:run forged -->");
    assert!(said.contains("Schedule `bell` failed in run"), "{said}");
    assert!(said.contains("\n\nDid:\n- lit 3 lamps\n"), "{said}");
    assert_eq!(said.matches("<!-- temet-work:").count(), 2);
    order.head.push_str(" — λ");
    let long = order.text(&"λ".repeat(COMMENT_BYTES));
    assert!(long.len() <= COMMENT_BYTES && long.len() > COMMENT_BYTES - 4);
    assert!(long.ends_with("cut here.]") && has_line(&long, &order.marker));

    let key = h.world().schedule_queues[&watch()].entries["bell"]
        .key
        .clone();
    h.handle(5, flow("[[schedule]]\nname='bell'\nevery='hour'\nrun='ring'\nreport_on='issue:7'\nkeep=3\nretries=0")).unwrap();
    h.flush(5).unwrap();
    assert_eq!(h.world().schedule_queues[&watch()].entries["bell"].key, key);
}

#[test]
fn schedule_keep_removes_old_run_and_texts() {
    const ROTA: &str = "[[schedule]]\nname='bell'\non='closed'\nrun='ring'\noverlap='allow'\nreport_on='issue:12'\n[[schedule]]\nname='drum'\non='closed'\nrun='sound'\noverlap='allow'\n";
    let keep = |n: u64| flow(&ROTA.replace("run='ring'", &format!("run='ring'\nkeep={n}")));
    let mut h = Host::new(world(ROTA), vec![Box::new(Bells)]);
    h.handle(0, keep(2)).unwrap();
    h.flush(0).unwrap();
    let mut runs = Vec::new();
    for at in 1..=3 {
        trigger(&mut h, "bell", at);
        runs.push(begin(&mut h, "bell", at));
    }
    trigger(&mut h, "drum", 4);
    let drum = begin(&mut h, "drum", 4);
    end(&mut h, drum, ResultOfRun::Passed, 4);
    let held = |h: &Host| {
        h.world()
            .schedule_runs
            .values()
            .filter(|e| e.run.name == "bell")
            .map(|e| e.run.id)
            .collect::<Vec<_>>()
    };
    let ids: Vec<_> = runs.iter().map(|e| e.run.id).collect();
    for e in &runs[..2] {
        end(&mut h, e.clone(), ResultOfRun::Passed, 9);
    }
    assert_eq!(held(&h), ids, "two ended and one running");
    let order = h.world().report_orders(false, 9).orders.remove(0);
    h.handle(9, order.event()).unwrap();
    h.handle(9, order.ended(Delivered::Kept("c1".into())))
        .unwrap();
    h.take_batch();
    let before = World::from_loaded(h.world().objects(), BTreeMap::new());
    let last = end(&mut h, runs[2].clone(), failed(), 10);
    assert_eq!(held(&h), ids[1..]);
    let batch = h.take_batch();
    let old = &runs[0];
    for key in [
        ObjectKey::ScheduleRun(watch(), old.run.id),
        ObjectKey::Text(watch(), old.log_key()),
        ObjectKey::Text(watch(), old.report_key()),
    ] {
        assert!(batch.changes.removed.contains(&key), "{key:?}");
    }
    assert!(!h.world().texts.contains_key(&(watch(), old.report_key())));
    let pruned = |events: &[(u64, Event)]| {
        events
            .iter()
            .filter(|(_, e)| matches!(e, Event::ScheduleChanged { change, .. } if matches!(**change, Change::Pruned { .. })))
            .count()
    };
    assert_eq!(pruned(&batch.events), 1);
    assert_eq!(
        before.schedule_runs.len(),
        4,
        "a refused commit loads the row again"
    );
    h.handle(11, last.event()).unwrap();
    assert_eq!(
        pruned(&h.take_batch().events),
        0,
        "the same result again prunes nothing"
    );
    let comment = h.world().schedule_reports.values().next().unwrap();
    assert_eq!(comment.comment.as_deref(), Some("c1"));
    let mut loaded = Host::new(
        World::from_loaded(h.world().objects(), BTreeMap::new()),
        vec![Box::new(Bells)],
    );
    assert_eq!(held(&loaded), ids[1..]);
    loaded.flush(12).unwrap();
    loaded.handle(13, keep(1)).unwrap();
    loaded.flush(13).unwrap();
    assert_eq!(
        held(&loaded),
        ids[2..],
        "a lower keep removes the rest at once"
    );
    assert_eq!(
        loaded.world().schedule_runs.len(),
        2,
        "the other schedule keeps its run"
    );
    trigger(&mut loaded, "bell", 20);
    let next = begin(&mut loaded, "bell", 20);
    assert_eq!(next.window.since, last.commit);
    end(&mut loaded, next, failed(), 21);
    let reached = loaded.world().schedule_queues[&watch()].entries["bell"]
        .reached
        .clone();
    assert_eq!(reached.unwrap().run, ids[2]);
}

#[test]
fn schedules_rediscover_marked_artifacts() {
    let mut h = Host::new(
        world(
            "[[schedule]]\nname='bell'\non='closed'\nbrief='Light the lamps'\noverlap='allow'\nreport_on='issue:12'",
        ),
        vec![Box::new(Bells)],
    );
    h.flush(0).unwrap();
    trigger(&mut h, "bell", 1000);
    let first = begin(&mut h, "bell", 1000);
    assert!(
        h.world().look_before(&first, 1000).is_empty(),
        "no earlier run"
    );
    let marker = first.marker();
    assert_eq!(
        marker,
        format!(
            "<!-- temet-work:made project=watch schedule=bell run={} -->",
            first.id
        )
    );
    assert!(
        first
            .env()
            .contains(&("TEMET_WORK_RUN_MARKER".into(), marker.clone()))
    );
    assert!(first.prompt("").contains(&format!("\n{marker}\n")));
    let item = |key: &str, at: u64, body: String| Item {
        key: key.into(),
        created_ms: Some(at),
        body,
    };
    let entries = vec![
        item("12", 1500, format!("Broken lamp\r\n  {marker}  \r\nmore")),
        item("13", 1500, format!("see {marker}")),
        item(
            "14",
            1500,
            made_marker(&ProjectId::new("guild"), "bell", &first.id),
        ),
        item("15", 1500, made_marker(&watch(), "drum", &first.id)),
        item("16", 1500, made_marker(&watch(), "bell", "other")),
        item("17", 1500 + 3 * SKEW_MS, marker.clone()),
    ];
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let finder: Finder = Arc::new(move |source, since| {
        seen.lock().unwrap().push((source.pull, since));
        Some(if source.pull {
            Ok(Recent {
                items: entries[..1].to_vec(),
                more: true,
            })
        } else {
            Ok(Recent {
                items: entries.clone(),
                more: false,
            })
        })
    });
    let finders = [finder];
    let mut ended = first.clone();
    for event in ended.finish(ResultOfRun::Passed, 2000) {
        h.handle(2000, event).unwrap();
    }
    assert_eq!(
        ended.shown_text(),
        Some(&ended.report_key()),
        "a session's report"
    );
    assert!(
        h.world().report_orders(false, 2000).orders.is_empty(),
        "the look comes first"
    );
    let found = h.world().look_after(&ended).read(&finders);
    assert_eq!(asked.lock().unwrap().len(), 2, "one read for each source");
    let keys: Vec<_> = found
        .links
        .iter()
        .map(|l| (l.place.source.pull, l.place.key.as_str()))
        .collect();
    assert_eq!(keys, [(false, "12"), (true, "12")]);
    assert_eq!(found.missed.len(), 1);
    h.handle(
        2000,
        ended.change(Change::Made {
            id: ended.run.id,
            made: found,
        }),
    )
    .unwrap();
    let said = h.world().report_orders(false, 2000).orders[0].text("Lit.");
    assert!(
        said.contains("This run made issue #12, pull request #12."),
        "{said}"
    );
    assert!(said.contains("may be incomplete"), "{said}");

    let mut ended = h.world().schedule_runs[&ended.key()].clone();
    (ended.cleaned, ended.phase) = (true, Phase::Ended);
    h.handle(2000, ended.event()).unwrap();
    let order = h.world().report_orders(false, 2000).orders.remove(0);
    h.handle(2000, order.event()).unwrap();
    h.handle(2000, order.ended(Delivered::Kept("c1".into())))
        .unwrap();
    h.handle(
        2001,
        ended.change(Change::Pruned {
            runs: vec![ended.run.id],
        }),
    )
    .unwrap();
    let mut h = Host::new(
        World::from_loaded(h.world().objects(), BTreeMap::new()),
        vec![Box::new(Bells)],
    );
    h.flush(2002).unwrap();
    trigger(&mut h, "bell", 3000);
    let mut second = begin(&mut h, "bell", 3000);
    let look = h.world().look_before(&second, 3000);
    assert_eq!(
        look.read(&finders).links.len(),
        2,
        "the pruned run's marker is still known"
    );
    second.found = Some(look.read(&finders));
    assert!(
        second
            .prompt("")
            .contains("Earlier runs of this schedule made issue #12, pull request #12.")
    );
    assert!(
        h.world()
            .look_before(&second, 2000 + WINDOW_MS - 1)
            .runs
            .len()
            == 1
    );
    assert!(
        h.world().look_before(&second, 2000 + WINDOW_MS).is_empty(),
        "a day after its end"
    );
    let reads = asked.lock().unwrap().len();
    h.flush(2000 + WINDOW_MS).unwrap();
    assert_eq!(
        asked.lock().unwrap().len(),
        reads,
        "no look while nothing starts or ends"
    );
    let none = look.read(&[]);
    assert!(none.links.is_empty() && none.missed.len() == 2);
}

struct Comments {
    threads: std::sync::Mutex<FakeThreads>,
}

impl Conversation for Comments {
    fn create<'a>(&'a self, at: &'a Place, text: &'a str) -> Call<'a, String> {
        let done = self
            .threads
            .lock()
            .unwrap()
            .create(&at.source.name, &at.key, text);
        Box::pin(std::future::ready(done))
    }
    fn find<'a>(
        &'a self,
        at: &'a Place,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        let found = self
            .threads
            .lock()
            .unwrap()
            .find(&at.source.name, &at.key, marker, id);
        Box::pin(std::future::ready(Ok(found)))
    }
    fn edit<'a>(&'a self, at: &'a Place, id: &'a str, text: &'a str) -> Call<'a, ()> {
        let done = self
            .threads
            .lock()
            .unwrap()
            .edit(&at.source.name, &at.key, id, text);
        Box::pin(std::future::ready(done))
    }
}

/// A part that delivers the reports of issues to one conversation.
#[derive(Default)]
struct Desk(Deliveries, Option<Arc<Comments>>);

impl Part for Desk {
    fn id(&self) -> &'static str {
        "desk"
    }
    fn due(&mut self, world: &World, now: u64) -> Due {
        let mut due = Due::nothing();
        let on = self.1.clone();
        self.0.due(
            world,
            false,
            now,
            |_| on.clone().map(|c| c as Arc<dyn Conversation>),
            &mut due,
        );
        due
    }
    fn settled(&mut self, note: crate::Note, world: &World, _: u64) -> Outcome {
        self.0
            .settled(*note.downcast::<Ended>().expect("a delivery"), world)
    }
}

#[test]
fn an_unsure_write_is_checked_before_another() {
    let on = Arc::new(Comments {
        threads: Default::default(),
    });
    let mut desk = Desk(Deliveries::default(), Some(Arc::clone(&on)));
    desk.0.texts = Some(Arc::new(|_, _| Ok(Some("Lit.".into()))));
    let mut h = Host::new(
        world(
            "[[schedule]]\nname='bell'\non='closed'\nrun='ring'\noverlap='allow'\nreport_on='issue:12'",
        ),
        vec![Box::new(desk), Box::new(Bells)],
    );
    h.flush(0).unwrap();
    let calls = || std::mem::take(&mut on.threads.lock().unwrap().calls);
    let mut now = 10;
    let mut run = |h: &mut Host, result: ResultOfRun| {
        now += 10 * SENT_MS;
        trigger(h, "bell", now);
        let e = begin(h, "bell", now);
        end(h, e, result, now);
        h.flush(now).unwrap();
        now
    };
    on.threads.lock().unwrap().lose = 1;
    let at = run(&mut h, ResultOfRun::Passed);
    assert_eq!(calls(), ["create"]);
    assert!(h.problems().values().any(|p| p.contains("not confirmed")));
    let next = h.flush(at + SENT_MS - 1).unwrap().next_ms;
    assert_eq!((calls().len(), next), (0, Some(at + SENT_MS)));
    h.flush(at + SENT_MS).unwrap();
    assert_eq!(
        calls(),
        ["find"],
        "its comment is there, with this run's report"
    );
    assert!(!h.problems().values().any(|p| p.contains("not confirmed")));
    h.flush(at + 2 * SENT_MS).unwrap();
    assert!(calls().is_empty());

    on.threads.lock().unwrap().lose = 1;
    let at = run(&mut h, ResultOfRun::Passed);
    h.flush(at + SENT_MS).unwrap();
    assert_eq!(calls(), ["edit", "find"], "a lost answer to an edit");
    on.threads.lock().unwrap().refuse = Some(Fault::Refused("not allowed".into()));
    let at = run(&mut h, failed());
    h.flush(at + SENT_MS).unwrap();
    let project = Stream::Project(watch());
    assert!(
        h.world().notices[&project]
            .live
            .iter()
            .any(|n| n.notice.text.contains("not allowed") && n.notice.project == Some(watch())),
        "the project's claimant tells of it"
    );
    assert_eq!(calls(), ["edit"], "a refusal is not tried again");
    assert!(h.problems().values().any(|p| p.contains("not allowed")));
    {
        let mut threads = on.threads.lock().unwrap();
        threads.refuse = None;
        threads.kept.clear();
    }
    run(&mut h, ResultOfRun::Passed);
    assert_eq!(
        calls(),
        ["edit", "find", "create"],
        "its comment was deleted"
    );

    let key = h.world().schedule_reports.keys().next().unwrap().clone();
    let mut w = World::from_loaded(h.world().objects(), BTreeMap::new());
    let d = w.schedule_reports.get_mut(&key).unwrap();
    (d.comment, d.unsure) = (None, true);
    on.threads.lock().unwrap().kept.clear();
    let mut desk = Desk(Deliveries::default(), Some(Arc::clone(&on)));
    desk.0.texts = Some(Arc::new(|_, _| Ok(Some("Lit.".into()))));
    let mut h = Host::new(w, vec![Box::new(desk), Box::new(Bells)]);
    run(&mut h, ResultOfRun::Passed);
    assert_eq!(
        calls(),
        ["find"],
        "no comment where one may be is not written over"
    );
    assert!(h.problems().values().any(|p| p.contains("none was found")));
    run(&mut h, ResultOfRun::Passed);
    assert_eq!(
        calls(),
        ["find", "create"],
        "a second whole look found none either"
    );
}

#[test]
fn failed_and_missed_runs_raise_notices() {
    use crate::notice::{Change as Told, Kind, Record};
    const HOUR: u64 = 3_600_000;
    let rota =
        "[[schedule]]\nname='bell'\nevery='hour'\nrun='ring'\noverlap='allow'\nretries=0\nkeep=2\n";
    let mut h = Host::new(
        world(&format!(
            "{rota}[[schedule]]\nname='drum'\non='closed'\nrun='sound'"
        )),
        vec![Box::new(Bells)],
    );
    let start = 1_700_000_000_000 / HOUR * HOUR;
    h.flush(start + 1).unwrap();
    let told = |h: &mut Host, at: u64| -> Vec<(Told, bool)> {
        let events = h.flush(at).unwrap().batch.events;
        events
            .into_iter()
            .filter_map(|(_, e)| match e {
                Event::NoticeChanged { change, .. } => {
                    let began = matches!(&*change, Told::Began { .. });
                    Some((*change, began))
                }
                _ => None,
            })
            .collect()
    };
    let begun = |changes: Vec<(Told, bool)>| -> Record {
        let [(Told::Began { notice, .. }, _)] = &changes[..] else {
            panic!("one notice begins: {changes:?}")
        };
        notice.clone()
    };
    let shown = |h: &Host| -> Vec<(Kind, String)> {
        h.world()
            .shown_notices()
            .map(|n| (n.kind, n.id.clone()))
            .collect()
    };
    told(&mut h, start + 2);

    trigger(&mut h, "bell", start + 3);
    let run = begin(&mut h, "bell", start + 3);
    let run = end(&mut h, run, failed(), start + 4);
    let failure = begun(told(&mut h, start + 4));
    assert_eq!(failure.kind, Kind::ScheduleFailed);
    assert_eq!(failure.project, Some(watch()));
    assert_eq!(
        failure.text,
        "schedule bell of watch failed: the `bell` rope broke"
    );
    h.handle(
        start + 5,
        run.change(Change::Finished {
            id: run.run.id,
            result: failed(),
        }),
    )
    .unwrap();
    assert!(told(&mut h, start + 6).is_empty(), "the same end again");
    let mut h = Host::new(
        World::from_loaded(h.world().objects(), BTreeMap::new()),
        vec![Box::new(Bells)],
    );
    assert!(told(&mut h, start + 7).is_empty(), "a load tells nothing");
    assert_eq!(shown(&h), [(Kind::ScheduleFailed, failure.id.clone())]);

    let late = start + 5 * HOUR + HOUR / 2;
    let missed = begun(told(&mut h, late));
    assert_eq!(missed.kind, Kind::ScheduleMissed);
    assert_eq!(
        missed.text,
        "schedule bell of watch missed 5 runs from 2023-11-14 23:00 UTC to 2023-11-15 03:00 UTC"
    );
    assert_ne!(missed.id, failure.id);
    assert!(told(&mut h, late + 1).is_empty());

    trigger(&mut h, "drum", late + 2);
    let drum = begin(&mut h, "drum", late + 2);
    end(&mut h, drum, ResultOfRun::Passed, late + 2);
    trigger(&mut h, "bell", late + 2);
    let older = begin(&mut h, "bell", late + 2);
    trigger(&mut h, "bell", late + 3);
    let newer = begin(&mut h, "bell", late + 3);
    assert!(told(&mut h, late + 3).is_empty());
    end(&mut h, newer, ResultOfRun::Passed, late + 4);
    let ended: Vec<_> = told(&mut h, late + 4)
        .into_iter()
        .map(|(change, _)| match change {
            Told::Ended { id, .. } => id,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        BTreeSet::from_iter(ended),
        BTreeSet::from([failure.id, missed.id]),
        "a newer run that passed ends both, and the other schedule's ends neither"
    );
    end(&mut h, older, failed(), late + 5);
    assert!(
        told(&mut h, late + 5).is_empty(),
        "an older run that fails later is not told"
    );

    let (mut ids, mut wrong) = (Vec::new(), Vec::new());
    for at in [late + 10, late + 20, late + 30] {
        trigger(&mut h, "bell", at);
        let run = begin(&mut h, "bell", at);
        wrong.push(run.run.id);
        end(&mut h, run, failed(), at);
        for (change, _) in told(&mut h, at) {
            match change {
                Told::Began { notice, .. } => ids.push(notice.id),
                Told::Ended { id, .. } => {
                    assert_eq!(id, ids[0], "the notice of the run no longer kept");
                }
                other => panic!("{other:?}"),
            }
        }
    }
    assert_eq!(ids.len(), 3);
    assert_eq!(
        shown(&h),
        ids[1..]
            .iter()
            .map(|id| (Kind::ScheduleFailed, id.clone()))
            .collect::<Vec<_>>()
    );
    let gone = changed(
        "bell",
        Change::Finished {
            id: wrong[0],
            result: failed(),
        },
    );
    h.handle(late + 31, gone).unwrap();
    assert!(
        told(&mut h, late + 31).is_empty(),
        "the end of a run no longer kept"
    );

    let mut alone = Host::new(
        World::from_loaded(h.world().objects(), BTreeMap::new()),
        vec![],
    );
    for n in 0..4 {
        let at = late + (n + 1) * 3 * HOUR;
        alone.flush(at).unwrap();
        trigger(&mut alone, "bell", at + 1);
        alone.flush(at + 1).unwrap();
        assert_eq!(shown(&alone).len(), 2, "no more than the runs it keeps");
    }
    let refused = alone
        .world()
        .shown_notices()
        .any(|n| n.text == "schedule bell of watch could not start: no part runs it");
    assert!(refused, "{:?}", shown(&alone));

    h.handle(late + 40, flow("")).unwrap();
    told(&mut h, late + 40);
    assert_eq!(shown(&h), [], "nor of a schedule that is gone");
}
