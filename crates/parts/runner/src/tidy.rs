//! Checkouts and finished terminals run on the machine that owns them.
use super::{
    AgentId, Arc, BTreeMap, BTreeSet, Event, FolderId, FolderKind, Held, IssueId, MachineId, Mutex,
    Outcome, PoisonError, Program, Role, Runners, Scope, TerminalId, Work, World,
};
use std::time::Duration;
pub use temet_work_world::tidy::{Action, Item, Terminal};
use temet_work_world::tidy::{Answers, Branch, Checks, Proof, Request, Retire, proof};

pub(super) fn created(
    world: &World,
    folder: &FolderId,
    issue: &IssueId,
    machine: &MachineId,
    path: &str,
    origin: String,
) -> Option<Event> {
    let f = world.folders.get(folder)?;
    let FolderKind::Worktree { checkout } = &f.kind else {
        return None;
    };
    let (expected, name) = world.worktree_for(folder, issue)?;
    if expected != path || f.machine != *machine || f.holder.as_ref() != Some(issue) {
        return None;
    }
    let project = world.projects.get(&f.project)?;
    Some(proof(
        issue,
        Proof::Created {
            project: f.project.clone(),
            branch: Box::new(Branch {
                project: f.project.clone(),
                host: project.code_host.clone(),
                repo: project.repo.clone(),
                issue: issue.clone(),
                machine: machine.clone(),
                run: world.updated.revision(issue),
                checkout: checkout.clone(),
                path: expected,
                origin,
                name,
                source: None,
                local_done: false,
                remote_done: false,
            }),
        },
    ))
}

#[derive(Default)]
pub struct Terminals {
    pub items: Vec<Item>,
    pub finished: Vec<Terminal>,
}

pub(super) enum Progress {
    Checked(Request, Answers),
    Complete(Vec<Event>),
    Lost(Request, &'static str),
}

impl Runners {
    pub(super) fn opened(
        &self,
        world: &World,
        id: &AgentId,
        runner: usize,
        terminal: &TerminalId,
        core: Option<String>,
    ) -> Option<Event> {
        let a = world.agents.get(id)?;
        let adapter = &self.adapters[runner];
        if !adapter.runner.tracks_terminals()
            || terminal.0.is_empty()
            || core.as_deref().is_none_or(str::is_empty)
        {
            return None;
        }
        Some(proof(
            a.issue.as_ref()?,
            Proof::Opened(Terminal {
                core,
                issue: a.issue.clone()?,
                group: a.group.to_string(),
                launch: a.secret_digest.as_ref()?.0.clone(),
                agent: id.clone(),
                started: a.started,
                machine: a.machine.clone(),
                runner: adapter.id.into(),
                terminal: terminal.0.clone(),
                closed: false,
                ended: a.state == temet_work_world::model::AgentState::Ended,
            }),
        ))
    }

    pub(super) fn closed(
        &self,
        world: &World,
        id: &AgentId,
        runner: usize,
        terminal: &TerminalId,
    ) -> Option<Event> {
        let t = world.launch_proof(id)?;
        if t.closed || t.terminal != terminal.0 || t.runner != self.adapters[runner].id {
            return None;
        }
        Some(proof(
            world.agents[id].issue.as_ref()?,
            Proof::Closed(t.clone()),
        ))
    }

    pub(super) fn start_tidy(&mut self, request: &Request, checks: &mut Option<Checks>) -> Outcome {
        if self.tidying.is_some() {
            return Outcome::Failed("tidy is already running, wait for its result".into());
        }
        self.tidying = Some(request.id);
        let request = request.clone();
        let lost = request.clone();
        let checks = checks.take();
        Outcome::Later {
            events: (!request.dry_run)
                .then(|| request.reservation())
                .into_iter()
                .collect(),
            work: Work::blocking_or(
                move || {
                    let answers = checks
                        .map(temet_work_world::work::block_on)
                        .unwrap_or_default();
                    Progress::Checked(request, answers)
                },
                move |_| Progress::Lost(lost, "checking remote branches"),
            ),
        }
    }

    pub(super) fn tidy_progress(&mut self, world: &World, progress: Progress) -> Outcome {
        let id = match &progress {
            Progress::Checked(r, _) | Progress::Lost(r, _) => r.id,
            Progress::Complete(events) => match events.first() {
                Some(Event::Tidied { report }) => report.request,
                _ => return Outcome::Failed("missing machine results".into()),
            },
        };
        if self.tidying != Some(id) {
            return Outcome::Failed("stale tidy result".into());
        }
        self.tidying = None;
        match progress {
            Progress::Checked(request, answers) => {
                let current =
                    match world.select_tidy(&request.project, request.dry_run, Some(request.id)) {
                        Ok(current) => current,
                        Err(why) => return Outcome::Failed(why),
                    };
                request.recheck(&current);
                let mut jobs = Vec::new();
                for (machine, targets) in &request.machines {
                    let now = current.machines.get(machine);
                    let mut job = Job {
                        machine: machine.clone(),
                        checkouts: Vec::new(),
                        terminals: Vec::new(),
                    };
                    for (path, projects) in &targets.paths {
                        let valid = now.is_some_and(|m| m.paths.get(path) == Some(projects));
                        let runner = projects.first().and_then(|id| {
                            self.pick(world, &Scope::Project(id.clone()), Role::Author)
                                .ok()
                        });
                        let held = runner
                            .filter(|_| valid)
                            .map(|index| self.adapters[index].runner.clone());
                        let lock = self
                            .checkouts
                            .entry((machine.clone(), path.clone()))
                            .or_default()
                            .clone();
                        let mut branches = Vec::new();
                        let mut kept = Vec::new();
                        for b in &targets.branches {
                            if &b.checkout != path || b.local_done {
                                continue;
                            }
                            let why = if !now.is_some_and(|m| m.branches.contains(b)) {
                                Some("ownership changed")
                            } else if !b
                                .source
                                .as_ref()
                                .and_then(|s| answers.get(s))
                                .is_some_and(|c| c.local_safe)
                            {
                                Some("remote source not verified")
                            } else {
                                None
                            };
                            if let Some(why) = why {
                                kept.push(Item {
                                    target: label(b),
                                    action: Action::Keep(why.into()),
                                });
                            } else {
                                branches.push(b.clone());
                            }
                        }
                        job.checkouts.push(Checkout {
                            path: path.clone(),
                            held,
                            lock,
                            branches,
                            kept,
                        });
                    }
                    let mut by_runner = BTreeMap::<_, Vec<_>>::new();
                    for t in &targets.terminals {
                        if now.is_some_and(|m| m.terminals.contains(t)) {
                            by_runner.entry(&t.runner).or_default().push(t.clone());
                        }
                    }
                    for (id, terminals) in by_runner {
                        let adapter = self
                            .adapters
                            .iter()
                            .find(|a| a.id == id)
                            .map(|a| a.runner.clone());
                        job.terminals.push((adapter, terminals));
                    }
                    jobs.push(job);
                }
                let mut locks = RepositoryLocks::new();
                for (source, answer) in &answers {
                    if answer.write.is_some() {
                        locks
                            .entry((source.host.clone(), source.repo.clone()))
                            .or_default();
                    }
                }
                if !locks.is_empty() {
                    for f in world.folders.values() {
                        let FolderKind::Worktree { checkout } = &f.kind else {
                            continue;
                        };
                        let Some(p) = world.projects.get(&f.project) else {
                            continue;
                        };
                        if let Some(repo) = locks.get_mut(&(p.code_host.clone(), p.repo.clone())) {
                            let key = (f.machine.clone(), checkout.clone());
                            let lock = self.checkouts.entry(key.clone()).or_default();
                            repo.insert(key, lock.clone());
                        }
                    }
                }
                self.tidying = Some(request.id);
                let lost = request.clone();
                let reach = world.reached();
                Outcome::later(Work::blocking_or(
                    move || Progress::Complete(run(request, answers, jobs, locks, &reach)),
                    move |_| Progress::Lost(lost, "checking machines"),
                ))
            }
            Progress::Lost(request, operation) => {
                let events = request
                    .machines
                    .keys()
                    .map(|machine| {
                        let mut report = request.report(machine);
                        if !request.dry_run {
                            report.retired.extend(request.machines[machine].targets());
                        }
                        report.item(
                            operation.into(),
                            Action::Failed(
                                "work interrupted, verify the machine before retrying".into(),
                            ),
                        );
                        report.event()
                    })
                    .collect();
                complete(world, events)
            }
            Progress::Complete(events) => complete(world, events),
        }
    }
}

fn complete(world: &World, mut events: Vec<Event>) -> Outcome {
    if let Some(Event::Tidied { report }) = events.first() {
        if let Err(why) = world.allow_tidy(&report.project, report.dry_run) {
            return Outcome::Failed(why);
        }
        if !report.dry_run {
            if world
                .reservation()
                .is_none_or(|r| r.id != report.request || r.project != report.project)
            {
                return Outcome::Failed("tidy reservation changed".into());
            }
            events.push(Event::TidyFinished {
                request: report.request,
            });
        }
    }
    Outcome::Done {
        events,
        effects: Vec::new(),
    }
}

struct Job {
    machine: MachineId,
    checkouts: Vec<Checkout>,
    terminals: Vec<(Option<Held>, Vec<Terminal>)>,
}

struct Checkout {
    path: String,
    held: Option<Held>,
    lock: Arc<Mutex<()>>,
    branches: Vec<Branch>,
    kept: Vec<Item>,
}

fn label(branch: &Branch) -> String {
    format!("local branch {} in {}", branch.name, branch.checkout)
}

type RepositoryLocks = BTreeMap<(String, String), BTreeMap<(MachineId, String), Arc<Mutex<()>>>>;

fn run(
    request: Request,
    mut answers: Answers,
    jobs: Vec<Job>,
    locks: RepositoryLocks,
    reach: &temet_work_world::here::Reach,
) -> Vec<Event> {
    if !request.dry_run {
        for (source, answer) in &mut answers {
            if answer.write.is_none() {
                continue;
            }
            let _held: Vec<_> = locks[&(source.host.clone(), source.repo.clone())]
                .values()
                .map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner))
                .collect();
            answer.apply(&request.permit);
        }
    }
    let mut reports = BTreeMap::new();
    let mut reached = BTreeSet::new();
    for job in jobs {
        let machine = job.machine;
        let mut report = request.report(&machine);
        let on = match reach.host(&machine) {
            Ok(on) => on,
            Err(why) => {
                report.item("machine".into(), Action::Keep(why));
                reports.insert(machine, report);
                continue;
            }
        };
        let on = on.as_deref();
        for checkout in job.checkouts {
            let mut checkout = checkout;
            report.items.append(&mut checkout.kept);
            let Some(held) = &checkout.held else {
                report.item(
                    checkout.path,
                    Action::Failed("check checkout configuration and runner".into()),
                );
                continue;
            };
            let _guard = checkout.lock.lock().unwrap_or_else(PoisonError::into_inner);
            checkout.branches.retain(|b| {
                let safe = request.permit.valid()
                    && b.source
                        .as_ref()
                        .and_then(|s| answers.get(s))
                        .is_some_and(|c| c.local_safe);
                if !safe {
                    report.item(
                        label(b),
                        Action::Keep("ownership or remote source changed".into()),
                    );
                }
                safe
            });
            let call = program(&checkout.path, &checkout.branches, request.dry_run);
            let Ok(output) = held.exec_within(on, &call, Duration::from_secs(45)) else {
                report.item(
                    checkout.path,
                    Action::Failed("checkout unreachable, check runner access".into()),
                );
                continue;
            };
            let mut lines = output.lines();
            if lines.next() != Some("ready") {
                report.item(
                    checkout.path,
                    Action::Failed("verify checkout path and origin".into()),
                );
                continue;
            }
            reached.insert(machine.clone());
            for b in &checkout.branches {
                let action = match lines.next() {
                    Some("removed") => Action::Remove,
                    Some("absent") => Action::Absent,
                    Some("held") => Action::Keep("worktree or branch still in use".into()),
                    Some("tip") => Action::Keep("tip differs from the merged head".into()),
                    Some("identity") => Action::Keep("checkout or branch identity changed".into()),
                    _ => Action::Failed("verify local ref and checkout permissions".into()),
                };
                if !request.dry_run && action.finished() {
                    report.retired.push(b.local());
                }
                report.item(label(b), action);
            }
        }
        for (held, terminals) in job.terminals {
            if !request.permit.valid() {
                report.item("terminals".into(), Action::Keep("ownership changed".into()));
                continue;
            }
            let Some(held) = held.filter(|h| h.tracks_terminals()) else {
                report.item(
                    "terminals".into(),
                    Action::Keep("runner does not offer terminal cleanup".into()),
                );
                continue;
            };
            match held.tidy_terminals(on, &terminals, request.dry_run) {
                Ok(mut result) => {
                    reached.insert(machine.clone());
                    report.items.append(&mut result.items);
                    if !request.dry_run {
                        report.retired.extend(
                            result
                                .finished
                                .into_iter()
                                .filter(|t| terminals.contains(t))
                                .map(Retire::Terminal),
                        );
                    }
                }
                Err(_) => report.item(
                    "terminals".into(),
                    Action::Failed("check terminal inventory and machine access".into()),
                ),
            }
        }
        reports.insert(machine, report);
    }
    let mut reported = BTreeSet::new();
    for (source, retired) in request.sources() {
        let Some((machine, _)) = request
            .machines
            .iter()
            .filter(|(_, m)| {
                m.branches
                    .iter()
                    .any(|b| b.source.as_ref() == Some(&source))
            })
            .min_by_key(|(id, _)| !reached.contains(*id))
        else {
            continue;
        };
        let Some(report) = reports.get_mut(machine) else {
            continue;
        };
        let action = answers.get(&source).map_or_else(
            || Action::Keep("no code host available".into()),
            |a| a.action.clone(),
        );
        if !retired {
            if reported.insert((
                source.host.clone(),
                source.repo.clone(),
                source.branch.clone(),
            )) {
                report.item(
                    format!("remote {}/{}", source.repo, source.branch),
                    action.clone(),
                );
            }
            if !request.dry_run && action.finished() {
                report.retired.push(Retire::Remote(source));
            }
        }
    }
    reports.into_values().map(|r| r.event()).collect()
}

fn program(checkout: &str, branches: &[Branch], dry_run: bool) -> Program {
    let mut argv = vec![
        "sh".into(),
        "-c".into(),
        format!("{}{LOCAL_BRANCHES}", super::prepare::IDENTITY),
        "tidy".into(),
        checkout.into(),
        if dry_run {
            "preview".into()
        } else {
            "apply".into()
        },
    ];
    for b in branches {
        if let Some(s) = &b.source {
            argv.extend([
                b.path.clone(),
                b.name.clone(),
                b.origin.clone(),
                s.head.clone(),
            ]);
        }
    }
    Program {
        argv,
        env: Vec::new(),
    }
}

const LOCAL_BRANCHES: &str = r#"set -eu
dir=$1
mode=$2
shift 2
case $dir in /*) ;; *) exit 1;; esac
cd -P -- "$dir"
test "$(git rev-parse --show-toplevel)" = "$PWD"
if [ "$#" -eq 0 ]; then echo ready; exit 0; fi
url=$(git remote get-url origin)
default=$(git symbolic-ref --quiet refs/remotes/origin/HEAD)
inventory=$(git worktree list --porcelain)
test -n "$inventory"
echo ready
one() {
    path=$1
    branch=$2
    ref=refs/heads/$branch
    if [ "$default" = "refs/remotes/origin/$branch" ] ||
        ! git check-ref-format "$ref" || [ "$branch" = HEAD ]; then echo identity; return; fi
    case $path in /*) ;; *) echo identity; return;; esac
    if [ -e "$path" ] || [ -L "$path" ] || [ ! -x "$(dirname "$path")" ] ||
        printf '%s\n' "$inventory" | grep -Fqx -e "branch $ref" -e "worktree $path"; then echo held; return
    elif [ "$?" != 1 ]; then echo failed; return; fi
    if git symbolic-ref -q "$ref" >/dev/null; then echo identity; return
    elif [ "$?" != 1 ]; then echo failed; return; fi
    if tip=$(git show-ref --verify --hash "$ref" 2>/dev/null); then
        if [ "$tip" != "$4" ]; then echo tip; return; fi
    elif git show-ref --verify --quiet "$ref" 2>/dev/null || [ "$?" != 1 ]; then
        echo failed; return
    else echo absent; return; fi
    if ! digest=$(identity . "$branch" "$url") || [ "$digest" != "$3" ]; then echo identity; return; fi
    if [ "$mode" = preview ] || git update-ref --no-deref -d "$ref" "$tip"; then echo removed; else echo failed; fi
}
while [ "$#" -ge 4 ]; do
    one "$1" "$2" "$3" "$4"
    shift 4
done
"#;
