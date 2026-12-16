use super::*;
use temet_work_world::admission::{Key, ReadinessWait};
use temet_work_world::launch::Readiness;

#[derive(Default)]
pub(super) struct Checks {
    sequence: u64,
    pending: BTreeMap<u64, Pending>,
    failures: BTreeMap<Key, Failure>,
    waiting: BTreeMap<Key, Target>,
    files: BTreeMap<AgentId, Cleanup>,
    pub cleanup_failed: BTreeSet<String>,
}

struct Target {
    launch: Launch,
    runtime: String,
    runner: usize,
}

struct Pending {
    target: Target,
    seat: Option<String>,
    events: Vec<Event>,
    cancelled: bool,
}

struct Cleanup {
    runner: usize,
    machine: Option<String>,
    program: Program,
}

impl Checks {
    pub fn busy(&mut self, launch: &Launch, runtime: &str, runner: usize, now: u64) -> bool {
        let key = Key::for_launch(launch);
        if self.pending.values().any(|p| {
            p.target.launch.agent == launch.agent
                || (!p.cancelled && Key::for_launch(&p.target.launch) == key)
        }) {
            return true;
        }
        if let Some(old) = self.waiting.get(&key) {
            let previous = &old.launch;
            if old.runtime == runtime
                && old.runner == runner
                && previous.cut == launch.cut
                && previous.same_target(launch)
                && previous.check.as_ref().map(|c| &c.session)
                    == launch.check.as_ref().map(|c| &c.session)
            {
                return now < self.failures[&key].next(START_AGAIN_MS);
            }
            self.clear(&key);
        }
        false
    }

    fn clear(&mut self, key: &Key) {
        self.waiting.remove(key);
        self.failures.remove(key);
    }

    pub fn reserve(
        &mut self,
        launch: Launch,
        runtime: &str,
        runner: usize,
        seat: Option<String>,
        events: Vec<Event>,
    ) -> u64 {
        self.sequence += 1;
        let target = Target {
            launch,
            runtime: runtime.into(),
            runner,
        };
        self.pending.insert(
            self.sequence,
            Pending {
                target,
                seat,
                events,
                cancelled: false,
            },
        );
        self.sequence
    }

    pub fn invalidate(&mut self) {
        for pending in self.pending.values_mut() {
            pending.cancelled = true;
        }
        self.waiting.clear();
        self.failures.clear();
    }

    fn message(&self, key: &Key, target: &Target) -> String {
        let f = &self.failures[key];
        let minutes = retry_delay(START_AGAIN_MS, f.failures) / 60_000;
        let unit = if minutes == 1 { "minute" } else { "minutes" };
        format!(
            "{key} on {}: {} {}. Retry {minutes} {unit} after the failed check",
            target.launch.machine, target.runtime, f.why
        )
    }

    pub fn withdraw(&mut self, world: &World) {
        for p in self.pending.values_mut() {
            if !world.decides(&Key::for_launch(&p.target.launch).stream()) {
                p.cancelled = true;
            }
        }
        self.waiting.retain(|key, _| world.decides(&key.stream()));
        self.failures
            .retain(|key, _| self.waiting.contains_key(key));
    }

    pub fn waits(&self) -> Vec<ReadinessWait> {
        self.waiting
            .iter()
            .map(|(k, t)| ReadinessWait {
                key: k.clone(),
                execution: t.launch.execution,
                reason: self.message(k, t),
                until_ms: self.failures[k].next(START_AGAIN_MS),
                resume: t
                    .launch
                    .resume
                    .as_ref()
                    .filter(|r| r.by_person)
                    .map(|r| r.from.clone()),
            })
            .collect()
    }

    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        let cleanup = self.cleanup_failed.iter().map(|id| {
            format!("{id}: remove the private session directory on the agent machine after checking its permissions")
        });
        self.waiting
            .iter()
            .map(|(k, t)| self.message(k, t))
            .chain(cleanup)
    }
}

pub(super) struct Attempt {
    pub discussion: bool,
    pub cutting: bool,
    pub request: Option<prompt::Request>,
    pub held: Held,
    pub agent: String,
    pub start: Start,
    pub readers: Option<ReadersPrep>,
    pub before: Option<Program>,
    pub resume: Option<(Program, Program)>,
    pub fresh: bool,
    /// Whether `resume` is a fork, which still gets the first prompt.
    pub forks: bool,
}

pub(super) enum ResultOfCheck {
    Failed(String),
    Ready(Box<Ready>),
    Unprepared((MachineId, String), String),
    CannotResume(String),
}

pub(super) struct Ready {
    start: Start,
    request: Option<prompt::Request>,
    forks: bool,
    resumed: Option<Result<(), String>>,
    readers_ready: Option<(MachineId, String)>,
    old_readers: Option<Result<(), String>>,
}

impl Attempt {
    pub fn run(self, check: &Readiness) -> ResultOfCheck {
        let machine = self.start.machine.as_deref();
        if self.cutting
            && (self.readers.is_some() || self.before.is_some())
            && let Err(why) = original_folder(&self.held, &self.start)
        {
            return ResultOfCheck::CannotResume(why);
        }
        let mut old = None;
        if let Some(r) = &self.readers {
            match r.run(&self.held, machine, machine.unwrap_or("this machine")) {
                Ok(cleaned) => old = cleaned,
                Err(_) if r.in_use => {}
                Err(_) if self.discussion => {
                    return ResultOfCheck::Failed("readers checkout preparation failed".into());
                }
                Err(why) => return ResultOfCheck::Unprepared(r.key.clone(), why),
            }
        }
        let (chosen, resumed) = select_start(
            &self.held,
            &self.agent,
            &self.start,
            Preparation::new(self.discussion, self.before.as_ref()),
            self.resume.as_ref(),
            self.fresh,
            self.cutting,
        );
        let start = match chosen {
            Ok(s) => s,
            Err(e) if resumed.is_some() => return ResultOfCheck::CannotResume(e.why),
            Err(e) if self.discussion => return ResultOfCheck::Failed(e.why),
            Err(_) => return ResultOfCheck::Failed("folder preparation failed".into()),
        };
        let probe = if resumed == Some(Ok(())) {
            check.resuming.as_ref().unwrap_or(&check.program)
        } else {
            &check.program
        };
        let mut probe = probe.clone();
        let mut env: Vec<_> = start
            .program
            .env
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), SECRET_VAR | PERSON_VAR))
            .cloned()
            .collect();
        env.extend([
            (SECRET_VAR.into(), String::new()),
            (PERSON_VAR.into(), String::new()),
            (
                "TEMET_WORK_CHECK_CWD".into(),
                start.cwd.display().to_string(),
            ),
        ]);
        env.append(&mut probe.env);
        probe.env = env;
        let response = self
            .held
            .exec_within(machine, &probe, Duration::from_secs(30));
        let text = response.as_deref().unwrap_or_default().trim();
        if text != "ready" {
            let reason = text
                .strip_prefix("wait ")
                .filter(|s| s.len() <= 512 && !s.contains(['\n', '\r', '@', '?', '/']))
                .unwrap_or("endpoint check unavailable or timed out");
            return ResultOfCheck::Failed(reason.to_owned());
        }
        ResultOfCheck::Ready(Box::new(Ready {
            start,
            request: self.request,
            forks: self.forks,
            resumed,
            readers_ready: self.readers.filter(|r| !r.in_use).map(|r| r.key),
            old_readers: old,
        }))
    }
}

impl Runners {
    fn clean(&self, id: AgentId, cleanup: Cleanup, failure: Option<String>) -> Work {
        let runner = Arc::clone(&self.adapters[cleanup.runner].runner);
        let agent = id.0;
        let lost = agent.clone();
        let interrupted = failure.clone();
        Work::blocking_or(
            move || {
                let ok = runner
                    .exec_within(
                        cleanup.machine.as_deref(),
                        &cleanup.program,
                        Duration::from_secs(10),
                    )
                    .is_ok();
                Called::Cleaned(agent, ok, failure)
            },
            move |_| Called::Cleaned(lost, false, interrupted),
        )
    }

    pub(super) fn due_checks(&mut self, world: &World, next: &mut Next, work: &mut Vec<Work>) {
        let mut expired = Vec::new();
        for (key, target) in &self.checks.waiting {
            let mut retry = target.launch.clone();
            if world.agents.contains_key(&retry.agent)
                && let Some(issue) = &retry.brief.issue
                && let Some(new) = world.launch_for(
                    &retry.group,
                    retry.brief.role,
                    issue,
                    retry.folder.as_ref(),
                    retry.stage.as_deref(),
                    retry.seat.as_deref(),
                    0,
                )
            {
                retry.agent = new.agent;
            }
            let launch = &retry;
            let scope = world.agent_scope(&launch.group, launch.brief.issue.as_ref());
            if !world.still_waiting_for(launch, &target.runtime)
                || self.pick(world, &scope, launch.brief.role) != Ok(target.runner)
            {
                expired.push(key.clone());
            } else {
                next.at(self.checks.failures[key].next(START_AGAIN_MS));
            }
        }
        for key in expired {
            self.checks.clear(&key);
        }
        let ended: Vec<_> = self
            .checks
            .files
            .keys()
            .filter(|id| {
                !self.starting.contains_key(&id.0)
                    && !world.launch_pending(id)
                    && world
                        .agents
                        .get(*id)
                        .is_none_or(|a| a.state == AgentState::Ended)
            })
            .cloned()
            .collect();
        for id in ended {
            if let Some(cleanup) = self.checks.files.remove(&id) {
                work.push(self.clean(id, cleanup, None));
            }
        }
    }

    pub(super) fn checked(
        &mut self,
        world: &World,
        now: u64,
        id: u64,
        result: ResultOfCheck,
    ) -> Outcome {
        let Some(Pending {
            target,
            seat,
            events,
            cancelled,
        }) = self.checks.pending.remove(&id)
        else {
            return Outcome::done();
        };
        let launch = &target.launch;
        let key = Key::for_launch(launch);
        let agent = launch.agent.0.clone();
        let runner = target.runner;
        let machine = self.reach.host(&launch.machine).unwrap_or_default();
        let cleanup = launch
            .check
            .as_ref()
            .and_then(|c| c.cleanup.clone())
            .map(|program| Cleanup {
                runner,
                machine: machine.clone(),
                program,
            });
        let scope = world.agent_scope(&launch.group, launch.brief.issue.as_ref());
        if cancelled
            || !world.still_wanted(launch, &target.runtime)
            || !world.session_allowed(launch)
            || self.plugins_missing(world, launch, &target.runtime)
            || self.pick(world, &scope, launch.brief.role) != Ok(runner)
            || world.launch_wait(launch, &target.runtime, now).is_some()
        {
            self.resuming.remove(&agent);
            self.forking.remove(&agent);
            return cleanup.map_or_else(Outcome::done, |c| {
                Outcome::later(self.clean(launch.agent.clone(), c, None))
            });
        }
        match result {
            ResultOfCheck::Failed(why) if launch.cut.is_some() || launch.discussion.is_some() => {
                self.resuming.remove(&agent);
                self.forking.remove(&agent);
                match cleanup {
                    Some(c) => Outcome::later(self.clean(launch.agent.clone(), c, Some(why))),
                    None => Outcome::Failed(why),
                }
            }
            ResultOfCheck::Failed(why) => {
                self.resuming.remove(&agent);
                self.forking.remove(&agent);
                remember_failure(&mut self.checks.failures, key.clone(), now, &why);
                let agent = launch.agent.clone();
                self.checks.waiting.insert(key, target);
                cleanup.map_or_else(Outcome::done, |c| {
                    Outcome::later(self.clean(agent, c, None))
                })
            }
            ResultOfCheck::Unprepared(checkout, why) => {
                self.resuming.remove(&agent);
                self.forking.remove(&agent);
                remember_failure(&mut self.readers_unprepared, checkout, now, &why);
                Outcome::Failed(why)
            }
            ResultOfCheck::CannotResume(why) => {
                self.resuming.remove(&agent);
                self.forking.remove(&agent);
                if let (Some(issue), Some(r)) = (&launch.brief.issue, &launch.resume)
                    && !r.messages.is_empty()
                {
                    return Outcome::Done {
                        events: not_heard(issue, &r.messages, &why),
                        effects: vec![],
                    };
                }
                Outcome::Failed(why)
            }
            ResultOfCheck::Ready(ready) => {
                let Ready {
                    start,
                    request,
                    forks,
                    resumed,
                    readers_ready,
                    old_readers,
                } = *ready;
                self.register_prompt(&agent, runner, machine.clone(), request.as_ref());
                self.checks.clear(&key);
                if let Some(cleanup) = cleanup {
                    self.checks.files.insert(launch.agent.clone(), cleanup);
                }
                self.starting.insert(agent.clone(), seat);
                self.started_here.insert(agent.clone());
                let held = Arc::clone(&self.adapters[runner].runner);
                let lost = (agent.clone(), machine.clone());
                let work = Work::blocking_or(
                    move || {
                        let (result, prompt) = start_selected(
                            &held,
                            &agent,
                            Ok(start),
                            !forks && resumed == Some(Ok(())),
                            request,
                        );
                        Called::Started {
                            prompt,
                            agent,
                            runner,
                            machine,
                            result,
                            resumed,
                            readers_ready,
                            old_readers,
                        }
                    },
                    move |why| Called::Started {
                        prompt: None,
                        agent: lost.0,
                        machine: lost.1,
                        runner,
                        result: Err(NotUp { why, sent: true }),
                        resumed: None,
                        readers_ready: None,
                        old_readers: None,
                    },
                );
                Outcome::Later { events, work }
            }
        }
    }
}
