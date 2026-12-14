//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::model::{
    ImportedStep, IssueStep, STEP_BODY_BYTES, STEP_LEASE_MS, STEP_ONCE_MS, STEP_SEAT_CHARS, Stage,
    StepRef, StepResult, WasStep,
};
use crate::reply::Reply;
use crate::stream::Stream;
use crate::world::World;

/// A step by its issue and number.
type Key = (IssueId, u32);

/// The lease of each open step on an issue this daemon decides for, by step and
/// by when it passes. Renewals change it in memory only, so a step's record keeps
/// the lease of its start or its last change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leases<K = Key> {
    until: BTreeMap<K, u64>,
    due: BTreeSet<(u64, K)>,
}

impl<K> Default for Leases<K> {
    fn default() -> Self {
        Self {
            until: BTreeMap::new(),
            due: BTreeSet::new(),
        }
    }
}

impl<K: Ord + Clone> Leases<K> {
    /// The lease of `key`, if it has one.
    pub fn of(&self, key: &K) -> Option<u64> {
        self.until.get(key).copied()
    }

    /// Moves the lease of `key` on to `until`, or keeps it when it runs
    /// later already.
    pub(crate) fn raise(&mut self, key: &K, until: u64) {
        let at = self.of(key).map_or(until, |kept| kept.max(until));
        self.set(key, at);
    }

    /// Sets the lease of `key` to `until`, earlier or later than it was.
    pub(crate) fn set(&mut self, key: &K, until: u64) {
        self.remove(key);
        self.until.insert(key.clone(), until);
        self.due.insert((until, key.clone()));
    }

    pub(crate) fn remove(&mut self, key: &K) {
        if let Some(at) = self.until.remove(key) {
            self.due.remove(&(at, key.clone()));
        }
    }

    /// The keys whose lease passed by `now_ms`, first passed first.
    pub(crate) fn passed(&self, now_ms: u64) -> impl Iterator<Item = &K> {
        self.due
            .iter()
            .take_while(move |(at, _)| *at <= now_ms)
            .map(|(_, k)| k)
    }

    /// When the next lease after `now_ms` passes.
    pub(crate) fn next_after(&self, now_ms: u64) -> Option<u64> {
        self.due.iter().map(|(at, _)| *at).find(|at| *at > now_ms)
    }

    /// Keeps only the leases of the keys `keep` is true for.
    pub(crate) fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        let gone: Vec<K> = self.until.keys().filter(|k| !keep(k)).cloned().collect();
        for k in &gone {
            self.remove(k);
        }
    }
}

/// What a `change_step` or `end_step` the loop takes does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// The step is kept as this.
    Kept(IssueStep),
    /// It changes nothing: the step is this already.
    Same(IssueStep),
}

/// Why `command` is refused from `by`: an agent may not start, change, end,
/// renew or import a step.
pub fn writer_refusal(by: Option<&AgentId>, command: &Command) -> Result<(), String> {
    match by {
        Some(by) => Err(format!(
            "{} is a person's or an outside client's: {by} is an agent",
            command.name()
        )),
        None => Ok(()),
    }
}

/// Why a `steps` read naming `issue` or `project` is refused: it names both
/// or neither.
pub fn read_refusal(issue: Option<&IssueId>, project: Option<&ProjectId>) -> Result<(), String> {
    match (issue, project) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (Some(_), Some(_)) => Err("steps takes an issue or a project, not both".into()),
        (None, None) => Err("steps needs an issue or a project".into()),
    }
}

/// Why `body` is refused: it takes more than [`STEP_BODY_BYTES`] as JSON.
fn body_refusal(body: &Map<String, Value>) -> Result<(), String> {
    let bytes = serde_json::to_string(body).map_or(0, |s| s.len());
    if bytes > STEP_BODY_BYTES {
        return Err(format!(
            "a step's body takes at most {STEP_BODY_BYTES} bytes as JSON, and this one takes \
             {bytes}"
        ));
    }
    Ok(())
}

/// Why `result` is refused: a note result names a note by its id, a uuid.
fn result_refusal(result: &StepResult) -> Result<(), String> {
    match result {
        StepResult::Note(id) if !crate::notes::is_uuid(id) => Err(format!(
            "a step's note result is the id of a note, a uuid, and {id} is not one"
        )),
        _ => Ok(()),
    }
}

/// Why `seat` is refused: one that is given is empty or takes more than
/// [`STEP_SEAT_CHARS`] characters.
pub fn seat_refusal(seat: Option<&str>) -> Result<(), String> {
    match seat {
        Some("") => Err("a step's seat, when it names one, is not empty".into()),
        Some(s) if s.chars().count() > STEP_SEAT_CHARS => Err(format!(
            "a step's seat takes at most {STEP_SEAT_CHARS} characters, and this one takes {}",
            s.chars().count()
        )),
        _ => Ok(()),
    }
}

/// Why an imported step `s` is refused: it names no stage, its seat is
/// refused, its result and its end do not agree, or its result or body is
/// refused.
fn imported_refusal(machine: &MachineId, s: &ImportedStep) -> Result<(), String> {
    if s.stage.is_empty() {
        return Err(format!(
            "step {} from {machine} names no stage: a step names the stage it ran",
            s.step
        ));
    }
    seat_refusal(s.seat.as_deref())
        .map_err(|why| format!("step {} from {machine}: {why}", s.step))?;
    if s.result.is_some() != s.ended_ms.is_some() {
        return Err(format!(
            "step {} from {machine} has {}: a step that ended has both, and one that runs neither",
            s.step,
            if s.result.is_some() {
                "a result and no end"
            } else {
                "an end and no result"
            }
        ));
    }
    if let Some(r) = &s.result {
        result_refusal(r)?;
    }
    body_refusal(&s.body)
}

/// Whether `a` and `b` are one step but for their version.
fn same_but_version(a: &IssueStep, b: &IssueStep) -> bool {
    let mut a = a.clone();
    a.version = b.version;
    a == *b
}

/// Why a change or an end with `expect` is refused: the step is no longer
/// at the version the client read.
fn version_refusal(kept: &IssueStep, expect: Option<u64>) -> Result<(), String> {
    if kept.by_loop.is_some() {
        return Err(format!(
            "step {} on {} belongs to the loop and ends with its agent or merge",
            kept.step, kept.issue
        ));
    }
    match expect {
        Some(expect) if expect != kept.version => Err(format!(
            "step {} of {} is at version {}, not {expect}",
            kept.step, kept.issue, kept.version
        )),
        _ => Ok(()),
    }
}

/// The words for a stage and its seat: `review` or `review, seat reviewer-2`.
fn stage_seat(stage: &str, seat: Option<&str>) -> String {
    match seat {
        Some(seat) => format!("{stage}, seat {seat}"),
        None => stage.to_string(),
    }
}

/// The name a refusal gives a step.
fn named(step: &IssueStep) -> String {
    format!(
        "step {} ({} on {}, {} on {})",
        step.step,
        stage_seat(&step.stage, step.seat.as_deref()),
        step.issue,
        match step.kind {
            crate::model::StepKind::Session => "a session",
            crate::model::StepKind::Command => "a command",
        },
        step.machine
    )
}

impl World {
    /// The issue's step numbered `step`, or why there is none.
    pub(crate) fn step_on(&self, issue: &IssueId, step: u32) -> Result<&IssueStep, String> {
        self.steps
            .get(&(issue.clone(), step))
            .ok_or_else(|| format!("there is no step {step} on {issue}"))
    }

    /// Why this daemon keeps no step of `issue`: it does not decide for it
    /// ([`World::decides`]), and who does when it knows. None when it does.
    pub fn not_deciding(&self, issue: &IssueId) -> Option<String> {
        let on = Stream::Issue(issue.clone());
        if self.holds_claim(&on) {
            return None;
        }
        self.not_holding(issue)
    }

    /// Whether this daemon keeps `issue`'s steps and their leases: it decides for
    /// the issue, or the issue is done and it writes its stream ([`World::writes`])
    /// with its work there not paused.
    pub(crate) fn keeps_steps(&self, issue: &IssueId) -> bool {
        let on = Stream::Issue(issue.clone());
        if self.holds_claim(&on) {
            return true;
        }
        let done = self
            .issues
            .get(issue)
            .is_some_and(|i| i.stage == Stage::Done);
        done && self.works_on(&issue.project) && self.writes(&on)
    }

    /// Whether this daemon's work on `project` goes on: nothing paused it,
    /// there or everywhere.
    pub(crate) fn works_on(&self, project: &ProjectId) -> bool {
        self.claims
            .as_ref()
            .is_none_or(|c| c.paused.is_none() && !c.paused_projects.contains_key(project))
    }

    /// The tracker read that a note, workflow set, or step change, end or import from `by`
    /// waits for when it names an issue this daemon never took in, of a project or area with
    /// a tracker. None for any other command, or when the world has the issue.
    pub fn unread_issue(&self, by: Option<&AgentId>, command: &Command) -> Option<Effect> {
        let (
            None,
            Command::Note { issue, .. }
            | Command::SetWorkflow { issue, .. }
            | Command::ChangeStep { issue, .. }
            | Command::EndStep { issue, .. }
            | Command::ImportSteps { issue, .. },
        ) = (by, command)
        else {
            return None;
        };
        let tracked = self
            .projects
            .get(&issue.project)
            .is_some_and(|p| !p.tracker.is_empty())
            || self
                .areas
                .get(&issue.project)
                .is_some_and(|a| !a.tracker.is_empty());
        let read = Effect::ReadIssue {
            issue: issue.clone(),
        };
        (tracked
            && !self.issues.contains_key(issue)
            && self.works_on(&issue.project)
            && self.acts_on(&read))
        .then_some(read)
    }

    /// Why this daemon keeps no step of `issue` ([`World::keeps_steps`]),
    /// and who does when it knows. None when it keeps them.
    fn not_keeping(&self, issue: &IssueId) -> Option<String> {
        if self.keeps_steps(issue) {
            return None;
        }
        if !self
            .issues
            .get(issue)
            .is_some_and(|i| i.stage == Stage::Done)
        {
            return self.not_deciding(issue);
        }
        let claims = self.claims.as_ref()?;
        let on = Stream::Issue(issue.clone());
        let paused = claims.paused.is_some() || claims.paused_projects.contains_key(&issue.project);
        let project = Stream::Project(issue.project.clone());
        match claims
            .others
            .get(&on)
            .or_else(|| claims.others.get(&project))
        {
            Some(holder) if !paused => Some(format!(
                "{issue} is worked by {holder}, which holds its claim: send this to that daemon"
            )),
            _ => self.not_holding(issue),
        }
    }

    /// Why this daemon holds no claim it would write `issue`'s steps under:
    /// its work is paused, the project's is, or who holds the issue.
    fn not_holding(&self, issue: &IssueId) -> Option<String> {
        let on = Stream::Issue(issue.clone());
        let claims = self.claims.as_ref()?;
        Some(if let Some(why) = &claims.paused {
            format!("this daemon decides nothing now ({why}), so it keeps no step of {issue}")
        } else if let Some(why) = claims.paused_projects.get(&issue.project) {
            format!(
                "this daemon has paused {}'s work ({why}), so it keeps no step of {issue}",
                issue.project
            )
        } else if let Some(holder) = claims.others.get(&on) {
            format!(
                "{issue} is worked by {holder}, which holds its claim: send this to that daemon"
            )
        } else {
            format!(
                "this daemon does not hold the claim on {issue}, so it keeps none of its steps: \
                 send this to the daemon that holds it"
            )
        })
    }

    /// Why a write of a step on `issue` from `by` is refused: an agent sent
    /// it, the daemon holds no such issue, or it does not decide for it.
    fn step_write_refusal(
        &self,
        by: Option<&AgentId>,
        command: &Command,
        issue: &IssueId,
    ) -> Result<(), String> {
        writer_refusal(by, command)?;
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        let history = i.stage == Stage::Done && !matches!(command, Command::StartStep { .. });
        match if history {
            self.not_keeping(issue)
        } else {
            self.not_deciding(issue)
        } {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// The lease of `step` as this daemon holds it: the one it renews in
    /// memory, or, for a step it holds none of, the one its record keeps.
    pub fn lease_of(&self, step: &IssueStep) -> Option<u64> {
        self.leases
            .of(&(step.issue.clone(), step.step))
            .or(step.until_ms)
    }

    /// `step` with the lease this daemon holds of it as its `until_ms`, as a
    /// `steps` reply gives it.
    pub fn held(&self, step: &IssueStep) -> IssueStep {
        let mut s = step.clone();
        if s.is_open() {
            s.until_ms = self.lease_of(step);
        }
        s
    }

    /// Whether `step` holds its stage at `now_ms`: it has no result and its
    /// lease has not passed.
    fn holds(&self, step: &IssueStep, now_ms: u64) -> bool {
        step.is_open() && self.lease_of(step).is_some_and(|until| until > now_ms)
    }

    /// The step a `start_step` from `by` starts now, or why it is refused.
    pub fn start_step(&self, by: Option<&AgentId>, command: &Command) -> Result<IssueStep, String> {
        let Command::StartStep {
            issue,
            stage,
            seat,
            kind,
            machine,
            body,
            again,
            expect,
            brief,
            runtime,
            model,
            effort,
            session,
            agent,
            base,
        } = command
        else {
            return Err(format!("{} is not start_step", command.name()));
        };
        if let Some(agent) = agent
            && !crate::replay::id_ok(agent)
        {
            return Err(format!(
                "a step's agent is 1 to 100 of A-Za-z0-9._:-, and {agent} is not"
            ));
        }
        if let Some(base) = base
            && !(matches!(base.len(), 40 | 64) && base.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(format!(
                "a step's base is a commit of 40 or 64 hex digits, and {base} is not"
            ));
        }
        self.step_write_refusal(by, command, issue)?;
        if stage.is_empty() {
            return Err("a step names the stage it runs".into());
        }
        seat_refusal(seat.as_deref())?;
        body_refusal(body)?;
        if let Some(brief) = brief
            && brief.len() > crate::records::TEXT_BYTES
        {
            return Err(format!(
                "a brief takes at most {} bytes, and this one takes {}",
                crate::records::TEXT_BYTES,
                brief.len()
            ));
        }
        for (what, value) in [
            ("runtime", runtime),
            ("model", model),
            ("effort", effort),
            ("session", session),
        ] {
            if let Some(value) = value
                && value.chars().count() > crate::records::NAME_CHARS
            {
                return Err(format!(
                    "a step's {what} takes at most {} characters",
                    crate::records::NAME_CHARS
                ));
            }
        }
        let now_ms = self.clock.now_ms;
        let of_stage = || {
            self.steps_on(issue)
                .filter(|s| s.stage == *stage && s.seat == *seat && s.kind == *kind)
        };
        let last = of_stage().map(|s| s.step).max().unwrap_or(0);
        if let Some(expect) = *expect
            && expect != last
        {
            return Err(format!(
                "the last step of stage {} on {issue}{} is {last}, not {expect}",
                stage_seat(stage, seat.as_deref()),
                match kind {
                    crate::model::StepKind::Session => "",
                    crate::model::StepKind::Command => ", of its command steps,",
                },
            ));
        }
        if let Some(running) = of_stage().find(|s| self.holds(s, now_ms)) {
            return Err(format!(
                "{} runs, and its lease holds until {}: a stage runs one step at a time",
                named(running),
                self.lease_of(running).unwrap_or_default()
            ));
        }
        if !again
            && let Some(last) = of_stage().max_by_key(|s| s.started_ms)
            && now_ms.saturating_sub(last.started_ms) < STEP_ONCE_MS
        {
            return Err(format!(
                "{} started under {} s ago: a person runs the stage again with again set",
                named(last),
                STEP_ONCE_MS / 1000
            ));
        }
        Ok(IssueStep {
            issue: issue.clone(),
            step: self.next_step_number(issue),
            stage: stage.clone(),
            seat: seat.clone(),
            kind: *kind,
            machine: machine.clone(),
            started_ms: now_ms,
            ended_ms: None,
            until_ms: Some(now_ms + STEP_LEASE_MS),
            result: None,
            version: 1,
            again: *again,
            was: None,
            body: body.clone(),
            brief: brief.as_deref().map(crate::records::text_key),
            runtime: runtime.clone(),
            model: model.clone(),
            effort: effort.clone(),
            session: session.clone(),
            base: base.clone().or_else(|| self.base_of(issue, None)),
            base_given: base.is_some(),
            agent: agent.clone(),
            issue_text: None,
            corpus: None,
            feedback: None,
            by_loop: None,
            outcome_sent: None,
        })
    }

    /// What a `change_step` from `by` makes of its step, or why it is
    /// refused.
    pub fn change_step(&self, by: Option<&AgentId>, command: &Command) -> Result<Changed, String> {
        let Command::ChangeStep {
            issue,
            step,
            set,
            expect,
        } = command
        else {
            return Err(format!("{} is not change_step", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        let kept = self.step_on(issue, *step)?;
        version_refusal(kept, *expect)?;
        let mut changed = kept.clone();
        for (k, v) in set {
            if v.is_null() {
                changed.body.remove(k);
            } else {
                changed.body.insert(k.clone(), v.clone());
            }
        }
        body_refusal(&changed.body)?;
        Ok(if changed == *kept {
            Changed::Same(changed)
        } else {
            changed.version += 1;
            Changed::Kept(changed)
        })
    }

    /// What an `end_step` from `by` makes of its step, or why it is refused:
    /// a step ended already ends again only with the same result, which
    /// changes nothing.
    pub fn end_step(&self, by: Option<&AgentId>, command: &Command) -> Result<Changed, String> {
        let Command::EndStep {
            issue,
            step,
            result,
            expect,
        } = command
        else {
            return Err(format!("{} is not end_step", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        result_refusal(result)?;
        let kept = self.step_on(issue, *step)?;
        version_refusal(kept, *expect)?;
        match &kept.result {
            Some(r) if r == result => Ok(Changed::Same(kept.clone())),
            Some(r) => Err(format!(
                "{} ended already, as {}",
                named(kept),
                serde_json::to_string(r).unwrap_or_default()
            )),
            None => {
                let mut ended = kept.clone();
                ended.ended_ms = Some(self.clock.now_ms.max(kept.started_ms));
                ended.result = Some(result.clone());
                ended.version += 1;
                Ok(Changed::Kept(ended))
            }
        }
    }

    /// Every step of `issue` once an `import_steps` from `by` is merged in, none when it changes
    /// nothing, or why it is refused. Before a step starts here the import replaces the last and numbers from 1;
    /// after, no number changes and new steps go last. A changed step gets a new version, an open one a lease from now.
    pub fn import_steps(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Option<Vec<IssueStep>>, String> {
        let Command::ImportSteps {
            issue,
            machine,
            steps,
        } = command
        else {
            return Err(format!("{} is not import_steps", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        for s in steps {
            imported_refusal(machine, s)?;
        }
        let before: Vec<IssueStep> = self.steps_on(issue).cloned().collect();
        let top = before.iter().map(|s| s.version).max().unwrap_or(0) + 1;
        let until = |s: &ImportedStep| {
            s.result.is_none().then(|| {
                before
                    .iter()
                    .find(|b| {
                        b.was
                            .as_ref()
                            .is_some_and(|w| w.machine == *machine && w.step == s.step)
                    })
                    .and_then(|b| b.until_ms)
                    .unwrap_or(self.clock.now_ms + STEP_LEASE_MS)
            })
        };
        let made = |s: &ImportedStep, number: u32| IssueStep {
            issue: issue.clone(),
            step: number,
            stage: s.stage.clone(),
            seat: s.seat.clone(),
            kind: s.kind,
            machine: machine.clone(),
            started_ms: s.started_ms,
            ended_ms: s.ended_ms,
            until_ms: until(s),
            result: s.result.clone(),
            version: top,
            again: false,
            was: Some(WasStep {
                machine: machine.clone(),
                step: s.step,
            }),
            body: s.body.clone(),
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            base: None,
            issue_text: None,
            corpus: None,
            feedback: None,
            by_loop: None,
            outcome_sent: None,
            agent: None,
            base_given: false,
        };
        let mut incoming: Vec<&ImportedStep> = steps.iter().collect();
        incoming.sort_by_key(|s| (s.started_ms, s.step));
        if before.iter().any(|s| s.was.is_none()) {
            let mut next = before.iter().map(|s| s.step).max().unwrap_or(0);
            let mut all = before.clone();
            for s in incoming {
                let had = before.iter().any(|b| {
                    b.was
                        .as_ref()
                        .is_some_and(|w| w.machine == *machine && w.step == s.step)
                });
                if !had {
                    next += 1;
                    all.push(made(s, next));
                }
            }
            return Ok((all.len() != before.len()).then_some(all));
        }
        let mut all: Vec<IssueStep> = before
            .iter()
            .filter(|s| s.was.as_ref().is_none_or(|w| w.machine != *machine))
            .cloned()
            .chain(incoming.into_iter().map(|s| made(s, s.step)))
            .collect();
        all.sort_by(|a, b| {
            let was = |s: &IssueStep| s.was.as_ref().map(|w| (w.machine.clone(), w.step));
            (a.started_ms, was(a)).cmp(&(b.started_ms, was(b)))
        });
        for (n, s) in all.iter_mut().enumerate() {
            s.step = u32::try_from(n + 1).unwrap_or(u32::MAX);
            s.version = match before.iter().find(|b| b.step == s.step) {
                Some(kept) if same_but_version(kept, s) => kept.version,
                _ => top,
            };
        }
        let same = all.len() == before.len() && all.iter().zip(&before).all(|(a, b)| a == b);
        Ok((!same).then_some(all))
    }

    /// Renews in memory the lease of each of `steps` that `machine` runs on an
    /// issue this daemon decides for, to [`STEP_LEASE_MS`] after `now_ms`, and says
    /// which it renewed and why not the others. Refused when it renews none.
    pub fn renew_steps(
        &mut self,
        now_ms: u64,
        machine: &MachineId,
        steps: &[StepRef],
    ) -> Result<String, String> {
        if steps.is_empty() {
            return Err("renew_steps names no step".into());
        }
        let mut renewed = Vec::new();
        let mut not = Vec::new();
        for r in steps {
            let key = (r.issue.clone(), r.step);
            if let Some(why) = self.not_keeping(&r.issue) {
                not.push(why);
                continue;
            }
            match self.steps.get(&key) {
                None => not.push(format!("there is no step {} on {}", r.step, r.issue)),
                Some(s) if s.by_loop.is_some() => {
                    not.push(format!(
                        "step {} on {} belongs to the loop",
                        r.step, r.issue
                    ));
                }
                Some(s) if !s.is_open() => {
                    not.push(format!("step {} on {} has ended", r.step, r.issue));
                }
                Some(s) if s.machine != *machine => not.push(format!(
                    "step {} on {} runs on {}",
                    r.step, r.issue, s.machine
                )),
                Some(_) => {
                    self.leases.raise(&key, now_ms + STEP_LEASE_MS);
                    renewed.push(format!("{} step {}", r.issue, r.step));
                }
            }
        }
        if renewed.is_empty() {
            return Err(format!("no step is renewed: {}", not.join("; ")));
        }
        let mut text = format!(
            "renewed until {}: {}",
            now_ms + STEP_LEASE_MS,
            renewed.join(", ")
        );
        for why in not {
            text.push_str("; ");
            text.push_str(&why);
        }
        Ok(text)
    }

    pub(crate) fn next_step_number(&self, issue: &IssueId) -> u32 {
        self.steps_on(issue).next_back().map_or(1, |s| s.step + 1)
    }

    pub(crate) fn recent_steps(
        &self,
        issue: &IssueId,
        before: Option<u32>,
        open: bool,
    ) -> Vec<IssueStep> {
        let mut page: Vec<_> = self
            .steps
            .range(
                (issue.clone(), 0)
                    ..=(
                        issue.clone(),
                        before.map_or(u32::MAX, |n| n.saturating_sub(1)),
                    ),
            )
            .rev()
            .filter(|(_, s)| !open || s.is_open())
            .take(20)
            .map(|(_, s)| self.held(s))
            .collect();
        page.reverse();
        page
    }

    /// The steps of `issue`, in order.
    pub fn steps_on<'a>(
        &'a self,
        issue: &'a IssueId,
    ) -> impl DoubleEndedIterator<Item = &'a IssueStep> + 'a {
        self.steps
            .range((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .map(|(_, s)| s)
    }

    /// The steps of `issue`, or of every issue of `project`, by issue and
    /// number, each with the lease this daemon holds of it; with `open`,
    /// only those with no result.
    pub fn steps_of(
        &self,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
        open: bool,
    ) -> Vec<IssueStep> {
        let all: Box<dyn Iterator<Item = &IssueStep>> = match issue {
            Some(i) => Box::new(self.steps_on(i)),
            None => Box::new(self.steps.values()),
        };
        all.filter(|s| project.is_none_or(|p| s.issue.project == *p))
            .filter(|s| !open || s.is_open())
            .map(|s| self.held(s))
            .collect()
    }

    /// The ended session steps whose session has not been read yet, on the
    /// issues this daemon keeps the steps of (`World::keeps_steps`).
    pub fn sessions_to_read(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.ended_sessions()
            .filter(|s| s.feedback.is_none())
            .filter(|s| self.keeps_steps(&s.issue))
    }

    /// The ended session steps of done issues whose outcome has not been
    /// sent yet, on the issues this daemon keeps the steps of.
    pub fn outcomes_to_send(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.ended_sessions()
            .filter(|s| s.outcome_sent.is_none())
            .filter(|s| {
                self.issues
                    .get(&s.issue)
                    .is_some_and(|i| i.stage == Stage::Done)
            })
            .filter(|s| self.keeps_steps(&s.issue))
    }

    /// The steps that ran a session, have its id and have ended.
    fn ended_sessions(&self) -> impl Iterator<Item = &IssueStep> + '_ {
        self.steps
            .values()
            .filter(|s| s.by_loop.is_none() && s.session.is_some() && !s.is_open())
    }

    pub(crate) fn stop_displaced_steps(
        &mut self,
        issue: &IssueId,
        change: &crate::model::StageMove,
        at: u64,
    ) {
        for (key, step) in self
            .steps
            .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
        {
            if step.is_open()
                && (change.reset.contains(&step.stage)
                    || change.skipped.contains_key(&step.stage)
                    || step
                        .by_loop
                        .as_ref()
                        .and_then(|s| s.agent.as_ref())
                        .is_some_and(|a| change.displaced.contains_key(a)))
            {
                step.finish_loop(at, Some(StepResult::Stopped(())));
                self.leases.remove(key);
            }
        }
    }

    pub(crate) fn record_step_rewind(&mut self, issue: &IssueId, stage: &str) {
        let previous = self
            .steps_on(issue)
            .rev()
            .find(|s| s.by_loop.is_none())
            .map(|s| s.step);
        if let Some(previous) = previous
            && let Some(item) = self.issues.get_mut(issue)
        {
            item.flow
                .get_or_insert_with(Default::default)
                .step_rewinds
                .entry(previous)
                .or_default()
                .insert(stage.to_owned());
        }
    }

    /// What came of `step`, from what the world holds of its issue: which run of
    /// its stage it was in, whether the stage ran again, how many steps each stage ran, a person
    /// ran again, or ended lost, stopped or failed, and the loop's own counts for a loop agent.
    pub fn step_outcome(&self, step: &IssueStep) -> crate::model::StepOutcome {
        let mut all: Vec<&IssueStep> = self
            .steps_on(&step.issue)
            .filter(|s| s.by_loop.is_none())
            .collect();
        all.sort_by_key(|s| (s.started_ms, s.step));
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let mut runs = 0u32;
        let mut this_run = 0u32;
        let mut later_run = false;
        let flow = self.issue_flow(&step.issue);
        let ancestors = flow.ancestors(&step.stage);
        let issue = self.issues.get(&step.issue);
        let rewinds = issue.and_then(|i| i.flow.as_ref()).map(|f| &f.step_rewinds);
        let mut new_visit = true;
        for s in &all {
            if s.stage == step.stage {
                if new_visit {
                    runs += 1;
                    later_run |= this_run != 0;
                }
                new_visit = false;
            } else if ancestors.contains(s.stage.as_str()) {
                new_visit = true;
            }
            if let Some(targets) = rewinds.and_then(|r| r.get(&s.step))
                && targets
                    .iter()
                    .any(|target| target == &step.stage || ancestors.contains(target.as_str()))
            {
                new_visit = true;
            }
            if s.step == step.step {
                this_run = runs;
            }
        }
        let mut stages = BTreeMap::new();
        for s in &all {
            *stages.entry(s.stage.clone()).or_insert(0u32) += 1;
        }
        crate::model::StepOutcome {
            issue: step.issue.clone(),
            step: step.step,
            stage: step.stage.clone(),
            seat: step.seat.clone(),
            result: step.result.clone(),
            stage_round: this_run,
            stage_ran_again: later_run,
            stages,
            run_again: count(all.iter().filter(|s| s.again).count()),
            unfinished: count(
                all.iter()
                    .filter(|s| {
                        matches!(
                            s.result,
                            Some(
                                StepResult::Lost(_)
                                    | StepResult::Stopped(_)
                                    | StepResult::Failed(_)
                            )
                        )
                    })
                    .count(),
            ),
            loop_counts: issue.filter(|i| i.started_by.is_some()).map(|i| {
                crate::model::LoopCounts {
                    merged: i.has_merged,
                    closed_by_loop: i.closed_by_loop,
                    review_rounds: i.rounds(),
                    send_backs: i.send_backs,
                    overturned: self.overturned_on(&step.issue),
                }
            }),
        }
    }

    /// Keeps what the read of a step's session found on the step, unless the
    /// step is gone or has one already. It changes no `version`: that counts
    /// the client's own changes.
    pub(crate) fn keep_feedback(
        &mut self,
        issue: &IssueId,
        step: u32,
        feedback: &crate::model::SessionFeedback,
    ) {
        if let Some(s) = self.steps.get_mut(&(issue.clone(), step))
            && s.feedback.is_none()
        {
            s.feedback = Some(feedback.clone());
        }
    }

    /// Keeps that a step's outcome was sent, unless the step is gone or has
    /// one already. It changes no `version`.
    pub(crate) fn keep_outcome_sent(
        &mut self,
        issue: &IssueId,
        step: u32,
        sent: &crate::model::OutcomeSent,
    ) {
        if let Some(s) = self.steps.get_mut(&(issue.clone(), step))
            && s.outcome_sent.is_none()
        {
            s.outcome_sent = Some(sent.clone());
        }
    }

    /// A [`Event::StepLost`] for each step whose lease has passed at
    /// `now_ms`, on an issue this daemon keeps the steps of.
    pub fn lapsed_steps(&self, now_ms: u64) -> Vec<Event> {
        self.leases
            .passed(now_ms)
            .filter_map(|k| self.steps.get(k))
            .filter(|s| s.is_open())
            .filter(|s| self.keeps_steps(&s.issue))
            .map(|s| {
                let mut lost = s.clone();
                lost.ended_ms = Some(now_ms.max(s.started_ms));
                lost.result = Some(StepResult::Lost(()));
                lost.version += 1;
                Event::StepLost { step: lost }
            })
            .collect()
    }

    /// When the next lease after `now_ms` passes, so the daemon is called
    /// then; `None` when no step runs under a lease.
    pub fn step_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.leases.next_after(now_ms)
    }

    /// Gives each open step on `issues` (every issue when none) whose steps this
    /// daemon keeps a lease of at least [`STEP_LEASE_MS`] from `now_ms`.
    pub fn raise_leases(&mut self, now_ms: u64, issues: Option<&BTreeSet<IssueId>>) {
        let keys: Vec<Key> = self
            .steps
            .values()
            .filter(|s| s.is_open() && s.until_ms.is_some())
            .filter(|s| issues.is_none_or(|i| i.contains(&s.issue)))
            .filter(|s| self.keeps_steps(&s.issue))
            .map(|s| (s.issue.clone(), s.step))
            .collect();
        for k in &keys {
            self.leases.raise(k, now_ms + STEP_LEASE_MS);
        }
    }

    /// Drops the lease of each step on an issue this daemon no longer keeps
    /// the steps of: its holder keeps it.
    pub fn drop_undecided_leases(&mut self) {
        let kept: BTreeSet<IssueId> = self
            .steps
            .keys()
            .map(|(i, _)| i)
            .filter(|i| self.keeps_steps(i))
            .cloned()
            .collect();
        self.leases.retain(|(i, _)| kept.contains(i));
    }

    /// The leases the steps' records give, for a world loaded from them.
    pub(crate) fn index_leases(&mut self) {
        self.leases = Leases::default();
        let keys: Vec<(Key, u64)> = self
            .steps
            .values()
            .filter(|s| s.is_open() && self.keeps_steps(&s.issue))
            .filter_map(|s| s.until_ms.map(|u| ((s.issue.clone(), s.step), u)))
            .collect();
        for (k, u) in &keys {
            self.leases.raise(k, *u);
        }
    }

    /// Gives a logged client start its number, shifting only steps derived from the log.
    pub(crate) fn reserve_logged_step(&mut self, event: &Event) {
        let Event::StepStarted { step } = event else {
            return;
        };
        let key = (step.issue.clone(), step.step);
        if step.by_loop.is_some() || !self.steps.get(&key).is_some_and(|s| s.by_loop.is_some()) {
            return;
        }
        let mut free = self.next_step_number(&step.issue);
        for n in (step.step..free).rev() {
            let key = (step.issue.clone(), n);
            if self.steps.get(&key).is_some_and(|s| s.by_loop.is_some())
                && let Some(mut shifted) = self.steps.remove(&key)
            {
                shifted.step = free;
                self.steps.insert((step.issue.clone(), free), shifted);
                free = n;
            }
        }
    }

    /// Keeps `step` as an event brings it, with its lease. The read of its session
    /// and the send of its outcome stay when the event's step has none.
    pub(crate) fn keep_step(&mut self, step: &IssueStep) {
        let key = (step.issue.clone(), step.step);
        let mut step = step.clone();
        if let Some(kept) = self.steps.get_mut(&key) {
            if let Some(run) = &mut kept.by_loop {
                if !run.stale
                    && step
                        .by_loop
                        .as_ref()
                        .is_some_and(|s| s.stale && s.agent == run.agent)
                {
                    run.stale = true;
                    kept.version += 1;
                }
                return;
            }
            if step.feedback.is_none() {
                step.feedback.clone_from(&kept.feedback);
            }
            if step.outcome_sent.is_none() {
                step.outcome_sent.clone_from(&kept.outcome_sent);
            }
        }
        let step = &step;
        match step.until_ms {
            Some(until) if step.is_open() && self.keeps_steps(&step.issue) => {
                self.leases.raise(&key, until);
            }
            _ => self.leases.remove(&key),
        }
        self.steps.insert(key, step.clone());
        self.keep_start_texts(
            &step.issue,
            step.brief.iter().chain(&step.issue_text).cloned(),
        );
        if let Some(corpus) = &step.corpus {
            let at_ms = self.clock.now_ms;
            for file in corpus.files().filter(|f| f.kept) {
                self.keep_text_mark(&step.issue.project, &file.key(), 1, at_ms);
            }
        }
    }

    /// Keeps every step of `issue` as an import gave them, each open step's lease
    /// moving with it to its new number.
    pub(crate) fn keep_imported(&mut self, issue: &IssueId, steps: &[IssueStep]) {
        let held: Vec<(Option<WasStep>, u32, u64)> = self
            .steps_on(issue)
            .filter_map(|s| {
                let lease = self.leases.of(&(issue.clone(), s.step))?;
                Some((s.was.clone(), s.step, lease))
            })
            .collect();
        self.steps.retain(|(i, _), _| i != issue);
        self.leases.retain(|(i, _)| i != issue);
        for s in steps {
            self.keep_step(s);
            let key = (issue.clone(), s.step);
            if self.leases.of(&key).is_none() {
                continue;
            }
            let kept = held.iter().find(|(was, n, _)| match (&s.was, was) {
                (Some(now), Some(before)) => now == before,
                (None, None) => *n == s.step,
                _ => false,
            });
            if let Some((_, _, lease)) = kept {
                self.leases.raise(&key, *lease);
            }
        }
    }
}

impl crate::Host {
    /// The answer to a step command from `by`: the steps a write wrote as kept, or every step of an
    /// import's issue; none for another command. A write on an issue whose events wait for its rows
    /// is refused. The error stops the daemon: an event could not be logged.
    pub fn step_command(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Option<Result<Reply, String>> {
        let refused = |why| {
            Some(Ok(Reply::Refused {
                conflict: None,
                why,
            }))
        };
        self.raise_leases(now_ms);
        let issue = match command {
            Command::Steps {
                issue,
                project,
                before,
                open,
            } => {
                return Some(Ok(match read_refusal(issue.as_ref(), project.as_ref()) {
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                    Ok(()) => match (issue, before) {
                        (Some(i), Some(_)) => Reply::Steps {
                            steps: self.world().recent_steps(i, *before, *open),
                        },
                        (None, Some(_)) => Reply::Refused {
                            conflict: None,
                            why: "before needs one issue".into(),
                        },
                        (_, None) => Reply::Steps {
                            steps: self
                                .world()
                                .steps_of(issue.as_ref(), project.as_ref(), *open),
                        },
                    },
                }));
            }
            Command::RenewSteps { machine, steps } => {
                let renewed = writer_refusal(by, command)
                    .and_then(|()| self.renew_steps(now_ms, machine, steps));
                return Some(Ok(match renewed {
                    Ok(text) => Reply::Done { text },
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                }));
            }
            Command::StartStep { issue, .. }
            | Command::ChangeStep { issue, .. }
            | Command::EndStep { issue, .. }
            | Command::ImportSteps { issue, .. } => issue.clone(),
            _ => return None,
        };
        if let Some(why) = self.rows_wait(by, command) {
            return refused(why);
        }
        let mut events = match self.world().events(by, command) {
            Ok(events) => events,
            Err(why) => return refused(why),
        };
        if let Command::StartStep {
            brief, issue: on, ..
        } = command
        {
            let mut texts = Vec::new();
            if let Some(brief) = brief {
                texts.push((crate::records::text_key(brief), brief.clone()));
            }
            let kept = self.issue_text_kept(on);
            for event in &mut events {
                if let Event::StepStarted { step } = event {
                    step.issue_text = kept.as_ref().map(|(key, _)| key.clone());
                }
            }
            texts.extend(kept);
            self.put_texts(&on.project.clone(), texts, now_ms);
        }
        let number = match command {
            Command::ChangeStep { step, .. } | Command::EndStep { step, .. } => Some(*step),
            Command::StartStep { .. } => events.iter().find_map(|e| match e {
                Event::StepStarted { step } => Some(step.step),
                _ => None,
            }),
            _ => None,
        };
        let mut reads = Vec::new();
        for event in events {
            if let Event::StepStarted { step } = &event
                && let Some(runtime) = &step.runtime
            {
                reads.push(Effect::ReadCorpus {
                    ask: Box::new(crate::corpus::Ask {
                        subject: crate::corpus::Subject::Step {
                            issue: step.issue.clone(),
                            step: step.step,
                        },
                        project: step.issue.project.clone(),
                        runtime: runtime.clone(),
                        machine: step.machine.clone(),
                        env: Vec::new(),
                        folder: None,
                        base: step.base.clone(),
                    }),
                });
            }
            if let Err(why) = self.handle(now_ms, event) {
                return Some(Err(why));
            }
        }
        if let Err(why) = self.run_effects(now_ms, reads) {
            return Some(Err(why));
        }
        let w = self.world();
        Some(Ok(Reply::Steps {
            steps: w
                .steps_on(&issue)
                .filter(|s| number.is_none_or(|n| s.step == n))
                .map(|s| w.held(s))
                .collect(),
        }))
    }
}

#[cfg(test)]
#[path = "steps_tests.rs"]
pub(crate) mod tests;
