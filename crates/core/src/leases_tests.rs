use crate::claims::Claims;
use crate::command::{Command, Request};
use crate::event::Event;
use crate::host::Host;
use crate::ids::{AgentId, GroupId, MachineId, ProjectId};
use crate::model::{ClientLease, LEASE_MOST_MS, LeaseHolder, Role};
use crate::reply::{Reply, news};
use crate::sender::{Peer, Sender};
use crate::stream::Stream;
use crate::world::World;

const T0: u64 = 1_764_770_000_000;
const TERM: u64 = 180_000;

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn holder(machine: &str, pid: u32) -> LeaseHolder {
    LeaseHolder {
        machine: MachineId::new(machine),
        pid,
    }
}

/// Projects ankh and quirm, with author-1 started on ankh, and the clock at
/// `T0`.
fn world() -> World {
    let mut events = Vec::new();
    for project in ["ankh", "quirm"] {
        events.push(Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{project}"),
            code_host: None,
            repo: None,
        });
    }
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: None,
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let mut w = World::replay(&events).0;
    w.clock.now_ms = T0;
    w
}

fn take(machine: &str, pid: u32, for_ms: u64) -> Command {
    Command::TakeLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        holder: holder(machine, pid),
        for_ms,
    }
}

fn renew(epoch: u64, for_ms: u64) -> Command {
    Command::RenewLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        epoch,
        for_ms,
    }
}

fn give(epoch: u64) -> Command {
    Command::GiveLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        epoch,
    }
}

/// What `command` from a person answers on `host` at `now_ms`.
fn send(host: &mut Host, now_ms: u64, command: &Command) -> Reply {
    host.lease_command(now_ms, None, command)
        .expect("a lease command")
        .expect("answered")
}

/// The one lease `reply` carries.
fn the_lease(reply: Reply) -> ClientLease {
    match reply {
        Reply::Leases { mut leases } if leases.len() == 1 => leases.remove(0),
        other => panic!("{other:?}"),
    }
}

fn refusal(reply: Reply) -> String {
    match reply {
        Reply::Refused { why } => why,
        other => panic!("{other:?}"),
    }
}

/// The events `host` logged in the batch its flush at `now_ms` hands out,
/// with when it is next called.
fn flushed(host: &mut Host, now_ms: u64) -> (Vec<Event>, Option<u64>) {
    let f = host.flush(now_ms).expect("flushed");
    (
        f.batch.events.into_iter().map(|(_, e)| e).collect(),
        f.next_ms,
    )
}

fn lapsed(events: &[Event]) -> Vec<&ClientLease> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::LeaseLapsed { lease } => Some(lease),
            _ => None,
        })
        .collect()
}

#[test]
fn a_free_lease_is_taken_at_epoch_one_and_its_holder_takes_it_again_at_the_same_epoch() {
    let mut host = Host::new(world(), Vec::new());
    let first = the_lease(send(&mut host, T0, &take("morpork", 4242, TERM)));
    assert_eq!(
        first,
        ClientLease {
            project: ankh(),
            kind: "drive".into(),
            key: "morpork".into(),
            holder: Some(holder("morpork", 4242)),
            epoch: 1,
            until_ms: T0 + TERM,
        }
    );
    let (events, next) = flushed(&mut host, T0);
    assert_eq!(
        events,
        vec![Event::LeaseTaken {
            lease: first.clone()
        }]
    );
    assert_eq!(next, Some(T0 + TERM));
    // The same process takes it again a minute on: the same epoch, a new
    // term, and no event.
    let again = the_lease(send(&mut host, T0 + 60_000, &take("morpork", 4242, TERM)));
    assert_eq!(again.epoch, 1);
    assert_eq!(again.until_ms, T0 + 60_000 + TERM);
    let (events, next) = flushed(&mut host, T0 + 60_000);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(next, Some(T0 + 60_000 + TERM));
    // `leases` answers it from memory, with the term the take gave.
    assert_eq!(
        send(&mut host, T0 + 61_000, &Command::Leases { project: ankh() }),
        Reply::Leases {
            leases: vec![again]
        }
    );
}

#[test]
fn a_take_of_a_held_lease_is_refused_naming_its_holder_and_term() {
    let mut host = Host::new(world(), Vec::new());
    send(&mut host, T0, &take("morpork", 4242, TERM));
    // Another machine, and another process on the same machine, are refused.
    for (machine, pid) in [("pseudopolis", 4242), ("morpork", 4243)] {
        let why = refusal(send(&mut host, T0 + 1_000, &take(machine, pid, TERM)));
        assert_eq!(
            why,
            "the lease drive/morpork of ankh is held by morpork pid 4242 until 1764770180000"
        );
    }
    // A lease with no key goes by its kind alone, and is a lease of its own.
    let hub = Command::TakeLease {
        project: ankh(),
        kind: "hub".into(),
        key: String::new(),
        holder: holder("pseudopolis", 7),
        for_ms: TERM,
    };
    assert_eq!(the_lease(send(&mut host, T0 + 2_000, &hub)).epoch, 1);
    let Command::TakeLease { key, .. } = &hub else {
        unreachable!()
    };
    assert!(key.is_empty());
    let why = refusal(send(&mut host, T0 + 3_000, &{
        let mut other = hub.clone();
        if let Command::TakeLease { holder: h, .. } = &mut other {
            *h = holder("morpork", 1);
        }
        other
    }));
    assert!(
        why.starts_with("the lease hub of ankh is held by pseudopolis pid 7"),
        "{why}"
    );
}

#[test]
fn a_lease_not_renewed_lapses_once_and_the_next_holder_gets_the_next_epoch() {
    let mut host = Host::new(world(), Vec::new());
    send(&mut host, T0, &take("morpork", 4242, TERM));
    flushed(&mut host, T0);
    // A renewal within its term moves the lapse on, and writes nothing.
    let renewed = the_lease(send(&mut host, T0 + 120_000, &renew(1, TERM)));
    assert_eq!(renewed.until_ms, T0 + 120_000 + TERM);
    let f = host.flush(T0 + 120_000).expect("flushed");
    assert!(f.batch.events.is_empty(), "{:?}", f.batch.events);
    assert!(
        !f.batch.changes.put.contains_key(&crate::ObjectKey::Lease(
            ankh(),
            "drive".into(),
            "morpork".into()
        )),
        "a renewal writes no row"
    );
    assert_eq!(f.next_ms, Some(T0 + 120_000 + TERM));
    // Its old term passes with nothing lapsed.
    let (events, _) = flushed(&mut host, T0 + TERM);
    assert!(lapsed(&events).is_empty(), "{events:?}");
    // The new one passes, and the lease lapses once, with no holder.
    let at = T0 + 120_000 + TERM;
    let (events, next) = flushed(&mut host, at);
    assert_eq!(
        lapsed(&events),
        vec![&ClientLease {
            holder: None,
            until_ms: at,
            ..renewed.clone()
        }]
    );
    assert_eq!(next, None);
    let (events, _) = flushed(&mut host, at + 1);
    assert!(lapsed(&events).is_empty(), "{events:?}");
    assert_eq!(
        send(&mut host, at + 1, &Command::Leases { project: ankh() }),
        Reply::Leases { leases: vec![] }
    );
    // Its holder may not renew it: it takes it again, as a new holder.
    let why = refusal(send(&mut host, at + 2, &renew(1, TERM)));
    assert!(why.contains("take it again"), "{why}");
    let second = the_lease(send(&mut host, at + 3, &take("pseudopolis", 9, TERM)));
    assert_eq!(second.epoch, 2);
    // A give frees it, and the next take, by the holder that gave it, is
    // epoch 3: no epoch is used twice.
    assert_eq!(
        send(&mut host, at + 4, &give(2)),
        Reply::Done {
            text: "the lease drive/morpork of ankh is given".into()
        }
    );
    let (events, _) = flushed(&mut host, at + 4);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::LeaseGiven { lease } if lease.holder.is_none() && lease.epoch == 2
                && lease.until_ms == at + 4
        )),
        "{events:?}"
    );
    assert_eq!(
        send(&mut host, at + 5, &give(2)),
        Reply::Done {
            text: "the lease drive/morpork of ankh is given already".into()
        }
    );
    let third = the_lease(send(&mut host, at + 6, &take("pseudopolis", 9, TERM)));
    assert_eq!(third.epoch, 3);
}

#[test]
fn a_take_after_a_term_passed_hears_the_lapse_first() {
    let mut host = Host::new(world(), Vec::new());
    send(&mut host, T0, &take("morpork", 4242, TERM));
    flushed(&mut host, T0);
    // Another machine takes it the moment its term passes, before the lease
    // loop is called: the lapse is logged before the take.
    let lease = the_lease(send(&mut host, T0 + TERM, &take("pseudopolis", 9, TERM)));
    assert_eq!(lease.epoch, 2);
    let (events, _) = flushed(&mut host, T0 + TERM);
    assert!(
        matches!(
            &events[..],
            [Event::LeaseLapsed { lease: gone }, Event::LeaseTaken { lease: taken }]
                if gone.epoch == 1 && gone.holder.is_none() && taken.epoch == 2
        ),
        "{events:?}"
    );
}

#[test]
fn a_renewal_or_a_give_at_a_stale_epoch_is_refused() {
    let mut host = Host::new(world(), Vec::new());
    send(&mut host, T0, &take("morpork", 4242, TERM));
    send(&mut host, T0 + 1, &give(1));
    send(&mut host, T0 + 2, &take("pseudopolis", 9, TERM));
    flushed(&mut host, T0 + 2);
    // The first holder, which lost the lease, names epoch 1.
    for command in [renew(1, TERM), give(1)] {
        assert_eq!(
            refusal(send(&mut host, T0 + 3, &command)),
            "the lease drive/morpork of ankh is at epoch 2, not 1"
        );
    }
    let (events, _) = flushed(&mut host, T0 + 3);
    assert!(events.is_empty(), "{events:?}");
    // The lease is still the second holder's, until its own term.
    let held = send(&mut host, T0 + 4, &Command::Leases { project: ankh() });
    assert_eq!(the_lease(held).until_ms, T0 + 2 + TERM);
}

#[test]
fn an_agent_is_refused_bad_names_and_terms_are_refused_and_anyone_may_read() {
    let mut w = world();
    let agent = AgentId::new("author-1");
    for command in [take("morpork", 1, TERM), renew(1, TERM), give(1)] {
        let why = w.check(Some(&agent), &command).expect_err("refused");
        assert!(why.contains("author-1 is an agent"), "{why}");
    }
    let unproven = Sender {
        by: None,
        proof: None,
        peer: Peer::NONE,
    };
    assert!(w.admit(&unproven, &take("morpork", 1, TERM)).is_err());
    let read = Command::Leases { project: ankh() };
    assert!(!read.changes());
    assert_eq!(w.admit(&unproven, &read), Ok(()));
    assert_eq!(w.check(Some(&agent), &read), Ok(None));

    let named = |kind: &str, key: &str| Command::TakeLease {
        project: ankh(),
        kind: kind.into(),
        key: key.into(),
        holder: holder("morpork", 1),
        for_ms: TERM,
    };
    for (command, part) in [
        (named("", "x"), "names its kind"),
        (named("drive me", ""), "' '"),
        (named("drive", "morpork#1"), "'#'"),
        (named(&"d".repeat(101), ""), "at most 100"),
        (named("drive", &"k".repeat(101)), "at most 100"),
        (take("morpork", 1, LEASE_MOST_MS + 1), "at most 300000 ms"),
        (take("morpork", 1, 0), "more than 0 ms"),
        (take("", 1, TERM), "names its machine"),
        (take(&"m".repeat(101), 1, TERM), "at most 100"),
        (take("morpork 2", 1, TERM), "' '"),
        (
            Command::TakeLease {
                project: ProjectId::new("klatch"),
                kind: "drive".into(),
                key: String::new(),
                holder: holder("morpork", 1),
                for_ms: TERM,
            },
            "there is no project klatch",
        ),
    ] {
        let why = w.check(None, &command).expect_err("refused");
        assert!(why.contains(part), "{part}: {why}");
    }
    // The longest kind and key, with every character they may take, and
    // the longest term, are kept.
    let kind = "Az09._/@:-".repeat(10);
    let event = w
        .check(None, &{
            let mut c = named(&kind, &kind);
            if let Command::TakeLease { for_ms, .. } = &mut c {
                *for_ms = LEASE_MOST_MS;
            }
            c
        })
        .expect("taken");
    assert!(matches!(event, Some(Event::LeaseTaken { .. })), "{event:?}");
    w.apply(&event.expect("an event"));
    assert_eq!(w.client_leases.len(), 1);
}

fn claims(daemon: &str, mine: bool, holder: &str) -> Claims {
    Claims {
        daemon: daemon.into(),
        projects: if mine { [ankh()].into() } else { [].into() },
        others: if mine {
            Default::default()
        } else {
            [(Stream::Project(ankh()), holder.to_string())].into()
        },
        ..Claims::default()
    }
}

#[test]
fn a_daemon_that_takes_a_projects_claim_over_gives_its_held_leases_a_whole_term() {
    // Daemon a keeps ankh's leases; morpork takes one at T0.
    let mut a = Host::new(world(), Vec::new());
    a.set_claims(Some(claims("vimes", true, "")));
    send(&mut a, T0, &take("morpork", 4242, TERM));
    let (taken, _) = flushed(&mut a, T0);
    // Daemon b follows it, and refuses the lease's commands, naming a.
    let mut b = Host::new(world(), Vec::new());
    b.set_claims(Some(claims("carrot", false, "vimes")));
    for e in &taken {
        b.follow(T0, e).expect("followed");
    }
    for command in [
        take("pseudopolis", 9, TERM),
        renew(1, TERM),
        Command::Leases { project: ankh() },
    ] {
        let why = refusal(send(&mut b, T0 + 1_000, &command));
        assert!(why.contains("kept by vimes"), "{why}");
    }
    // b lapses nothing it does not keep.
    let (events, next) = flushed(&mut b, T0 + TERM);
    assert!(lapsed(&events).is_empty(), "{events:?}");
    assert_eq!(next, None);
    // morpork renews with a every two minutes, in memory alone.
    for m in [2, 4, 6, 8] {
        let at = T0 + m * 60_000;
        send(&mut a, at, &renew(1, TERM));
        let (events, _) = flushed(&mut a, at);
        assert!(events.is_empty(), "{events:?}");
    }
    // At T0 + 10 min the claim moves to b. The record's term passed seven
    // minutes ago, but b lapses nothing: it gives the lease a whole term.
    let at = T0 + 10 * 60_000;
    b.set_claims(Some(claims("carrot", true, "")));
    let why = refusal(send(&mut b, at, &take("pseudopolis", 9, TERM)));
    assert_eq!(
        why,
        format!(
            "the lease drive/morpork of ankh is held by morpork pid 4242 until {}",
            at + LEASE_MOST_MS
        )
    );
    let (events, next) = flushed(&mut b, at);
    assert!(lapsed(&events).is_empty(), "{events:?}");
    assert_eq!(next, Some(at + LEASE_MOST_MS));
    assert_eq!(
        the_lease(send(&mut b, at + 1_000, &renew(1, TERM))).until_ms,
        at + 1_000 + TERM
    );
    // A daemon that loads the world does the same.
    let loaded = World::from_loaded(b.world().objects(), Default::default());
    assert_eq!(loaded.client_leases, b.world().client_leases);
    let mut c = Host::new(loaded, Vec::new());
    let later = at + 20 * 60_000;
    let (events, next) = flushed(&mut c, later);
    assert!(lapsed(&events).is_empty(), "{events:?}");
    assert_eq!(next, Some(later + LEASE_MOST_MS));
    // And then lapses it, once its whole term passes unrenewed.
    let (events, _) = flushed(&mut c, later + LEASE_MOST_MS);
    assert_eq!(lapsed(&events).len(), 1, "{events:?}");
}

#[test]
fn the_wire_forms_are_the_contracts() {
    for line in [
        r#"{"by":null,"command":{"command":"take_lease","project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"for_ms":180000}}"#,
        r#"{"by":null,"command":{"command":"renew_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1,"for_ms":180000}}"#,
        r#"{"by":null,"command":{"command":"give_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1}}"#,
        r#"{"by":null,"command":{"command":"leases","project":"ankh"}}"#,
    ] {
        let request: Request = serde_json::from_str(line).expect(line);
        assert_eq!(serde_json::to_string(&request).expect("json"), line);
    }
    let taken = ClientLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        holder: Some(holder("morpork", 4242)),
        epoch: 1,
        until_ms: 1_764_770_180_000,
    };
    let line = r#"{"reply":"leases","leases":[{"project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"epoch":1,"until_ms":1764770180000}]}"#;
    let reply = Reply::Leases {
        leases: vec![taken.clone()],
    };
    assert_eq!(serde_json::to_string(&reply).expect("json"), line);
    assert_eq!(serde_json::from_str::<Reply>(line).expect("a reply"), reply);
    assert_eq!(
        news(&Event::LeaseTaken {
            lease: taken.clone()
        }),
        Some(reply)
    );
    // A watcher hears a give or a lapse as the lease with no holder.
    let gone = ClientLease {
        holder: None,
        ..taken
    };
    for event in [
        Event::LeaseGiven {
            lease: gone.clone(),
        },
        Event::LeaseLapsed {
            lease: gone.clone(),
        },
    ] {
        assert_eq!(
            serde_json::to_string(&news(&event).expect("news")).expect("json"),
            r#"{"reply":"leases","leases":[{"project":"ankh","kind":"drive","key":"morpork","holder":null,"epoch":1,"until_ms":1764770180000}]}"#
        );
    }
    // A key left out is none.
    let keyless: Command =
        serde_json::from_str(r#"{"command":"leases","project":"ankh"}"#).expect("a command");
    assert_eq!(keyless, Command::Leases { project: ankh() });
}

#[test]
fn a_project_being_removed_takes_no_lease() {
    let mut w = world();
    for name in ["omit", "dawids-macbook-pro-2"] {
        assert!(w.take_lease(None, &take(name, 1, TERM)).is_ok(), "{name}");
    }
    // The configuration drops it while an issue's work there finishes.
    w.projects.get_mut(&ankh()).expect("ankh").leaving = true;
    let why = w
        .take_lease(None, &take("morpork", 1, TERM))
        .expect_err("refused");
    assert!(why.contains("ankh is being removed"), "{why}");
}
