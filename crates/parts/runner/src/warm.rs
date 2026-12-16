//! The terminals of warm sessions: each is started, seen to end its turn, stopped and
//! reported ([`temet_work_world::warm`]).

use super::*;
use temet_work_world::launch::{ScheduleProgram, WarmBuilders};
use temet_work_world::warm::{Phase, READ_WITHIN_MS, Session, Spec, reason};

/// The label that names a warm session's terminal, by the session's id.
const LABEL: &str = "warm";

#[derive(Default)]
pub(super) struct Warms {
    pub builders: WarmBuilders,
    /// The sessions with a start or stop under way, by id.
    busy: BTreeSet<String>,
    seen: BTreeMap<String, Seen>,
    /// The stops that failed, by session id.
    stops: BTreeMap<String, Failure>,
}

/// What a runner last said of a warm session's terminal.
struct Seen {
    runner: usize,
    terminal: TerminalId,
    status: Status,
    turns: u64,
}

impl Seen {
    fn gone(&self) -> bool {
        matches!(self.status, Status::Gone | Status::Lost)
    }
}

/// What the work of the session with this id brought back.
pub(super) struct Reply(String, Answer);

enum Answer {
    /// Its folder is ready, or why not.
    Prepared(Result<Box<Start>, String>),
    Started(Result<TerminalId, RunnerError>),
    Stopped(TerminalId, Result<(), RunnerError>),
}

/// A random UUID made from a fresh secret's digest.
fn session_id(secret: &str) -> String {
    let hex = digest(secret).0;
    format!(
        "{}-{}-4{}-a{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

impl Warms {
    pub fn reload(&mut self) {
        self.busy.clear();
    }

    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        self.stops
            .iter()
            .map(|(id, f)| retried(format!("stop warm session {id}"), f, STOP_AGAIN_MS))
    }

    /// Takes in what a runner reports of the terminals labelled as warm sessions of this log.
    pub fn observe(
        &mut self,
        world: &World,
        (runner, name): (usize, &str),
        updates: &[Update],
        listed: Option<&[Update]>,
    ) {
        if let Some(listed) = listed {
            let here = |id: &str| {
                listed
                    .iter()
                    .any(|u| u.labels.get(LABEL).is_some_and(|l| l == id))
            };
            for (id, seen) in &mut self.seen {
                if seen.runner == runner && !here(id) {
                    seen.status = Status::Gone;
                }
            }
            let sessions = world.warm.values().filter_map(|w| w.session.as_ref());
            for s in sessions.filter(|s| s.live() && s.runner == name && !here(&s.id)) {
                if let Some(terminal) = s.terminal.clone().filter(|_| !self.busy.contains(&s.id)) {
                    self.seen.entry(s.id.clone()).or_insert(Seen {
                        runner,
                        terminal: TerminalId(terminal),
                        status: Status::Gone,
                        turns: 0,
                    });
                }
            }
        }
        for u in listed.into_iter().flatten().chain(updates) {
            let Some(id) = u.labels.get(LABEL) else {
                continue;
            };
            if u.labels.get("log") != world.log.as_ref() {
                continue;
            }
            let Some(s) = session(world, id).filter(|s| s.runner == name) else {
                continue;
            };
            let known = self.seen.get(id);
            let terminal = s
                .terminal
                .as_ref()
                .or(known.map(|seen| &seen.terminal.0))
                .is_none_or(|t| *t == u.terminal.0);
            if !terminal || known.is_some_and(Seen::gone) {
                continue;
            }
            let seen = Seen {
                runner,
                terminal: u.terminal.clone(),
                status: u.status.clone(),
                turns: u.turns.or(known.map(|seen| seen.turns)).unwrap_or(0),
            };
            self.seen.insert(id.clone(), seen);
        }
    }
}

/// The last session of a stage whose id is `id`.
fn session<'a>(world: &'a World, id: &str) -> Option<&'a Session> {
    let mut sessions = world.warm.values().filter_map(|w| w.session.as_ref());
    sessions.find(|s| s.id == id)
}

/// Why a reading session's terminal is to be stopped now: `Some(None)` once it has read the
/// project, and none while it reads.
fn over(world: &World, s: &Session, seen: Option<&Seen>, now_ms: u64) -> Option<Option<String>> {
    if world.warm_unwanted(s) {
        return Some(Some("it was not wanted any more".into()));
    }
    let late = now_ms >= s.started_ms.saturating_add(READ_WITHIN_MS);
    match seen.map(|seen| (&seen.status, seen.turns)) {
        Some((Status::Between, 1..)) => Some(None),
        Some((Status::Blocked { .. }, _)) => Some(Some("it stopped at a prompt".into())),
        Some((Status::Error { message }, _)) => {
            let line = message.as_deref().unwrap_or("no message");
            Some(Some(format!("its turn ended on an error: {line}")))
        }
        _ => late.then(|| {
            let minutes = READ_WITHIN_MS / 60_000;
            Some(format!(
                "it had not read the project after {minutes} minutes"
            ))
        }),
    }
}

fn failed(s: &Session, why: &str, now_ms: u64) -> Outcome {
    let event = s.failed(why, now_ms).event();
    Outcome::Done {
        events: vec![event],
        effects: Vec::new(),
    }
}

/// Makes the readers' folder ready, trusts it and runs the runtime's own check.
fn prepare_folder(
    held: &Held,
    machine: Option<&str>,
    readers: &ReadersPrep,
    built: &ScheduleProgram,
) -> Result<(), String> {
    let place = machine.unwrap_or("this machine");
    match readers.run(held, machine, place) {
        Err(why) if !readers.in_use => return Err(why),
        _ => {}
    }
    let within = Duration::from_secs(30);
    if let Some(trust) = &built.trust {
        held.exec_within(machine, trust, within)
            .map_err(|e| format!("cannot trust its folder: {e}"))?;
    }
    if let Some(check) = &built.readiness {
        let said = held.exec_within(machine, check, within);
        if said.as_deref().unwrap_or_default().trim() != "ready" {
            return Err("its runtime is not ready".into());
        }
    }
    Ok(())
}

impl Runners {
    /// Starts a warm session as `spec` says: its folder is prepared first, and its terminal
    /// starts once [`Runners::warm_reply`] finds it still wanted.
    pub(super) fn warm(&mut self, world: &World, spec: &Spec, now_ms: u64) -> Outcome {
        let start = match world.warm_start(spec) {
            Ok(start) => start,
            Err(why) => return Outcome::Failed(why),
        };
        let secret = match self.secrets.next() {
            Ok(secret) => secret,
            Err(why) => return Outcome::Failed(format!("cannot make a session id: {why}")),
        };
        let s = Session {
            spec: spec.clone(),
            id: session_id(&secret),
            runner: start.runner.clone(),
            folder: start.folder.clone(),
            started_ms: now_ms,
            terminal: None,
            phase: Phase::Starting,
        };
        match self.warm_prepare(world, &s, start) {
            Ok(work) => Outcome::Later {
                events: vec![s.event()],
                work,
            },
            Err(why) => Outcome::Done {
                events: vec![s.clone().event(), s.failed(&why, now_ms).event()],
                effects: Vec::new(),
            },
        }
    }

    fn warm_prepare(
        &mut self,
        world: &World,
        s: &Session,
        start: temet_work_world::warm::Start,
    ) -> Result<Work, String> {
        let i = self
            .adapters
            .iter()
            .position(|a| a.id == s.runner)
            .ok_or_else(|| format!("runner {} is not in this build", s.runner))?;
        let machine = self.reach.host(&s.spec.machine)?;
        let build = self
            .warms
            .builders
            .get(&s.spec.runtime)
            .ok_or_else(|| format!("{} cannot fork a session", s.spec.runtime))?;
        let mut brief = start.brief;
        brief.session.clone_from(&s.id);
        let mut built = build(&brief)?;
        let mut env = vec![
            (DAEMON_VAR.to_string(), String::new()),
            ("TEMET_WORK_SOCKET".to_string(), String::new()),
        ];
        env.extend([AGENT_VAR, SECRET_VAR, PERSON_VAR].map(|k| (k.to_string(), String::new())));
        if machine.is_none() {
            let own = daemon_env(None, None, None, self.programs.0.as_deref())?;
            env.extend(own.into_iter().filter(|(k, _)| k == "PATH"));
        }
        for p in std::iter::once(&mut built.program)
            .chain(&mut built.trust)
            .chain(&mut built.readiness)
        {
            p.env.extend(env.iter().cloned());
        }
        let root = world.worktrees_root(&s.spec.project, &start.checkout.path);
        let make = if start.in_use {
            prepare::refresh_readers_folder
        } else {
            prepare::readers_folder
        };
        let path = start.folder.to_string_lossy();
        let key = (s.spec.machine.clone(), start.checkout.path.clone());
        let readers = ReadersPrep {
            steps: vec![make(&start.checkout.path, &path, &root)],
            path: start.folder.clone(),
            cleanup: None,
            lock: Arc::clone(self.checkouts.entry(key.clone()).or_default()),
            key,
            in_use: start.in_use,
        };
        let mut labels = BTreeMap::from([(LABEL.to_string(), s.id.clone())]);
        labels.extend(world.log.clone().map(|log| ("log".to_string(), log)));
        let terminal = Start {
            program: built.program.clone(),
            cwd: start.folder,
            labels,
            machine,
        };
        self.warms.busy.insert(s.id.clone());
        let held = Arc::clone(&self.adapters[i].runner);
        let (id, lost) = (s.id.clone(), s.id.clone());
        Ok(Work::blocking_or(
            move || {
                let on = terminal.machine.as_deref();
                let ready = prepare_folder(&held, on, &readers, &built);
                Reply(id, Answer::Prepared(ready.map(|()| Box::new(terminal))))
            },
            move |why| Reply(lost, Answer::Prepared(Err(why))),
        ))
    }

    fn warm_stop(&mut self, id: &str, runner: usize, terminal: TerminalId) -> Work {
        self.warms.busy.insert(id.to_string());
        let held = Arc::clone(&self.adapters[runner].runner);
        let (id, lost, of) = (id.to_string(), id.to_string(), terminal.clone());
        Work::blocking_or(
            move || {
                let result = held.stop(&terminal);
                Reply(id, Answer::Stopped(terminal, result))
            },
            move |why| Reply(lost, Answer::Stopped(of, Err(panicked(why)))),
        )
    }

    /// Takes back the work of a warm session. What comes for a session that is not its
    /// stage's current one, or that another daemon looks after now, changes nothing, and a
    /// terminal it brings is stopped.
    pub(super) fn warm_reply(
        &mut self,
        world: &World,
        now_ms: u64,
        Reply(id, answer): Reply,
    ) -> Outcome {
        let expected = self.warms.busy.remove(&id);
        let mine = |s: &&Session| {
            world.decides(&temet_work_world::Stream::Project(s.spec.project.clone()))
        };
        let current = session(world, &id).filter(mine).filter(|_| expected);
        match answer {
            Answer::Prepared(result) => {
                let Some(s) = current.filter(|s| s.phase == Phase::Starting) else {
                    return Outcome::done();
                };
                let start = match result {
                    Ok(start) => start,
                    Err(why) => return failed(s, &why, now_ms),
                };
                if let Some(why) = world.warm_refused(s) {
                    return failed(s, why, now_ms);
                }
                let Some(i) = self.adapters.iter().position(|a| a.id == s.runner) else {
                    return failed(s, "its runner is not in this build", now_ms);
                };
                self.warms.busy.insert(id.clone());
                let held = Arc::clone(&self.adapters[i].runner);
                let lost = id.clone();
                Outcome::later(Work::blocking_or(
                    move || Reply(id, Answer::Started(held.start(&start))),
                    move |why| Reply(lost, Answer::Started(Err(panicked(why)))),
                ))
            }
            Answer::Started(Err(e)) => match current.filter(|s| s.phase == Phase::Starting) {
                Some(s) => failed(s, &format!("its terminal did not start: {e}"), now_ms),
                None => Outcome::done(),
            },
            Answer::Started(Ok(terminal)) => {
                if let Some(s) = current.filter(|s| s.phase == Phase::Starting) {
                    let reading = Session {
                        terminal: Some(terminal.0),
                        phase: Phase::Reading,
                        ..s.clone()
                    };
                    return Outcome::Done {
                        events: vec![reading.event()],
                        effects: Vec::new(),
                    };
                }
                let runner = session(world, &id).map(|s| s.runner.clone());
                let runner = runner.and_then(|r| self.adapters.iter().position(|a| a.id == r));
                match runner {
                    Some(i) => Outcome::later(self.warm_stop(&id, i, terminal)),
                    None => Outcome::done(),
                }
            }
            Answer::Stopped(terminal, Err(e))
                if !matches!(e, RunnerError::Gone | RunnerError::Unknown(_)) =>
            {
                let why = reason(&e.to_string());
                eprintln!("not stopped: warm session {id} in {terminal}: {why}");
                remember_failure(&mut self.warms.stops, id, now_ms, &why);
                Outcome::done()
            }
            Answer::Stopped(..) => {
                self.warms.stops.remove(&id);
                if let Some(seen) = self.warms.seen.get_mut(&id) {
                    seen.status = Status::Gone;
                }
                match current.map(|s| (s, &s.phase)) {
                    Some((s, Phase::Stopping { failed: Some(why) })) => failed(s, why, now_ms),
                    Some((s, Phase::Stopping { failed: None })) => Outcome::Done {
                        events: vec![
                            Session {
                                terminal: None,
                                phase: Phase::Ready,
                                ..s.clone()
                            }
                            .event(),
                        ],
                        effects: Vec::new(),
                    },
                    _ => Outcome::done(),
                }
            }
        }
    }

    /// Moves each warm session this daemon looks after on: it is stopped once it has read the
    /// project, failed or is not wanted, and a stop that failed is tried again with a growing
    /// wait. A terminal left by a session that is over is stopped from its own machine.
    pub(super) fn due_warms(
        &mut self,
        world: &World,
        now_ms: u64,
        events: &mut Vec<Event>,
        work: &mut Vec<Work>,
        next: &mut Next,
    ) {
        self.warms.seen.retain(|id, _| session(world, id).is_some());
        self.warms
            .stops
            .retain(|id, _| session(world, id).is_some());
        for s in world.warm.values().filter_map(|w| w.session.as_ref()) {
            let project = temet_work_world::Stream::Project(s.spec.project.clone());
            let mine = world.decides(&project);
            if self.warms.busy.contains(&s.id) || (s.live() && !mine) {
                continue;
            }
            if !world.reaches(&s.spec.machine) {
                if s.live() {
                    let limit = s.started_ms.saturating_add(READ_WITHIN_MS);
                    if now_ms >= limit {
                        let why = "its machine is out of this daemon's reach";
                        events.push(s.failed(why, now_ms).event());
                    } else {
                        next.at(limit);
                    }
                }
                continue;
            }
            let seen = self.warms.seen.get(&s.id);
            let up = seen.is_none_or(|seen| !seen.gone());
            let terminal = seen
                .map(|seen| (seen.runner, seen.terminal.clone()))
                .or_else(|| {
                    let i = self.adapters.iter().position(|a| a.id == s.runner)?;
                    Some((i, TerminalId(s.terminal.clone()?)))
                })
                .filter(|_| up);
            let stopping = match &s.phase {
                Phase::Starting => {
                    events.push(s.failed("its start was interrupted", now_ms).event());
                    true
                }
                Phase::Reading if !up => {
                    let why = "its terminal ended before it had read the project";
                    events.push(s.failed(why, now_ms).event());
                    false
                }
                Phase::Reading => match over(world, s, seen, now_ms) {
                    Some(failed) => {
                        events.push(s.stopping(failed.as_deref()).event());
                        true
                    }
                    None => {
                        next.at(s.started_ms.saturating_add(READ_WITHIN_MS));
                        false
                    }
                },
                Phase::Stopping { failed } if terminal.is_none() => {
                    let ended = match failed {
                        Some(why) => s.failed(why, now_ms),
                        None => Session {
                            terminal: None,
                            phase: Phase::Ready,
                            ..s.clone()
                        },
                    };
                    events.push(ended.event());
                    false
                }
                Phase::Stopping { .. } => true,
                Phase::Ready | Phase::Failed { .. } => seen.is_some(),
            };
            let Some((i, terminal)) = terminal.filter(|_| stopping) else {
                continue;
            };
            if let Some(f) = self.warms.stops.get(&s.id)
                && now_ms < f.next(STOP_AGAIN_MS)
            {
                next.at(f.next(STOP_AGAIN_MS));
                continue;
            }
            work.push(self.warm_stop(&s.id, i, terminal));
        }
    }
}

#[cfg(test)]
#[path = "warm_tests.rs"]
mod tests;
