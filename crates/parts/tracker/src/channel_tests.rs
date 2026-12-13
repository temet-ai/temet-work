//! A project's channel: while it is connected, the project is synced when a
//! delivery says so and once after each connect, and not on its timer.

use super::*;
use temet_work_core::host::due_here;
use temet_work_core::settings::Value;

const URL: &str = "https://channel.example.com/ankh";
const NAME: &str = "ankh/morpork";

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

/// The project ankh, with its channel set.
fn world() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: NAME.into(),
        code_host: None,
        repo: None,
    });
    set_channel(&mut w, URL);
    w
}

fn set_channel(w: &mut World, url: &str) {
    let event = if url.is_empty() {
        Event::SettingUnset {
            scope: Scope::Project(ankh()),
            role: None,
            key: "webhook_channel".into(),
            by: "person".into(),
        }
    } else {
        Event::SettingSet {
            scope: Scope::Project(ankh()),
            role: None,
            key: "webhook_channel".into(),
            value: Value::Text(url.into()),
            by: "person".into(),
        }
    };
    w.apply(&event);
}

/// A part on a fake tracker that hears on `channel`, syncing every minute.
/// `listed` says whether the tracker knows ankh; a sync of a project it does
/// not know fails.
fn part_on(channel: &Arc<FakeChannel>, listed: bool) -> Trackers {
    let mut part = Trackers::default().every(60_000);
    let issue = TrackedIssue {
        meta: None,
        key: "12".into(),
        title: "The night watch keeps the rota".into(),
        body: String::new(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    };
    part.add(Box::new(FakeTracker {
        issues: if listed {
            vec![(NAME.into(), issue)]
        } else {
            Vec::new()
        },
        channel: Some(Arc::clone(channel)),
        ..FakeTracker::default()
    }));
    part
}

fn part(channel: &Arc<FakeChannel>) -> Trackers {
    part_on(channel, true)
}

/// Asks `part` what is due at `now_ms`, applies what it reports, and says
/// whether it synced ankh then.
fn synced(part: &mut Trackers, w: &mut World, now_ms: u64) -> bool {
    let reported = due_here(part, w, now_ms);
    for e in &reported.events {
        w.apply(e);
    }
    part.synced_at.get(&ankh()) == Some(&now_ms)
}

#[test]
fn a_connected_channel_stops_the_timer_and_a_delivery_syncs_once() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part(&channel);
    let mut w = world();
    assert!(
        synced(&mut part, &mut w, 0),
        "the first sync, before any connect"
    );
    assert_eq!(channel.followed(NAME).as_deref(), Some(URL));
    assert_eq!(w.channels.get(&ankh()), Some(&ChannelState::Lost));
    channel.connect(NAME);
    assert!(synced(&mut part, &mut w, 1_000), "a connect syncs once");
    assert_eq!(w.channels.get(&ankh()), Some(&ChannelState::Connected));
    let id = IssueId::new("ankh", "12");
    w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
    w.apply(&Event::PlanWritten {
        issue: id.clone(),
        plan: temet_work_core::model::Plan {
            functions: vec!["light_lamp".into()],
            ..Default::default()
        },
    });
    w.apply(&Event::PlanCompared {
        issue: id,
        revision: 1,
    });
    assert!(w.plans.dirty.is_empty());
    let quiet = (2..=60)
        .map(|m| m * 60_000)
        .any(|t| synced(&mut part, &mut w, t));
    assert!(!quiet, "no sync on the timer for an hour");
    assert_eq!(
        part.due(&w, 3_700_000).next_ms,
        None,
        "nothing is due on its own"
    );
    channel.changed(NAME);
    assert!(synced(&mut part, &mut w, 3_700_001), "a delivery syncs");
    assert!(!synced(&mut part, &mut w, 3_700_002), "once");
}

#[test]
fn a_dropped_channel_brings_the_timer_back_and_a_reconnect_syncs_once() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part(&channel);
    let mut w = world();
    channel.connect(NAME);
    assert!(synced(&mut part, &mut w, 0));
    assert!(!synced(&mut part, &mut w, 120_000));
    channel.drop_connection(NAME);
    assert!(synced(&mut part, &mut w, 121_000), "the timer is past due");
    assert_eq!(w.channels.get(&ankh()), Some(&ChannelState::Lost));
    assert!(!synced(&mut part, &mut w, 150_000));
    assert!(synced(&mut part, &mut w, 181_000), "a minute later");
    channel.connect(NAME);
    assert!(
        synced(&mut part, &mut w, 182_000),
        "the reconnect syncs once"
    );
    assert!(
        !synced(&mut part, &mut w, 300_000),
        "and the timer stops again"
    );
}

#[test]
fn a_refused_delivery_syncs_nothing_and_is_a_problem_until_one_is_taken_in() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part(&channel);
    let mut w = world();
    channel.connect(NAME);
    assert!(synced(&mut part, &mut w, 0));
    channel.refuse(NAME, "its signature does not match the secret");
    let reported = due_here(&mut part, &w, 1_000);
    assert_eq!(part.synced_at[&ankh()], 0, "no sync");
    assert_eq!(
        reported.problem.as_deref(),
        Some(
            "ankh: a delivery on its channel was refused: its signature does not match the secret"
        )
    );
    channel.changed(NAME);
    let reported = due_here(&mut part, &w, 2_000);
    assert_eq!(part.synced_at[&ankh()], 2_000);
    assert_eq!(reported.problem, None);
}

#[test]
fn a_channel_taken_out_of_the_configuration_is_followed_no_more() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part(&channel);
    let mut w = world();
    channel.connect(NAME);
    assert!(synced(&mut part, &mut w, 0));
    set_channel(&mut w, "");
    channel.changed(NAME);
    assert!(!synced(&mut part, &mut w, 1_000), "no sync for it");
    assert_eq!(channel.followed(NAME), None);
    assert!(w.channels.is_empty(), "the world says off");
    assert!(synced(&mut part, &mut w, 60_000), "the timer is back");
}

#[test]
fn a_sync_that_failed_while_connected_is_tried_again_on_the_timer() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part_on(&channel, false);
    let mut w = world();
    channel.connect(NAME);
    assert!(synced(&mut part, &mut w, 0));
    assert!(part.problem().is_some(), "the sync failed");
    assert!(!synced(&mut part, &mut w, 59_999));
    assert!(
        synced(&mut part, &mut w, 60_000),
        "the timer runs while it fails"
    );
}

#[test]
fn repeated_sync_errors_back_off_and_success_or_delivery_can_resume_them() {
    let channel = Arc::new(FakeChannel::default());
    let mut part = part_on(&channel, false);
    let mut w = world();
    channel.connect(NAME);
    let mut at = 0;
    for (n, delay) in [
        60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(synced(&mut part, &mut w, at));
        assert_eq!(part.retries[&ankh()], ((n + 1) as u32, at + delay));
        assert_eq!(
            part.tracker_reads(&w)[&ankh()]
                .failed
                .as_ref()
                .unwrap()
                .since_ms,
            0
        );
        assert!(!synced(&mut part, &mut w, at + delay - 1));
        if n > 0 {
            assert!(
                part.problem()
                    .unwrap()
                    .contains(&format!("sync failed {} time(s)", n + 1))
            );
        }
        at += delay;
    }
    channel.changed(NAME);
    assert!(
        synced(&mut part, &mut w, at - 10),
        "a new delivery can retry sooner"
    );
    part.after_read(
        Read {
            stamp: None,
            source: ankh(),
            name: NAME.into(),
            open: Ok(Vec::new()),
            milestones: Ok(Vec::new()),
        },
        &w,
        at,
    );
    assert!(part.retries.is_empty());
    let state = &part.tracker_reads(&w)[&ankh()];
    assert!(state.failed.is_none());
    assert_eq!(state.read_ms, Some(at));
    assert!(part.problem().is_none());
    assert!(
        !synced(&mut part, &mut w, at + 120_000),
        "healthy connected source is quiet"
    );
    channel.changed(NAME);
    assert!(synced(&mut part, &mut w, at + 120_001));
    assert_eq!(part.retries[&ankh()].0, 1, "a new outage starts afresh");
}

#[test]
fn repository_change_observations_reconcile() {
    use feed::{Delivery, Detail, IssueNotice, Listed, Ticket};
    let list = |w: &World, labels: &[&str]| {
        let mut sample = w.sample(&ankh(), feed::Part::Issues, None).unwrap();
        sample.listed(
            100,
            [Listed {
                ticket: Ticket {
                    number: "12".into(),
                    milestone: None,
                },
                labels: Some(labels.iter().map(|l| l.to_string()).collect()),
                created_ms: None,
            }],
        );
        sample.finish()
    };
    let apply = |w: &mut World, events: Vec<Event>| {
        let mut changes = Vec::new();
        for e in events {
            w.apply_at(100, &e);
            if let Event::RepositoryChanged { change } = e {
                changes.push(change.id);
            }
        }
        changes
    };
    let change = |id: &str| {
        IssueNotice::Change(Delivery {
            id: id.into(),
            detail: Detail::Labelled {
                number: "12".into(),
                label: "watch".into(),
                milestone: None,
            },
        })
    };
    for (known, read_first) in [(false, true), (false, false), (true, true), (true, false)] {
        let channel = Arc::new(FakeChannel::default());
        let mut tracker = part(&channel);
        let mut w = world();
        if known {
            assert!(synced(&mut tracker, &mut w, 0));
        } else {
            let mut empty = w.sample(&ankh(), feed::Part::Issues, None).unwrap();
            empty.listed(0, []);
            let events = empty.finish();
            assert!(apply(&mut w, events).is_empty());
        }
        let before = w.observation(&ankh(), feed::Part::Issues).unwrap();
        let mut ids = Vec::new();
        if read_first {
            let events = list(&w, &["watch"]);
            ids.extend(apply(&mut w, events));
            assert_eq!(ids.len(), usize::from(known), "known {known}");
            w = World::from_loaded(w.objects(), BTreeMap::new());
            assert!(list(&w, &["watch"]).is_empty());
        }
        channel.change(NAME, change("d-1"));
        channel.change(NAME, change("d-1"));
        let events = tracker.hear(&w, 1);
        ids.extend(apply(&mut w, events));
        let events = list(&w, &["watch"]);
        ids.extend(apply(&mut w, events));
        assert_eq!(ids.len(), 1, "known {known}, read first {read_first}");
        if known && read_first {
            assert!(ids[0].starts_with("read-"));
        } else {
            assert_eq!(ids, ["d-1"]);
        }
        assert!(w.delivered(&ankh(), "d-1"));
        let mut stale = w
            .sample(&ankh(), feed::Part::Issues, Some(&before))
            .unwrap();
        stale.listed(105, []);
        assert!(stale.finish().is_empty());
        w = World::from_loaded(w.objects(), BTreeMap::new());
        channel.change(NAME, change("d-1"));
        assert!(tracker.hear(&w, 2).is_empty());
        channel.change(NAME, change("same-label"));
        let events = tracker.hear(&w, 2);
        assert!(apply(&mut w, events).is_empty());
        assert!(w.delivered(&ankh(), "same-label"));
        let removed = list(&w, &[]);
        assert!(apply(&mut w, removed).is_empty());
        channel.change(NAME, change("d-2"));
        let events = tracker.hear(&w, 3);
        assert_eq!(apply(&mut w, events), ["d-2"]);
        assert!(list(&w, &["watch"]).is_empty());
        channel.change(
            NAME,
            IssueNotice::Removed {
                id: "d-3".into(),
                number: "12".into(),
                label: "watch".into(),
            },
        );
        let events = tracker.hear(&w, 4);
        assert!(apply(&mut w, events).is_empty());
        let events = list(&w, &["watch"]);
        let added = apply(&mut w, events);
        assert_eq!(added.len(), 1);
        assert_ne!(added, ids);
        w.projects.get_mut(&ankh()).unwrap().name = "ankh/guards".into();
        assert!(
            w.sample(&ankh(), feed::Part::Issues, Some(&before))
                .is_none()
        );
        w.projects.get_mut(&ankh()).unwrap().leaving = true;
        assert!(w.sample(&ankh(), feed::Part::Issues, None).is_none());
    }
}
