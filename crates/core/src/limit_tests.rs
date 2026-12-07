//! An account's usage limit: recorded from an agent's limit error, holding
//! back every start on that runtime and machine until a minute after the
//! reset, ended by a logged [`Event::LimitReset`], listed by `status`, and
//! kept alike by a replay and by the objects a store keeps.

use std::collections::BTreeMap;

use super::*;
use crate::event::Verdict;
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{AgentSpec, Plan, Stage};
use crate::objects::Snapshot;
use crate::world::LOCAL;

const MINUTE: u64 = 60_000;
/// 27 November 2026 at 16:40 UTC, in milliseconds since 1970.
const AT_1640: u64 = 1_795_797_600_000;
/// The same day at 17:40 UTC, when the limit resets.
const AT_1740: u64 = AT_1640 + 60 * MINUTE;
const LIMIT: &str = "You've hit your 5-hour limit · resets 5:40pm";

fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

fn spec(runtime: &str) -> AgentSpec {
    AgentSpec {
        id: runtime.into(),
        runtime: runtime.into(),
        model: "hex".into(),
        effort: None,
        escalate_to: None,
    }
}

/// A group of `project`'s issues in milestone m1, every role on `runtime`.
fn group(id: &str, project: &str, runtime: &str) -> Event {
    group_doing(id, project, runtime, None)
}

/// [`group`], doing only the steps of `does` when it names some.
fn group_doing(id: &str, project: &str, runtime: &str, does: Option<Vec<Step>>) -> Event {
    Event::GroupCreated {
        group: GroupId::new(id),
        name: format!("The {id}"),
        projects: vec![ProjectId::new(project)],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 3,
        model: None,
        queue_low: Some(0),
        investigate_every: None,
        does,
        agents: [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
        ]
        .into_iter()
        .map(|r| (r, spec(runtime)))
        .collect(),
    }
}

fn sync(project: &str, key: &str, order: u64) -> Event {
    Event::IssueSynced {
        issue: issue(project, key),
        title: format!("Wind the clock of the Tower of Art, part {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: Vec::new(),
        order,
        closed: false,
    }
}

fn started(agent: &str, group: &str, role: Role, on: IssueId, runtime: &str, at: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new(group),
        role,
        issue: Some(on),
        machine: MachineId::new(at),
        folder: None,
        secret_digest: None,
        runtime: Some(runtime.into()),
        model: None,
        session_id: None,
    }
}

fn errored(agent: &str, resets_ms: Option<u64>) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Errored {
            line: LIMIT.into(),
            resets_ms,
        },
        lost: false,
    }
}

fn hex_on(machine: &str) -> Account {
    Account {
        runtime: "hex".into(),
        machine: MachineId::new(machine),
        name: None,
    }
}

/// The watch's refiner on ankh#1, running hex on this machine, whose turn
/// ended on the limit at 16:40; the events, each at its time.
fn limited() -> Vec<(u64, Event)> {
    vec![
        (AT_1640 - 10 * MINUTE, group("watch", "ankh", "hex")),
        (AT_1640 - 10 * MINUTE, sync("ankh", "1", 1)),
        (
            AT_1640 - 10 * MINUTE,
            started(
                "refiner-1",
                "watch",
                Role::Refiner,
                issue("ankh", "1"),
                "hex",
                LOCAL,
            ),
        ),
        (AT_1640, errored("refiner-1", Some(AT_1740))),
    ]
}

fn world_at(events: &[(u64, Event)]) -> World {
    World::default()
        .replay_at(events.iter().map(|(at, e)| (*at, e)))
        .0
}

/// The issues `effects` start a refiner on.
fn refiners(effects: &[Effect]) -> Vec<IssueId> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartAgent {
                role: Role::Refiner,
                issue,
                ..
            } => Some(issue.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_limit_error_limits_its_runtime_on_its_machine() {
    let mut w = world_at(&limited());
    assert_eq!(
        w.limits,
        BTreeMap::from([(
            hex_on(LOCAL),
            Limit {
                resets_ms: AT_1740,
                opens_ms: AT_1740 + MINUTE,
            }
        )])
    );
    // Other runtimes here and hex elsewhere are not limited.
    for (agent, runtime, machine, key) in [
        ("refiner-2", "omnian", LOCAL, "2"),
        ("refiner-3", "hex", "mac", "3"),
    ] {
        w.apply_at(AT_1640, &sync("ankh", key, 2));
        w.apply_at(
            AT_1640,
            &started(
                agent,
                "watch",
                Role::Refiner,
                issue("ankh", key),
                runtime,
                machine,
            ),
        );
    }
    assert_eq!(w.limits.len(), 1, "{:?}", w.limits);
    // An error with no reset time records nothing.
    w.apply_at(AT_1640 + MINUTE, &errored("refiner-2", None));
    assert_eq!(w.limits.len(), 1, "{:?}", w.limits);
    // A second error with an earlier reset keeps the later opening.
    w.apply_at(AT_1640 + MINUTE, &errored("refiner-3", Some(AT_1640)));
    assert_eq!(
        w.limits[&hex_on("mac")].opens_ms,
        AT_1640 + 2 * MINUTE,
        "the error came after its reset: a minute from the error"
    );
    w.apply_at(AT_1640 + MINUTE, &errored("refiner-1", Some(AT_1640)));
    assert_eq!(w.limits[&hex_on(LOCAL)].opens_ms, AT_1740 + MINUTE);
    // Once the agent was continued after this reset, the same limit coming
    // back records nothing.
    let mut w = world_at(&limited());
    w.apply_at(
        AT_1740 + MINUTE,
        &Event::LimitReset {
            account: hex_on(LOCAL),
            opens_ms: AT_1740 + MINUTE,
        },
    );
    w.apply_at(
        AT_1740 + MINUTE,
        &Event::Continued {
            agent: AgentId::new("refiner-1"),
            resets_ms: AT_1740,
        },
    );
    w.apply_at(AT_1740 + MINUTE, &errored("refiner-1", Some(AT_1740)));
    assert!(w.limits.is_empty(), "{:?}", w.limits);
}

#[test]
fn a_reset_already_passed_holds_the_account_a_minute_from_the_error() {
    let mut events = limited();
    events.pop();
    let late = AT_1740 + MINUTE / 2;
    events.push((late, errored("refiner-1", Some(AT_1740))));
    let w = world_at(&events);
    assert_eq!(w.limits[&hex_on(LOCAL)].opens_ms, late + MINUTE);
    // Without a time, the opening is a minute from the reset.
    let mut w = World::default();
    for (_, e) in &events {
        w.apply(e);
    }
    assert_eq!(w.limits[&hex_on(LOCAL)].opens_ms, AT_1740 + MINUTE);
}

#[test]
fn starts_on_a_limited_account_wait_for_the_reset() {
    let mut events = limited();
    events.push((AT_1640, group("klatch", "klatch", "omnian")));
    let mut w = world_at(&events);
    // ankh#2 is taken for refining, but its hex refiner waits; klatch#1's
    // omnian refiner starts.
    let taken = w.apply_at(AT_1640 + MINUTE, &sync("ankh", "2", 2));
    assert_eq!(refiners(&taken), Vec::<IssueId>::new());
    assert_eq!(w.issues[&issue("ankh", "2")].stage, Stage::Refining);
    let other = w.apply_at(AT_1640 + MINUTE, &sync("klatch", "1", 3));
    assert_eq!(refiners(&other), [issue("klatch", "1")]);
    assert_eq!(refiners(&w.missing().start), [issue("klatch", "1")]);

    // An issue in review with CI passed and no reviewer running, and the
    // group's investigation, wait too.
    let review = issue("ankh", "3");
    w.apply(&sync("ankh", "3", 4));
    {
        let i = w.issues.get_mut(&review).expect("there");
        i.stage = Stage::InReview { round: 1 };
        i.checks_ok = Some(true);
        i.group = Some(GroupId::new("watch"));
        i.plan = Some(Plan::default());
    }
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: AT_1640,
    });
    let waiting = |e: &Effect| {
        matches!(e, Effect::StartReview { issue, .. } if *issue == review)
            || matches!(e, Effect::Investigate { group } if group.0 == "watch")
    };
    assert!(!w.missing().start.iter().any(waiting));
    assert!(w.waits_for_limit(&Effect::StartReview {
        issue: review.clone(),
        round: 1
    }));

    // Once the limit's end is logged, every start goes out again.
    assert_eq!(w.limit_due_ms(AT_1740), Some(AT_1740 + MINUTE));
    assert_eq!(w.limit_events(AT_1740 + MINUTE - 1), Vec::<Event>::new());
    let ends = w.limit_events(AT_1740 + MINUTE);
    assert_eq!(
        ends,
        [Event::LimitReset {
            account: hex_on(LOCAL),
            opens_ms: AT_1740 + MINUTE,
        }]
    );
    w.apply_at(AT_1740 + MINUTE, &ends[0]);
    assert!(w.limits.is_empty());
    assert_eq!(w.limit_due_ms(AT_1740), None);
    let start = w.missing().start;
    assert_eq!(
        refiners(&start),
        [issue("ankh", "2"), issue("klatch", "1")],
        "in their usual order"
    );
    assert!(start.iter().any(waiting), "{start:?}");
}

/// The issue's arbiter, in whatever group starts it.
fn arbiter_group(effects: &[Effect]) -> Option<GroupId> {
    effects.iter().find_map(|e| match e {
        Effect::StartAgent {
            role: Role::Arbiter,
            group,
            ..
        } => Some(group.clone()),
        _ => None,
    })
}

#[test]
fn a_start_waits_on_the_account_of_the_group_its_stage_runs_in() {
    // The watch refines, writes and reviews on hex; the arbiters arbitrate
    // on omnian. Hex on this machine is limited.
    let mut events = limited();
    events[0].1 = group_doing(
        "watch",
        "ankh",
        "hex",
        Some(vec![Step::Refine, Step::Author, Step::Review]),
    );
    events.push((
        AT_1640,
        group_doing("arbiters", "ankh", "omnian", Some(vec![Step::Arbitrate])),
    ));
    let mut w = world_at(&events);
    let blocked = issue("ankh", "3");
    w.apply(&sync("ankh", "3", 3));
    {
        let i = w.issues.get_mut(&blocked).expect("there");
        i.stage = Stage::InReview { round: 3 };
        i.group = Some(GroupId::new("watch"));
        i.plan = Some(Plan::default());
    }
    // A blocking verdict starts the arbiter on omnian, which is open, though
    // the issue was taken by the watch, whose hex is limited.
    let ruled = w.apply_at(
        AT_1640 + MINUTE,
        &Event::ReviewFinished {
            issue: blocked.clone(),
            round: 3,
            verdict: Verdict::Block {
                points: vec!["say who stopped the clock".into()],
            },
            failed: None,
            open: None,
        },
    );
    assert_eq!(w.issues[&blocked].stage, Stage::Arbitration { round: 3 });
    assert_eq!(arbiter_group(&ruled), Some(GroupId::new("arbiters")));
    assert_eq!(
        arbiter_group(&w.missing().start),
        Some(GroupId::new("arbiters"))
    );

    // With omnian limited instead, the arbiter waits, though hex is open.
    w.limits.clear();
    w.limits.insert(
        Account {
            runtime: "omnian".into(),
            machine: MachineId::new(LOCAL),
            name: None,
        },
        Limit {
            resets_ms: AT_1740,
            opens_ms: AT_1740 + MINUTE,
        },
    );
    assert_eq!(arbiter_group(&w.missing().start), None);
}

#[test]
fn a_limit_recorded_after_the_reset_was_made_stays() {
    let mut w = world_at(&limited());
    w.apply_at(
        AT_1740 + 2 * MINUTE,
        &errored("refiner-1", Some(AT_1740 + 30 * MINUTE)),
    );
    w.apply_at(
        AT_1740 + 2 * MINUTE,
        &Event::LimitReset {
            account: hex_on(LOCAL),
            opens_ms: AT_1740 + MINUTE,
        },
    );
    assert_eq!(w.limits[&hex_on(LOCAL)].opens_ms, AT_1740 + 31 * MINUTE);
}

#[test]
fn the_account_of_a_start_is_where_its_launch_runs() {
    let mut w = world_at(&limited());
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("ankh@mac/1"),
        project: ProjectId::new("ankh"),
        machine: MachineId::new("mac"),
        path: "/Users/vimes/ankh".into(),
        kind: Default::default(),
    });
    let one = issue("ankh", "1");
    let watch = GroupId::new("watch");
    let mac = FolderId::new("ankh@mac/1");
    for (role, folder) in [
        (Role::Author, Some(&mac)),
        (Role::Author, None),
        (Role::Reviewer, None),
        (Role::Arbiter, None),
    ] {
        let effect = Effect::StartAgent {
            group: watch.clone(),
            role,
            issue: one.clone(),
            folder: folder.cloned(),
        };
        let launch = w.launch(&watch, role, &one, folder).expect("a launch");
        assert_eq!(
            w.account_of_start(&effect),
            Some(Account {
                runtime: launch.brief.runtime.clone().expect("a runtime"),
                machine: launch.machine.clone(),
                name: None,
            }),
            "{role:?} in {folder:?}"
        );
    }
    assert_eq!(
        w.account_of_start(&Effect::StartAgent {
            group: watch.clone(),
            role: Role::Author,
            issue: one.clone(),
            folder: Some(mac),
        }),
        Some(Account {
            runtime: "hex".into(),
            machine: MachineId::new("mac"),
            name: None,
        })
    );
    // A round told to a running reviewer starts nothing.
    w.apply(&started(
        "reviewer-1",
        "watch",
        Role::Reviewer,
        one.clone(),
        "hex",
        LOCAL,
    ));
    assert_eq!(
        w.account_of_start(&Effect::StartReview {
            issue: one,
            round: 1
        }),
        None
    );
}

#[test]
fn status_lists_each_active_limit_in_its_accounts_line() {
    let mut w = world_at(&limited());
    // The daemon's clock at 16:45 UTC, the day of the limit.
    w.clock.now_ms = AT_1640 + 5 * MINUTE;
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(text.starts_with("Projects"), "{text}");
    assert!(
        text.contains("Accounts\n  hex local: held until 17:40\nDecisions"),
        "{text}"
    );
    w.limits.insert(
        Account {
            runtime: "omnian".into(),
            machine: MachineId::new("mac"),
            name: None,
        },
        Limit {
            resets_ms: AT_1640 + 80 * MINUTE,
            opens_ms: AT_1640 + 81 * MINUTE,
        },
    );
    assert_eq!(
        crate::text::accounts(&w).as_deref(),
        Some("Accounts\n  hex local: held until 17:40\n  omnian mac: held until 18:00\n")
    );
    let view = crate::view::View::new(&w, &BTreeMap::new());
    assert_eq!(
        view.accounts.limits,
        [
            crate::view::Limit {
                runtime: "hex".into(),
                machine: MachineId::new(LOCAL),
                account: None,
                resets_ms: AT_1740,
                opens_ms: AT_1740 + MINUTE,
            },
            crate::view::Limit {
                runtime: "omnian".into(),
                machine: MachineId::new("mac"),
                account: None,
                resets_ms: AT_1640 + 80 * MINUTE,
                opens_ms: AT_1640 + 81 * MINUTE,
            },
        ]
    );
    w.limits.clear();
    assert_eq!(crate::text::accounts(&w), None);
    assert!(!crate::text::text(&w, &BTreeMap::new()).contains("Accounts"));
}

#[test]
fn a_restart_or_a_replay_during_a_limit_holds_the_same_limits() {
    // Live, one event at a time, as a host applies them.
    let events = limited();
    let mut live = World::default();
    let mut snapshot = Snapshot::of(&live);
    for (at, e) in &events {
        live.apply_at(*at, e);
    }
    let key = ObjectKey::Limit(hex_on(LOCAL));
    let changes = snapshot.diff(&live);
    assert_eq!(
        changes.put.get(&key),
        Some(&Object::Limit(live.limits[&hex_on(LOCAL)])),
        "the batch puts the limit"
    );

    // A replay of the log and a world started from the store's objects hold
    // the same limits, the time it opens included.
    assert_eq!(world_at(&events).limits, live.limits);
    let restarted = World::from_loaded(live.objects(), BTreeMap::new());
    assert_eq!(restarted.limits, live.limits);
    assert!(restarted.waits_for_limit(&Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: issue("ankh", "1"),
        folder: None,
    }));

    // Its end is logged, removed from the store, and replayed alike.
    let end = live.limit_events(AT_1740 + MINUTE);
    live.apply_at(AT_1740 + MINUTE, &end[0]);
    let changes = snapshot.diff(&live);
    assert!(changes.removed.contains(&key), "{changes:?}");
    let mut all = events.clone();
    all.push((AT_1740 + MINUTE, end[0].clone()));
    assert!(world_at(&all).limits.is_empty());
}

#[test]
fn the_daemon_is_called_when_the_account_opens() {
    let mut host = crate::Host::new(world_at(&limited()), Vec::new());
    let flushed = host.flush(AT_1640 + MINUTE).expect("flush");
    assert_eq!(flushed.next_ms, Some(AT_1740 + MINUTE));
    // At the opening the limit's end is logged, and nothing more is due.
    let flushed = host.flush(AT_1740 + MINUTE).expect("flush");
    assert!(host.world().limits.is_empty());
    assert!(
        flushed
            .batch
            .events
            .iter()
            .any(|(_, e)| matches!(e, Event::LimitReset { .. })),
        "{:?}",
        flushed.batch.events
    );
    assert_eq!(flushed.next_ms, None);
}

#[test]
fn a_start_on_the_builds_default_runtime_waits_on_that_runtimes_limit() {
    let mut w = world_at(&limited());
    w.catalog.insert(
        "runtime".into(),
        crate::settings::Choice {
            key: "runtime".into(),
            allowed: vec!["hex".into()],
            default: Some("hex".into()),
            takes: BTreeMap::new(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    );
    // A group from an older log, which names no agents.
    w.apply(&Event::GroupCreated {
        group: GroupId::new("old"),
        name: "The old watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: Some(0),
        investigate_every: None,
        does: None,
        agents: BTreeMap::new(),
    });
    assert!(w.waits_for_limit(&Effect::StartAgent {
        group: GroupId::new("old"),
        role: Role::Refiner,
        issue: issue("ankh", "1"),
        folder: None,
    }));
}

use crate::objects::{Object, ObjectKey};
