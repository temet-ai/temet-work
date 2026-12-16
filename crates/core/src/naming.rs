//! The name of the machine older objects call `local`: what a world holds on
//! `local` becomes the named machine's, as an event applies and at each load.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::MachineId;
use crate::model::{Account, Agent, Issue};
use crate::world::{LOCAL, World};

/// `local` and the name it is given.
pub(crate) struct Naming<'a>(pub &'a MachineId);

impl Naming<'_> {
    pub(crate) fn id(&self, machine: &mut MachineId) {
        if machine.0 == LOCAL {
            machine.clone_from(self.0);
        }
    }

    fn account(&self, account: &mut Account) {
        self.id(&mut account.machine);
    }

    fn keys<K: Ord + Clone, V>(&self, map: &mut BTreeMap<K, V>, name: impl Fn(&Self, &mut K)) {
        let renamed: Vec<(K, K)> = map
            .keys()
            .filter_map(|k| {
                let mut to = k.clone();
                name(self, &mut to);
                (&to != k).then(|| (k.clone(), to))
            })
            .collect();
        for (from, to) in renamed {
            if let Some(v) = map.remove(&from) {
                map.entry(to).or_insert(v);
            }
        }
    }

    pub(crate) fn agent(&self, agent: &mut Agent) {
        self.id(&mut agent.machine);
    }

    pub(crate) fn issue(&self, issue: &mut Issue) {
        issue.tidy.name_local(self);
    }
}

impl World {
    /// Gives every object on `local` the machine's name, and every later load the same.
    /// A `machine` setting and a stage file's `on` keep the word, which each daemon
    /// reads as its own machine ([`World::on`]).
    pub(crate) fn name_local(&mut self, machine: &MachineId) {
        if machine.0 == LOCAL {
            return;
        }
        let n = Naming(machine);
        for f in self.folders.values_mut() {
            n.id(&mut f.machine);
            if let Some(r) = &mut f.removing {
                n.id(&mut r.machine);
            }
            if let Some(k) = &mut f.keeper {
                n.id(k);
            }
        }
        self.agents.values_mut().for_each(|a| n.agent(a));
        self.issues.values_mut().for_each(|i| n.issue(i));
        for ledger in self.tidy.values_mut() {
            ledger.name_local(&n);
        }
        for step in self.steps.values_mut() {
            n.id(&mut step.machine);
            if let Some(was) = &mut step.was {
                n.id(&mut was.machine);
            }
        }
        for lease in self.client_leases.values_mut() {
            if let Some(h) = &mut lease.holder {
                n.id(&mut h.machine);
            }
        }
        for feed in self.repository_feeds.values_mut() {
            n.keys(&mut feed.disk, |n, k| n.id(k));
        }
        for attempts in self.launches.values_mut() {
            attempts.iter_mut().for_each(|a| n.id(&mut a.machine));
        }
        for a in self.account_folders.values_mut() {
            n.id(&mut a.machine);
        }
        for m in self.legacy_slot_holders.values_mut() {
            n.id(m);
        }
        for case in self.cases.values_mut() {
            if let Some(m) = &mut case.slot {
                n.id(m);
            }
        }
        for e in self.schedule_runs.values_mut() {
            n.id(&mut e.slot.machine);
            e.target.name_local(&n);
        }
        for w in self.warm.values_mut() {
            if let Some(s) = &mut w.session {
                n.id(&mut s.spec.machine);
            }
        }
        for q in self.schedule_queues.values_mut() {
            for e in q.entries.values_mut() {
                if let Some(t) = &mut e.target {
                    t.name_local(&n);
                }
            }
        }
        n.keys(&mut self.slots, |n, k| n.id(k));
        n.keys(&mut self.disk_limits, |n, k| n.id(k));
        n.keys(&mut self.requests, |n, k| n.id(&mut k.machine));
        n.keys(&mut self.grants, |n, k| n.id(&mut k.machine));
        n.keys(&mut self.health, Naming::account);
        self.active_slots = std::mem::take(&mut self.active_slots)
            .into_iter()
            .map(|mut s| {
                n.id(&mut s.machine);
                s
            })
            .collect::<BTreeSet<_>>();
    }
}

impl crate::schedule_run::Target {
    fn name_local(&mut self, n: &Naming<'_>) {
        n.id(&mut self.machine);
        if let Some(a) = &mut self.account {
            n.account(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ids::{AgentId, FolderId, GroupId, IssueId, ProjectId};
    use crate::model::{FolderKind, Removal, Role};
    use crate::{Event, World};

    use super::*;

    fn made<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
        serde_json::from_value(value).unwrap_or_else(|e| panic!("{e}"))
    }

    /// A world with something on `local` in every stored object that names a machine,
    /// but for a setting and a stage file's `on`, which keep the word.
    fn older() -> World {
        let mut w = World::default();
        let local = MachineId::new(LOCAL);
        let (watch, twelve) = (ProjectId::new("watch"), IssueId::new("watch", "12"));
        let vimes = AgentId::new("author-1");
        for event in [
            Event::IssueSynced {
                labels: None,
                issue: twelve.clone(),
                title: "Light the lamp".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::FolderAdded {
                folder: FolderId::new("watch/1"),
                project: watch.clone(),
                machine: local.clone(),
                path: "/srv/watch/1".into(),
                kind: FolderKind::Main,
            },
            Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: vimes.clone(),
                group: GroupId::new("watch"),
                role: Role::Author,
                issue: Some(twelve.clone()),
                machine: local.clone(),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some("hex".into()),
                model: None,
                session_id: None,
            },
            Event::MachineSet {
                machine: local.clone(),
                limits: crate::machine::Limits {
                    sessions: Some(2),
                    disk_free_min: Some(9),
                    ..Default::default()
                },
            },
            Event::AccountSet {
                account: "night".into(),
                runtime: "hex".into(),
                machine: local.clone(),
                folder: "/home/vimes/.hex".into(),
            },
        ] {
            w.apply_at(1, &event);
        }
        let folder = w.folders.get_mut(&FolderId::new("watch/1")).expect("made");
        folder.removing = Some(Removal {
            machine: local.clone(),
            checkout: "/srv/watch".into(),
            path: "/srv/watch/1".into(),
        });
        let terminal = json!({"launch": "", "group": "watch", "issue": twelve, "agent": vimes,
            "started": 1, "runner": "clacks", "machine": LOCAL, "terminal": "t1",
            "closed": false, "ended": true});
        let branch = json!({"project": watch, "host": "fake", "repo": "ankh-morpork/watch",
            "issue": twelve, "run": 1, "machine": LOCAL, "checkout": "/srv/watch",
            "origin": "", "path": "/srv/watch/1", "name": "issue-12", "source": null,
            "local_done": false, "remote_done": false});
        let gone = json!({"Local": {"project": watch, "issue": twelve, "machine": LOCAL,
            "checkout": "/srv/watch", "run": 1}});
        w.issues.get_mut(&twelve).expect("synced").tidy =
            made(json!({"branches": [branch], "terminals": [terminal]}));
        w.tidy.insert(
            crate::Stream::Global,
            made(
                json!({"last": 1, "retired": [gone], "pending": {"id": 1, "project": null,
                "targets": [{"Terminal": terminal}]}}),
            ),
        );
        w.client_leases.insert(
            (watch.clone(), "lamp".into(), String::new()),
            made(json!({"project": watch, "kind": "lamp", "key": "",
                "holder": {"machine": LOCAL, "pid": 7}, "epoch": 1, "until_ms": 9})),
        );
        w.repository_feeds.insert(
            watch.clone(),
            made(json!({"serial": 0, "items": {}, "deliveries": [],
                "disk": {LOCAL: {"limit": 9, "at_ms": 1}}})),
        );
        w.legacy_slot_holders.insert(twelve.clone(), local.clone());
        w.cases.insert(
            (watch.clone(), "12".into()),
            made(
                json!({"project": watch, "key": "12", "side": "working", "state": "listed",
                "slot": LOCAL}),
            ),
        );
        let slot: crate::capacity::Slot = made(json!({"owner": "Global", "machine": LOCAL,
            "command": false, "job": "watch#12 author"}));
        w.requests.insert(slot.clone(), 1);
        w.grants.insert(slot.clone(), 1);
        w.active_slots.insert(slot.clone());
        let target = json!({"machine": LOCAL, "runner": "clacks", "plugins": [], "session": true,
            "account": {"runtime": "hex", "machine": LOCAL}});
        w.schedule_queues.insert(
            watch.clone(),
            made(
                json!({"serial": 1, "entries": {"bells": {"key": "", "next": null,
                "waiting": null, "active": {}, "starts": [], "missed": null, "problem": null,
                "target": target}}}),
            ),
        );
        w.schedule_runs.insert(
            (watch.clone(), 1),
            made(
                json!({"run": {"name": "bells", "id": 1, "input": {"due_ms": 1, "arrival": 1, "attempt": 0, "causes": []}, "work": {"action": {"run": "ring"}, "options": {}}},
                "target": target, "window": {"project": watch, "after": null, "through": null,
                "from_ms": 0, "since": null, "date": "", "repo": ""}, "slot": slot,
                "definition": "", "server": "", "id": "", "admitted_ms": 1, "started_ms": null,
                "ended_ms": null, "retry_reason": null, "attempt": 0, "phase": "Running",
                "checkout": "", "cwd": "", "scratch": "", "commit": null, "terminal": null,
                "secret": null, "result": null, "log": null, "verdict": null, "cleaned": false}),
            ),
        );
        w.health.insert(
            made(json!({"runtime": "hex", "machine": LOCAL})),
            made(
                json!({"failures": 1, "issues": [], "line": "", "retry_ms": null, "probe": null,
                "agent": null}),
            ),
        );
        w
    }

    #[test]
    fn every_object_on_local_takes_the_machines_name_once_and_at_each_load() {
        let on = |w: &World, name: &str| {
            let objects = w.objects().objects;
            let text = format!("{objects:?}");
            (
                text.matches(&format!("MachineId({name:?})")).count(),
                objects,
            )
        };
        let ankh = Event::LocalNamed {
            machine: MachineId::new("ankh"),
        };
        let mut w = older();
        let (was, stored) = on(&w, LOCAL);
        let kinds = [
            "Step(",
            "Launches(",
            "SlotRequest(",
            "SlotGrant(",
            "MachineSlots(",
        ];
        for kind in kinds {
            let held = stored.keys().any(|k| format!("{k:?}").starts_with(kind));
            assert!(held, "nothing of the kind {kind}");
        }
        w.apply(&ankh);
        let (left, named) = on(&w, LOCAL);
        assert_eq!(left, 0, "{named:?}");
        assert_eq!(on(&w, "ankh").0, was + 1, "and the name itself");
        assert!(w.active_slots.iter().all(|s| s.machine.0 == "ankh"));
        assert_eq!(w.disk_limits.keys().next(), Some(&MachineId::new("ankh")));

        let mut again = w.clone();
        again.apply(&Event::LocalNamed {
            machine: MachineId::new("quirm"),
        });
        assert_eq!(on(&again, "quirm").0, 0, "named once");

        let mut half = older();
        half.counters.local = Some(MachineId::new("ankh"));
        let loaded = World::from_loaded(half.objects(), Default::default());
        assert_eq!(on(&loaded, LOCAL).0, 0, "rows no daemon rewrote yet");
    }
}
