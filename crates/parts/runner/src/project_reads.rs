use super::{Answer, FolderKind, Held, MachineId, Program, ProjectId, Role, Runners, Scope, World};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use temet_work_world::project_reads::{Document, Documents, History, LocalDocuments};

mod checkout;

#[derive(Serialize, Deserialize)]
enum Probe {
    Files {
        root: PathBuf,
        path: Option<String>,
    },
    Sessions {
        machine: String,
        checkouts: Vec<PathBuf>,
        roots: BTreeSet<PathBuf>,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct Files {
    paths: Vec<String>,
    content: Option<String>,
    errors: Vec<String>,
}

#[derive(Serialize, Deserialize)]
enum Output {
    Files(Files),
    Sessions(History),
}

const MAX_REPLY: usize = 2 * 1024 * 1024;

pub fn helper(
    input: &str,
    history: impl FnOnce(&str, &BTreeSet<PathBuf>) -> Result<History, String>,
) -> Result<String, String> {
    let request = serde_json::from_str(input).map_err(|_| "invalid project read")?;
    let result = match request {
        Probe::Files { root, path } => {
            checkout::documents(&root, path.as_deref()).map(Output::Files)
        }
        Probe::Sessions {
            machine,
            checkouts,
            mut roots,
        } => {
            let errors = checkout::roots(&checkouts, &mut roots);
            history(&machine, &roots).map(|mut h| {
                h.errors.extend(errors);
                Output::Sessions(h)
            })
        }
    };
    let mut json = serde_json::to_string(&result).map_err(|e| e.to_string())?;
    if json.len() > MAX_REPLY {
        json = serde_json::json!({"Err":"project read exceeded 2 MiB"}).to_string();
    }
    Ok(json)
}

#[derive(Default)]
struct Folders {
    checkouts: BTreeSet<PathBuf>,
    roots: BTreeSet<PathBuf>,
}

fn folders(world: &World, project: &ProjectId) -> BTreeMap<MachineId, Folders> {
    let mut all = BTreeMap::<MachineId, Folders>::new();
    for f in world.folders.values().filter(|f| {
        &f.project == project
            && !f.leaving
            && f.removing.is_none()
            && world.accepts(&f.machine, project)
    }) {
        let places = all.entry(f.machine.clone()).or_default();
        let checkout = match &f.kind {
            FolderKind::Worktree { checkout } => checkout,
            FolderKind::Main | FolderKind::Clone => &f.path,
        };
        if !checkout.is_empty() {
            places.checkouts.insert(checkout.into());
            places.roots.insert(checkout.into());
        }
        for path in [&f.path[..], f.work_path()] {
            if !path.is_empty() {
                places.roots.insert(path.into());
            }
        }
    }
    for agent in world.agents.values() {
        if agent.folder.is_none()
            && agent
                .issue
                .as_ref()
                .is_some_and(|id| &id.project == project)
            && world.machine_listed(&agent.machine)
            && world.accepts(&agent.machine, project)
            && let Some(path) = world.readers_folder(project, &agent.machine)
        {
            all.entry(agent.machine.clone())
                .or_default()
                .roots
                .insert(path);
        }
    }
    for (machine, places) in &mut all {
        if let Some(path) = world.readers_folder(project, machine) {
            places.roots.insert(path);
        }
    }
    let reach = world.reached();
    all.retain(|machine, _| reach.host(machine).is_ok());
    all
}

fn checkouts(world: &World, project: &ProjectId) -> BTreeMap<MachineId, PathBuf> {
    folders(world, project)
        .into_iter()
        .filter_map(|(machine, places)| {
            let path = world
                .checkout_on(project, &machine)
                .map(|c| PathBuf::from(c.path))
                .filter(|p| !p.as_os_str().is_empty())
                .or_else(|| places.checkouts.into_iter().next())?;
            Some((machine, path))
        })
        .collect()
}

fn probe(
    runner: &Held,
    target: Option<&str>,
    request: Probe,
    within: Duration,
) -> Result<Output, String> {
    let input = serde_json::to_string(&request).map_err(|e| e.to_string())?;
    if input.len() > 96 * 1024 {
        return Err("too many project paths".into());
    }
    let program = Program {
        argv: vec!["temet-work".into(), "project-read".into(), input],
        env: vec![],
    };
    let text = runner
        .exec_within(target, &program, within)
        .map_err(|_| "project helper failed or timed out")?;
    if text.len() > MAX_REPLY + 1 {
        return Err("oversized project reply".into());
    }
    serde_json::from_str::<Result<Output, String>>(&text)
        .map_err(|_| "invalid project helper reply")?
}

fn collect(
    runner: Held,
    reach: temet_work_world::here::Reach,
    jobs: BTreeMap<MachineId, Probe>,
    mut accept: impl FnMut(&MachineId, Output) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut pending: BTreeSet<_> = jobs.keys().cloned().collect();
    let total = jobs.len();
    let queue = Arc::new(Mutex::new(jobs.into_iter()));
    let (send, receive) = mpsc::channel();
    for _ in 0..total.min(4) {
        let (runner, queue, send) = (runner.clone(), queue.clone(), send.clone());
        let reach = reach.clone();
        std::thread::Builder::new()
            .spawn(move || {
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.as_secs() == 0 {
                        break;
                    }
                    let Some((machine, request)) = queue.lock().unwrap().next() else {
                        break;
                    };
                    let result = reach.host(&machine).and_then(|host| {
                        let within = left.min(Duration::from_secs(20));
                        probe(&runner, host.as_deref(), request, within)
                    });
                    if send.send((machine, result)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }
    drop(send);
    let mut errors = Vec::new();
    let mut successes = 0;
    while let Ok((machine, result)) =
        receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        pending.remove(&machine);
        match result.and_then(|out| accept(&machine, out)) {
            Ok(()) => successes += 1,
            Err(why) => errors.push(format!("{machine}: {why}")),
        }
    }
    errors.extend(
        pending
            .into_iter()
            .map(|m| format!("{m}: project read timed out")),
    );
    errors.sort();
    if successes == 0 && total != 0 {
        return Err(errors.join(", "));
    }
    Ok(errors)
}

impl Runners {
    fn project_runner(&self, world: &World, project: &ProjectId) -> Result<Held, String> {
        let index = self.pick(world, &Scope::Project(project.clone()), Role::Author)?;
        self.reader(index, "exec")
    }

    pub(super) fn documents(&self, world: &World, project: &ProjectId) -> Option<LocalDocuments> {
        let targets = checkouts(world, project);
        if targets.is_empty() {
            return None;
        }
        let runner = self.project_runner(world, project);
        let reach = world.reached();
        let project = project.clone();
        Some(Box::new(move || {
            let jobs = targets
                .into_iter()
                .map(|(m, root)| (m, Probe::Files { root, path: None }))
                .collect();
            let mut list = Documents {
                project,
                documents: vec![],
                errors: vec![],
            };
            let mut bytes = 0;
            let errors = collect(runner?, reach, jobs, |machine, out| {
                let Output::Files(files) = out else {
                    return Err("expected instruction list".into());
                };
                list.errors
                    .extend(files.errors.into_iter().map(|e| format!("{machine}: {e}")));
                for path in files.paths {
                    bytes += path.len() + machine.0.len() + 32;
                    if bytes > 512 * 1024 {
                        list.errors
                            .push(format!("{machine}: document list truncated"));
                        break;
                    }
                    list.documents.push(Document {
                        path,
                        machine: Some(machine.clone()),
                    });
                }
                Ok(())
            })?;
            list.errors.extend(errors);
            Ok(list)
        }))
    }

    pub(super) fn show_local(
        &self,
        world: &World,
        project: &ProjectId,
        machine: &MachineId,
        path: &str,
    ) -> Result<Answer, String> {
        if !checkout::allowed(path) {
            return Err("not a local instruction path".into());
        }
        let machine = world.on(machine);
        let root = checkouts(world, project)
            .remove(machine)
            .ok_or_else(|| format!("no checkout of {project} on {machine}"))?;
        let runner = self.project_runner(world, project)?;
        let machine = machine.clone();
        let reach = world.reached();
        let request = Probe::Files {
            root,
            path: Some(path.into()),
        };
        Ok(Answer::Later(Box::new(move || {
            let mut content = None;
            let jobs = BTreeMap::from([(machine, request)]);
            collect(runner, reach, jobs, |_, out| {
                let Output::Files(files) = out else {
                    return Err("expected an instruction file".into());
                };
                content = files.content;
                Ok(())
            })?;
            content.ok_or_else(|| "instruction unavailable".into())
        })))
    }

    pub(super) fn sessions(&self, world: &World, project: &ProjectId) -> Result<Answer, String> {
        let targets = folders(world, project);
        let runner = self.project_runner(world, project);
        let reach = world.reached();
        let project = project.clone();
        Ok(Answer::Later(Box::new(move || {
            let mut result = History::default();
            let jobs: BTreeMap<_, _> = targets
                .into_iter()
                .filter(|(_, f)| !f.roots.is_empty())
                .map(|(m, f)| {
                    let request = Probe::Sessions {
                        machine: m.0.clone(),
                        checkouts: f.checkouts.into_iter().collect(),
                        roots: f.roots,
                    };
                    (m, request)
                })
                .collect();
            if !jobs.is_empty() {
                let mut bytes = 0;
                let errors = collect(runner?, reach, jobs, |machine, out| {
                    let Output::Sessions(history) = out else {
                        return Err("expected a session list".into());
                    };
                    result.errors.extend(
                        history
                            .errors
                            .into_iter()
                            .map(|e| format!("{machine}: {e}")),
                    );
                    for mut row in history.sessions {
                        row.machine.clone_from(&machine.0);
                        bytes += serde_json::to_vec(&row).map_err(|e| e.to_string())?.len() + 1;
                        if bytes > MAX_REPLY {
                            result
                                .errors
                                .push(format!("{machine}: session list truncated"));
                            break;
                        }
                        result.sessions.push(row);
                    }
                    Ok(())
                })?;
                result.errors.extend(errors);
            }
            result.order();
            Ok(serde_json::json!({"project":project,"sessions":result.sessions,"errors":result.errors}).to_string())
        })))
    }
}

#[test]
fn project_reads_call_only_eligible_machines() {
    use super::fake::{Call, FakeRunner};
    use temet_work_world::ids::FolderId;
    use temet_work_world::{Command, Event, Part};
    let project = ProjectId::new("watch");
    let mut world = World::default();
    let fake = FakeRunner::default().offline("quirm");
    let calls = fake.calls();
    let starts = fake.starts();
    let mut part = Runners::default();
    part.add_acting(Box::new(fake.clone()), ["exec".into()].into());
    assert!(part.local_documents(&world, &project).is_none());
    for (name, machine, kind, path) in [
        ("watch", "ankh", FolderKind::Main, "/srv/watch"),
        (
            "yard",
            "ankh",
            FolderKind::Worktree {
                checkout: "/srv/watch".into(),
            },
            "/srv/yard",
        ),
        ("clone", "quirm", FolderKind::Clone, "/srv/watch"),
        ("guild", "sto", FolderKind::Main, "/srv/guild"),
        ("declined", "lancre", FolderKind::Main, "/srv/watch"),
    ] {
        world.apply(&Event::FolderAdded {
            folder: FolderId::new(name),
            project: ProjectId::new(if name == "guild" { "guild" } else { "watch" }),
            machine: MachineId::new(machine),
            kind,
            path: path.into(),
        });
    }
    world.slots.insert(
        MachineId::new("lancre"),
        temet_work_world::machine::Limits {
            accept: Some(vec![]),
            ..Default::default()
        },
    );
    let _ = temet_work_world::host::due_here(&mut part, &world, 0);
    world.apply(&Event::IssueSynced {
        issue: temet_work_world::ids::IssueId::new("watch", "12"),
        title: "Night watch".into(),
        labels: None,
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let _ = temet_work_world::host::due_here(&mut part, &world, 1);
    {
        let mut idle = calls.lock().unwrap();
        assert!(!idle.iter().any(
            |c| matches!(c,Call::Exec{program,..} if program.argv.iter().any(|s|s=="project-read"))
        ));
        idle.clear();
    }
    world.folders.get_mut(&FolderId::new("yard")).unwrap().work = Some("/srv/patrol".into());
    let local = part.local_documents(&world, &project).unwrap();
    let sessions = part
        .read(
            &world,
            &Command::Sessions {
                project: project.clone(),
            },
        )
        .unwrap()
        .unwrap();
    let show = |m: &str| Command::Show {
        project: project.clone(),
        path: "CLAUDE.md".into(),
        at: None,
        on: Some(MachineId::new(m)),
    };
    assert!(part.read(&world, &show("sto")).unwrap().is_err());
    let file = part.read(&world, &show("ankh")).unwrap().unwrap();
    let held = temet_work_world::reading::within(|| {
        let shown = part.read(&world, &show("ankh")).unwrap();
        let documents = part.local_documents(&world, &project).unwrap();
        (shown.unwrap_err(), documents)
    });
    let refused = "the runner fake lists runner.exec in its acts, the calls that change something, and this run is read only";
    assert_eq!(held.0, refused);
    assert_eq!(
        held.1().err().as_deref(),
        Some(refused),
        "refused before the read was made, whatever thread runs it"
    );
    assert!(calls.lock().unwrap().is_empty());
    let response = |out: Output| serde_json::to_string(&Ok::<_, String>(out)).unwrap();
    fake.print_next(&response(Output::Files(Files {
        paths: vec!["CLAUDE.md".into(); 2],
        ..Files::default()
    })));
    let docs: Documents = serde_json::from_str(&local().unwrap().encode().unwrap()).unwrap();
    assert_eq!(
        docs.documents,
        [Document {
            path: "CLAUDE.md".into(),
            machine: Some(MachineId::new("ankh"))
        }]
    );
    assert!(docs.errors[0].contains("quirm"));
    fake.print_next(&response(Output::Sessions(History::default())));
    assert!(sessions.wait().unwrap().contains("quirm"));
    fake.print_next(&response(Output::Files(Files {
        content: Some("Patrol".into()),
        ..Files::default()
    })));
    assert_eq!(file.wait().unwrap(), "Patrol");
    let mut machines = Vec::new();
    for call in calls.lock().unwrap().iter() {
        let Call::Exec {
            machine: Some(machine),
            program,
        } = call
        else {
            panic!("unexpected call")
        };
        assert_eq!(program.argv[1], "project-read");
        machines.push(machine.clone());
        if machine == "ankh" {
            match serde_json::from_str::<Probe>(&program.argv[2]).unwrap() {
                Probe::Files { root, .. } => assert_eq!(root, PathBuf::from("/srv/watch")),
                Probe::Sessions {
                    checkouts, roots, ..
                } => {
                    assert_eq!(checkouts, [PathBuf::from("/srv/watch")]);
                    assert!(roots.contains(&PathBuf::from("/srv/patrol")));
                    assert!(!roots.contains(&PathBuf::from("/srv/guild")));
                }
            }
        }
    }
    machines.sort();
    assert_eq!(machines, ["ankh", "ankh", "ankh", "quirm", "quirm"]);
    assert!(starts.lock().unwrap().is_empty());
    let failure = part
        .read(&world, &show("quirm"))
        .unwrap()
        .unwrap()
        .wait()
        .unwrap_err();
    assert!(failure.contains("quirm"));
    assert_eq!(calls.lock().unwrap().len(), 6);
}
