//! The first submission to a fresh terminal.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use temet_work_world::launch::InputBox;

pub(super) fn directory(log: Option<&str>) -> PathBuf {
    log.map(|p| Path::new(p).with_added_extension("prompts"))
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("temet-work-prompts-{}", std::process::id()))
        })
}

pub(super) struct Pending {
    runner: usize,
    machine: Option<String>,
    identity: String,
    check: InputCheck,
    pub observed: Option<TerminalId>,
    eligible: Arc<AtomicBool>,
    pub terminal: Option<TerminalId>,
    file: Option<prompt::Prompt>,
    cancelled: Arc<AtomicBool>,
    next: u64,
    deadline: u64,
}

pub(super) enum Attempt {
    Wait(prompt::Prompt),
    Sent,
    Failed(&'static str),
}

impl Pending {
    pub fn new(
        runner: usize,
        machine: Option<String>,
        check: InputCheck,
        identity: String,
    ) -> Self {
        Self {
            runner,
            machine,
            check,
            identity,
            observed: None,
            eligible: Arc::new(AtomicBool::new(true)),
            terminal: None,
            file: None,
            cancelled: Arc::default(),
            next: 0,
            deadline: 0,
        }
    }

    pub fn observe(&mut self, runner: usize, update: &Update, identity: &str) -> bool {
        if self.runner != runner
            || self.identity != identity
            || self
                .terminal
                .as_ref()
                .or(self.observed.as_ref())
                .is_some_and(|id| id != &update.terminal)
        {
            return false;
        }
        self.observed = Some(update.terminal.clone());
        self.eligible.store(
            matches!(update.status, Status::Between | Status::Unknown),
            Ordering::Release,
        );
        if matches!(update.status, Status::Gone | Status::Lost) {
            self.cancel();
        }
        true
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn ready(&mut self, terminal: TerminalId, file: prompt::Prompt, now: u64) {
        if self.observed.as_ref().is_some_and(|id| id != &terminal) {
            self.cancel();
        }
        self.terminal = Some(terminal);
        self.file = Some(file);
        self.deadline = now.saturating_add(60_000);
    }

    fn probe(
        &mut self,
        agent: &str,
        held: Held,
        pauses: deliver::Pauses,
        next: &mut Next,
    ) -> Option<Work> {
        let terminal = self.terminal.clone()?;
        next.at(self.deadline);
        if self.file.is_none() || !self.eligible.load(Ordering::Acquire) {
            return None;
        }
        if next.now < self.next {
            next.at(self.next);
            return None;
        }
        self.next = next.now.saturating_add(1000);
        let file = self.file.take()?;
        let check = self.check;
        let cancelled = self.cancelled.clone();
        let eligible = self.eligible.clone();
        let agent = agent.to_owned();
        let lost = (agent.clone(), terminal.clone());
        Some(Work::blocking_or(
            move || {
                let attempt = submit(
                    &held, &terminal, file, &cancelled, &eligible, check, &pauses,
                );
                Called::First(agent, terminal, attempt)
            },
            move |_| {
                Called::First(
                    lost.0,
                    lost.1,
                    Attempt::Failed("first prompt worker failed"),
                )
            },
        ))
    }
}

fn submit(
    held: &Held,
    terminal: &TerminalId,
    file: prompt::Prompt,
    cancelled: &AtomicBool,
    eligible: &AtomicBool,
    check: InputCheck,
    pauses: &deliver::Pauses,
) -> Attempt {
    if cancelled.load(Ordering::Acquire) {
        return Attempt::Failed("first prompt cancelled");
    }
    if !eligible.load(Ordering::Acquire) {
        return Attempt::Wait(file);
    }
    let screen = match held.screen(terminal) {
        Ok(screen) => screen,
        Err(RunnerError::Gone | RunnerError::Unknown(_)) => {
            return Attempt::Failed("first prompt terminal disappeared");
        }
        Err(_) => return Attempt::Wait(file),
    };
    if check.read(&screen) != InputBox::Empty || !eligible.load(Ordering::Acquire) {
        return Attempt::Wait(file);
    }
    if held
        .feed()
        .latest(terminal)
        .is_some_and(|s| !matches!(s, Status::Between | Status::Unknown))
    {
        return Attempt::Wait(file);
    }
    let Ok(text) = file.read() else {
        return Attempt::Failed("cannot read or remove first prompt");
    };
    if cancelled.load(Ordering::Acquire) {
        return Attempt::Failed("first prompt cancelled");
    }
    match deliver::submit(
        held.as_ref(),
        terminal,
        &text,
        check,
        pauses,
        Vec::new(),
        true,
    ) {
        Ok(d) if d.how == deliver::How::Went => Attempt::Sent,
        _ => Attempt::Failed("first prompt refused or not confirmed"),
    }
}

impl Runners {
    /// Selects the private prompt directory and removes abandoned files once.
    pub fn prompt_dir(mut self, dir: PathBuf) -> Self {
        if let Err(error) = prompt::reclaim(&dir) {
            eprintln!("cannot clean first prompts in {}: {error}", dir.display());
        }
        self.prompt_dir = Some(dir);
        self
    }

    pub(super) fn first_due(
        &mut self,
        world: &World,
        next: &mut Next,
        events: &mut Vec<Event>,
        work: &mut Vec<Work>,
    ) {
        let mut failed = Vec::new();
        for (agent, pending) in &mut self.first {
            if pending.terminal.is_none() {
                continue;
            }
            let id = AgentId::new(agent.clone());
            if pending.cancelled.load(Ordering::Acquire)
                || world
                    .agents
                    .get(&id)
                    .is_some_and(|a| a.state == AgentState::Ended)
            {
                failed.push((agent.clone(), "terminal ended before first prompt"));
            } else if next.now >= pending.deadline {
                failed.push((agent.clone(), "no ready composer within 60 seconds"));
            } else if world.looks_after(&id) {
                let held = self.adapters[pending.runner].runner.clone();
                work.extend(pending.probe(agent, held, self.pauses, next));
            }
        }
        for (agent, why) in failed {
            if let Outcome::Later {
                events: failed,
                work: stop,
            } = self.fail_first(&agent, why, next.now)
            {
                events.extend(failed);
                work.push(stop);
            }
        }
    }

    pub(super) fn fail_first(&mut self, agent: &str, why: &str, now: u64) -> Outcome {
        let pending = &self.first[agent];
        pending.cancel();
        let runner = pending.runner;
        let terminal = pending.terminal.clone().expect("a started terminal");
        let seat = self.starting.remove(agent).flatten();
        self.started_here.remove(agent);
        self.cancelled_starts.remove(agent);
        remember_failure(
            &mut self.start_failed,
            (runner, pending.machine.clone(), seat),
            now,
            why,
        );
        Outcome::Later {
            events: vec![Event::AgentNotStarted {
                agent: AgentId::new(agent),
                why: why.into(),
            }],
            work: self.stop_work(agent, runner, terminal, Stop::Ended),
        }
    }

    pub(super) fn after_first(
        &mut self,
        agent: String,
        terminal: TerminalId,
        attempt: Attempt,
        world: &World,
        now: u64,
    ) -> Outcome {
        let Some(pending) = self.first.get_mut(&agent) else {
            return Outcome::done();
        };
        if pending.terminal.as_ref() != Some(&terminal) {
            return Outcome::done();
        }
        if pending.cancelled.load(Ordering::Acquire)
            || world
                .agents
                .get(&AgentId::new(&agent))
                .is_some_and(|a| a.state == AgentState::Ended)
        {
            return self.fail_first(&agent, "first prompt cancelled", now);
        }
        match attempt {
            Attempt::Wait(file) => {
                pending.file = Some(file);
                Outcome::done()
            }
            Attempt::Failed(why) => self.fail_first(&agent, why, now),
            Attempt::Sent => {
                let pending = self.first.remove(&agent).unwrap();
                self.after_start(
                    agent,
                    pending.runner,
                    pending.machine,
                    Ok((terminal, None)),
                    world,
                    now,
                )
            }
        }
    }
}
