//! Daemons on machines with their own files: each applies its file through
//! `config::prepare`, as the daemon does, and the store's world is what all of them list.

use temet_work_core::Commands as _;

use std::path::Path;

use temet_work_core::model::Stage;

use super::*;

/// A machine of the test: its name and its file.
struct Machine(&'static str, String);

/// The file of a machine with `sessions`, and for each project how many authors work
/// there and a group of its own for it.
fn file(sessions: u64, projects: &[(&str, u64)]) -> String {
    let mut text = format!(
        "[[machine]]\nid = \"local\"\nsessions = {sessions}\n\n[[agent]]\nid = \"deep\"\n\
         runtime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n"
    );
    for (id, authors) in projects {
        text.push_str(&format!(
            "\n[[project]]\nid = \"{id}\"\nrepo = \"fake:ankh-morpork/{id}\"\n\
             path = \"/srv/{id}\"\nauthors = {authors}\n\n[[group]]\nid = \"{id}\"\n\
             projects = [\"{id}\"]\ndoes = [\"refine\", \"author\", \"review\"]\n\
             refining_at_once = 9\nagent = \"deep\"\n"
        ));
    }
    text
}

impl Daemon {
    /// The daemon of `machine` over `fake`, started as `temet-workd` starts it.
    fn on(fake: &Fake, Machine(name, file): &Machine) -> Self {
        let store: Arc<dyn Store> = Arc::new(fake.daemon(name));
        let loaded = block_on(store.load()).expect("a load");
        let after = loaded.after.clone();
        let mut world = World::from_loaded(loaded, Default::default());
        world.here = Some(MachineId::new(*name));
        let mut claimer = Claimer::new(Arc::clone(&store), clock);
        let claims = block_on(claimer.turn(&Wants::of(&world))).expect("claims");
        let stops = Stops::default();
        let mut host = Host::new(world, vec![Box::new(stops.clone())]);
        host.rows_left_in_store();
        host.set_claims(Some(claims.clone()));
        let mut shared = Shared::new(claimer, claims, after, host.world());
        let (claimer, _wants) = shared.take_claimer().expect("the claimer");
        if host.world().counters.local.is_none() {
            let machine = MachineId::new(*name);
            host.handle(NOW, Event::LocalNamed { machine })
                .expect("named");
        }
        let mut daemon = Self {
            store,
            host,
            shared,
            claimer,
            stops,
        };
        daemon.save(file);
        daemon
    }

    fn save(&mut self, file: &str) {
        let path = Path::new("config.toml");
        temet_work::config::prepare(self.host.world(), path, file)
            .expect("a machine file")
            .apply(&mut self.host, path, NOW)
            .expect("applied");
    }

    /// One pass of the loop: what others committed, the claims, what is due, a commit.
    fn pass(&mut self) {
        self.follow(Cursor::default());
        self.turn();
        self.host.advance(NOW).expect("advanced");
        self.commit().expect("a commit");
    }

    fn world(&self) -> &World {
        self.host.world()
    }

    fn claims_of(&self, project: &str) -> usize {
        let held = &self.shared.claims().issues;
        held.iter().filter(|i| i.project.0 == project).count()
    }
}

/// Passes of both daemons until nothing is left to tell.
fn settle(a: &mut Daemon, b: &mut Daemon) {
    for _ in 0..5 {
        a.pass();
        b.pass();
    }
    a.follow(Cursor::default());
}

fn events(fake: &Fake) -> Vec<Event> {
    let page = block_on(fake.events_after(Cursor::default(), Vec::new(), 10_000));
    let read = page.expect("a read").events;
    read.into_iter().map(|f| f.event).collect()
}

/// Fails unless the store's rows are what its events replay to.
fn assert_replays(fake: &Fake) {
    let found = block_on(store::history::verify(fake, Default::default())).expect("a replay");
    assert!(found.agrees(), "{:?}", found.differs);
}

fn synced(project: &str, n: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(project, n.to_string()),
        title: format!("Gaspode's lamp {n}"),
        milestone: None,
        depends_on: vec![],
        order: n,
        from_outside: false,
        closed: false,
    }
}

/// Each work folder as `id on MACHINE`, and each machine's session limit.
fn held(world: &World) -> (Vec<String>, Vec<(String, Option<usize>)>) {
    let folder = |f: &temet_work_core::model::Folder| format!("{} on {}", f.id, f.machine);
    (
        world.folders.values().map(folder).collect(),
        world
            .slots
            .iter()
            .map(|(m, l)| (m.0.clone(), l.sessions))
            .collect(),
    )
}

/// Fails naming each object the two daemons' worlds differ in.
fn assert_alike(a: &Daemon, b: &Daemon, case: &str) {
    let (a, b) = (comparable(a.world()).objects, comparable(b.world()).objects);
    let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
    for k in keys {
        assert_eq!(a.get(k), b.get(k), "{case}: {k:?}");
    }
}

/// Whichever machine starts first, and whichever starts again.
pub fn both_hold_what_either_file_lists_whichever_starts_first_or_again() {
    let ankh = || Machine("ankh", file(3, &[("watch", 2)]));
    let quirm = || Machine("quirm", file(5, &[("post", 1)]));
    for [first, second] in [[ankh(), quirm()], [quirm(), ankh()]] {
        let fake = Fake::default();
        let mut a = Daemon::on(&fake, &first);
        a.pass();
        let mut b = Daemon::on(&fake, &second);
        settle(&mut a, &mut b);
        for d in [&mut a, &mut b] {
            for e in [
                ("watch", 1),
                ("watch", 2),
                ("watch", 3),
                ("post", 1),
                ("post", 2),
            ] {
                d.host.handle(NOW, synced(e.0, e.1)).expect("synced");
            }
            d.commit().expect("kept");
        }
        settle(&mut a, &mut b);
        for again in [0, 1] {
            let case = format!("{} first, {again} again", first.0);
            for d in [&a, &b] {
                let projects: Vec<_> = d.world().projects.keys().map(|p| p.0.as_str()).collect();
                assert_eq!(projects, ["post", "watch"], "{case}");
                let (folders, slots) = held(d.world());
                assert_eq!(
                    folders,
                    ["post/1 on quirm", "watch/1 on ankh", "watch/2 on ankh"],
                    "{case}"
                );
                let limits = [("ankh", 3), ("quirm", 5)].map(|(m, n)| (m.to_string(), Some(n)));
                assert_eq!(slots, limits, "{case}");
                assert_eq!(d.world().groups.len(), 2, "{case}");
                let (mine, theirs) = if d.world().here().0 == "ankh" {
                    (3, 0)
                } else {
                    (0, 2)
                };
                assert_eq!(
                    (d.claims_of("watch"), d.claims_of("post")),
                    (mine, theirs),
                    "{case}: {:?}",
                    d.shared.claims()
                );
            }
            assert_alike(&a, &b, &case);
            let before = events(&fake).len();
            for _ in 0..10 {
                a.pass();
                b.pass();
            }
            let after = events(&fake);
            assert_eq!(after.len(), before, "{case}: {:?}", &after[before..]);
            if again == 0 {
                drop(a);
                a = Daemon::on(&fake, &first);
            } else {
                drop(b);
                b = Daemon::on(&fake, &second);
            }
            settle(&mut a, &mut b);
        }
        assert_replays(&fake);
        let gone = |e: &Event| {
            matches!(
                e,
                Event::ProjectRemoved { .. }
                    | Event::FolderRemoved { .. }
                    | Event::GroupRemoved { .. }
                    | Event::IssueHomed { .. }
            )
        };
        assert!(!events(&fake).iter().any(gone), "{:?}", events(&fake));
    }
}

/// A refined issue whose author waits for a work folder.
fn plan(project: &str, key: &str) -> temet_work_core::Command {
    temet_work_core::Command::Plan {
        issue: IssueId::new(project, key),
        plan: temet_work_core::model::Plan {
            checks: vec![temet_work_core::model::Check::new(
                "the lamp lights",
                "look",
            )],
            ..Default::default()
        },
    }
}

pub fn a_project_on_both_machines_is_shared_and_worked_where_it_is_claimed() {
    let fake = Fake::default();
    let starts = |n: u64, text: String| format!("[settings]\nstarts = {n}\n\n{text}");
    let ankh = Machine("ankh", starts(4, file(9, &[("watch", 2), ("rota", 1)])));
    let quirm = Machine("quirm", starts(2, file(9, &[("watch", 2), ("post", 1)])));
    let mut a = Daemon::on(&fake, &ankh);
    a.pass();
    let mut b = Daemon::on(&fake, &quirm);
    settle(&mut a, &mut b);
    for d in [&mut a, &mut b] {
        for (project, n) in [("watch", 4), ("post", 1), ("rota", 1)] {
            for k in 1..=n {
                d.host.handle(NOW, synced(project, k)).expect("synced");
            }
        }
        d.commit().expect("kept");
    }
    settle(&mut a, &mut b);
    for d in [&a, &b] {
        let set = d.world().settings.iter().find(|(k, _)| k.2 == "starts");
        assert_eq!(
            set.expect("set").1.value.to_string(),
            "4",
            "ankh came first"
        );
    }
    let differs = |d: &Daemon| d.host.problems().get("machine file").cloned();
    assert_eq!(differs(&a), None);
    let why = differs(&b).expect("quirm's file differs");
    assert!(why.contains("setting starts at global"), "{why}");
    let claimed = |d: &Daemon| ["watch", "rota", "post"].map(|p| d.claims_of(p));
    assert_eq!((claimed(&a), claimed(&b)), ([2, 1, 0], [2, 0, 1]));
    let homes: Vec<_> = events(&fake)
        .into_iter()
        .filter(|e| matches!(e, Event::IssueHomed { .. }))
        .collect();
    assert_eq!(homes.len(), 4, "one home for each issue both can work");

    for d in [&mut a, &mut b] {
        let mine: Vec<IssueId> = d.shared.claims().issues.iter().cloned().collect();
        for i in mine {
            let stage = d.world().issues[&i].stage;
            assert_eq!(stage, Stage::Refining, "{i}");
            let agent = AgentId::new(format!("refiner-{}-{}", i.project, i.key));
            let mut started = refiner(&agent.0, &i.key);
            let here = d.world().here().clone();
            if let Event::AgentStarted {
                issue,
                machine,
                group,
                ..
            } = &mut started
            {
                *issue = Some(i.clone());
                *machine = here;
                *group = GroupId::new(&i.project.0);
            }
            d.host.handle(NOW, started).expect("started");
            for e in d
                .world()
                .events(Some(&agent), &plan(&i.project.0, &i.key))
                .expect("a plan")
            {
                d.host.handle(NOW, e).expect("planned");
            }
        }
        d.commit().expect("kept");
    }
    settle(&mut a, &mut b);
    assert_alike(&a, &b, "planned");
    for d in [&a, &b] {
        let w = d.world();
        for i in &d.shared.claims().issues {
            let f = w.issues[i].folder.as_ref().expect("an author's folder");
            assert_eq!(&w.folders[f].machine, w.here(), "{i}");
            let others = [&a, &b]
                .into_iter()
                .filter(|x| x.world().here() != w.here());
            let start = Effect::Prepare {
                issue: i.clone(),
                folder: f.clone(),
            };
            assert!(w.acts_on(&start));
            assert!(others.into_iter().all(|x| !x.world().acts_on(&start)));
        }
    }
    let (folders, _) = held(a.world());
    assert!(
        folders.contains(&"watch/1 on ankh".to_string()),
        "{folders:?}"
    );
    assert!(
        folders.contains(&"watch@quirm/1 on quirm".to_string()),
        "{folders:?}"
    );

    drop(a);
    fake.advance(store::LEASE_MS + 1);
    b.pass();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    b.pass();
    assert!(b.shared.claims().global);
    assert_eq!(
        claimed(&b),
        [2, 0, 1],
        "ankh's issues have their folders there, and rota has no checkout on quirm"
    );
    b.save(&file(9, &[("post", 1)]));
    b.pass();
    let mut a = Daemon::on(&fake, &ankh);
    settle(&mut b, &mut a);
    let w = a.world();
    assert!(w.projects.contains_key(&watch()));
    let left: Vec<_> = w.folders.values().filter(|f| f.leaving).collect();
    assert!(left.iter().all(|f| f.machine.0 == "quirm"), "{left:?}");
    assert_eq!(claimed(&b), [2, 0, 1], "kept while their folders are there");

    b.host.handle(NOW, synced("watch", 5)).expect("synced");
    let mut started = refiner("refiner-watch-5", "5");
    if let Event::AgentStarted {
        issue,
        machine,
        group,
        ..
    } = &mut started
    {
        *issue = Some(IssueId::new("watch", "5"));
        *machine = b.world().here().clone();
        *group = GroupId::new("watch");
    }
    b.host.handle(NOW, started).expect("started");
    let stream = Stream::Issue(IssueId::new("watch", "5"));
    assert!(
        !Wants::of(b.world()).others.contains(&stream),
        "an issue whose agent runs on the machine is kept"
    );
    b.host
        .handle(
            NOW,
            Event::AgentChanged {
                agent: AgentId::new("refiner-watch-5"),
                state: temet_work_core::model::AgentState::Ended,
                lost: false,
            },
        )
        .expect("ended");
    assert!(
        Wants::of(b.world()).others.contains(&stream),
        "and given back once the agent has ended"
    );
}

/// What a daemon kept before its machine had a name: folders, an agent, a limit and an
/// account on `local`.
pub fn an_older_store_goes_on_under_the_machines_name_and_is_written_once() {
    let fake = Fake::default();
    let mut lone = Host::new(World::default(), Vec::new());
    let root = temet_work::config::worktrees_of(lone.world());
    let mut older = setup();
    let local = MachineId::new("local");
    for n in 1..=2 {
        older.push(Event::FolderAdded {
            folder: FolderId::new(format!("watch/{n}")),
            project: watch(),
            machine: local.clone(),
            path: root.join(format!("watch/{n}")).to_string_lossy().into(),
            kind: temet_work_core::model::FolderKind::Worktree {
                checkout: "/srv/watch".into(),
            },
        });
    }
    older.push(Event::MachineSet {
        machine: local.clone(),
        limits: temet_work_core::machine::Limits::sessions(Some(3)),
    });
    for n in ["1", "2"] {
        let mut agent = refiner(&format!("refiner-{n}"), n);
        if let Event::AgentStarted { machine, .. } = &mut agent {
            *machine = local.clone();
        }
        older.push(agent);
    }
    for e in older {
        lone.handle(NOW, e).expect("an event");
    }
    let before = lone.world().clone();
    block_on(fake.commit(vec![lone.take_batch()])).expect("a commit");
    let began = events(&fake).len();
    let ankh = Machine("ankh", file(3, &[("watch", 2)]));
    let mut d = Daemon::on(&fake, &ankh);
    d.pass();
    d.pass();
    let written = events(&fake);
    assert!(
        !written[began..].iter().any(|e| matches!(
            e,
            Event::FolderAdded { .. }
                | Event::FolderRemoved { .. }
                | Event::FolderKept { .. }
                | Event::MachineSet { .. }
                | Event::ProjectAdded { .. }
                | Event::IssueHomed { .. }
        )),
        "{:?}",
        &written[began..]
    );
    let same = |w: &World| {
        let ids = |w: &World| -> Vec<_> { w.folders.keys().cloned().collect() };
        assert_eq!(ids(w), ids(&before));
        assert_eq!(
            w.issues.keys().collect::<Vec<_>>(),
            before.issues.keys().collect::<Vec<_>>()
        );
        assert_eq!(w.agents.len(), 2);
        assert!(w.folders.values().all(|f| f.machine.0 == "ankh"));
        assert!(w.agents.values().all(|a| a.machine.0 == "ankh"));
        assert_eq!(w.slots.len(), 1);
    };
    same(d.world());
    drop(d);
    let mut d = Daemon::on(&fake, &ankh);
    d.pass();
    same(d.world());
    let again = events(&fake);
    assert_eq!(again.len(), written.len(), "{:?}", &again[written.len()..]);
    assert_replays(&fake);
}

pub fn a_lone_daemon_records_no_home_and_keeps_its_checkout_over_ssh() {
    let fake = Fake::default();
    let ssh = "\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/Users/vimes/watch\"\n";
    let text = file(9, &[("watch", 1)]).replace("\n[[group]]", &format!("{ssh}\n[[group]]"));
    let mut d = Daemon::on(&fake, &Machine("ankh", text));
    for n in 1..=3 {
        d.host.handle(NOW, synced("watch", n)).expect("synced");
    }
    d.pass();
    d.pass();
    let w = d.world();
    assert_eq!(d.claims_of("watch"), 3);
    assert_eq!(
        held(w).0,
        ["watch/1 on ankh", "watch@mac/1 on mac"],
        "the checkout over SSH keeps its id"
    );
    assert!(w.disk_machines().contains(&MachineId::new("mac")));
    let told = |e: &Event| matches!(e, Event::IssueHomed { .. } | Event::FolderKept { .. });
    assert!(!events(&fake).iter().any(told));

    let mut quirm = Daemon::on(&fake, &Machine("quirm", file(9, &[("post", 1)])));
    settle(&mut d, &mut quirm);
    let mac = MachineId::new("mac");
    for (daemon, name) in [(&d, "ankh"), (&quirm, "quirm")] {
        let sent = temet_work_core::follow::Snapshot::of(&daemon.host.view(), 1);
        let machine = sent.view().own_machine;
        assert_eq!(machine, Some(MachineId::new(name)), "a client knows whose");
    }
    assert!(d.world().reaches(&mac) && !quirm.world().reaches(&mac));
    assert!(!quirm.world().disk_machines().contains(&mac));
    assert!(!d.world().reaches(&MachineId::new("quirm")));
}
