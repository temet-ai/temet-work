//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

use crate::command::Commands as _;
pub use temet_work_model::steps::Leases;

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

/// Why this daemon keeps no step of `issue`: it does not decide for it
/// ([`World::decides`]), and who does when it knows. None when it does.
pub fn not_deciding(world: &World, issue: &IssueId) -> Option<String> {
    let on = Stream::Issue(issue.clone());
    if world.holds_claim(&on) {
        return None;
    }
    not_holding(world, issue)
}

/// Why this daemon keeps no step of `issue` ([`World::keeps_steps`]),
/// and who does when it knows. None when it keeps them.
fn not_keeping(world: &World, issue: &IssueId) -> Option<String> {
    if world.keeps_steps(issue) {
        return None;
    }
    if !world
        .issues
        .get(issue)
        .is_some_and(|i| i.stage == Stage::Done)
    {
        return not_deciding(world, issue);
    }
    let claims = world.claims.as_ref()?;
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
        _ => not_holding(world, issue),
    }
}

/// Why this daemon holds no claim it would write `issue`'s steps under:
/// its work is paused, the project's is, or who holds the issue.
fn not_holding(world: &World, issue: &IssueId) -> Option<String> {
    let on = Stream::Issue(issue.clone());
    let claims = world.claims.as_ref()?;
    Some(if let Some(why) = &claims.paused {
        format!("this daemon decides nothing now ({why}), so it keeps no step of {issue}")
    } else if let Some(why) = claims.paused_projects.get(&issue.project) {
        format!(
            "this daemon has paused {}'s work ({why}), so it keeps no step of {issue}",
            issue.project
        )
    } else if let Some(holder) = claims.others.get(&on) {
        format!("{issue} is worked by {holder}, which holds its claim: send this to that daemon")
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
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
    issue: &IssueId,
) -> Result<(), String> {
    writer_refusal(by, command)?;
    let Some(i) = world.issues.get(issue) else {
        return Err(format!("there is no issue {issue}"));
    };
    let history = i.stage == Stage::Done && !matches!(command, Command::StartStep { .. });
    match if history {
        not_keeping(world, issue)
    } else {
        not_deciding(world, issue)
    } {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// Whether `step` holds its stage at `now_ms`: it has no result and its
/// lease has not passed.
fn holds(world: &World, step: &IssueStep, now_ms: u64) -> bool {
    step.is_open() && world.lease_of(step).is_some_and(|until| until > now_ms)
}

/// The step a `start_step` from `by` starts now, or why it is refused.
pub fn start_step(
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
) -> Result<IssueStep, String> {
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
    step_write_refusal(world, by, command, issue)?;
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
    let now_ms = world.clock.now_ms;
    let of_stage = || {
        world
            .steps_on(issue)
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
    if let Some(running) = of_stage().find(|s| holds(world, s, now_ms)) {
        return Err(format!(
            "{} runs, and its lease holds until {}: a stage runs one step at a time",
            named(running),
            world.lease_of(running).unwrap_or_default()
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
        step: world.next_step_number(issue),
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
        base: base
            .clone()
            .or_else(|| crate::setup::base_of(world, issue, None)),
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
pub fn change_step(
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
) -> Result<Changed, String> {
    let Command::ChangeStep {
        issue,
        step,
        set,
        expect,
    } = command
    else {
        return Err(format!("{} is not change_step", command.name()));
    };
    step_write_refusal(world, by, command, issue)?;
    let kept = world.step_on(issue, *step)?;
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
pub fn end_step(world: &World, by: Option<&AgentId>, command: &Command) -> Result<Changed, String> {
    let Command::EndStep {
        issue,
        step,
        result,
        expect,
    } = command
    else {
        return Err(format!("{} is not end_step", command.name()));
    };
    step_write_refusal(world, by, command, issue)?;
    result_refusal(result)?;
    let kept = world.step_on(issue, *step)?;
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
            ended.ended_ms = Some(world.clock.now_ms.max(kept.started_ms));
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
    world: &World,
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
    step_write_refusal(world, by, command, issue)?;
    for s in steps {
        imported_refusal(machine, s)?;
    }
    let before: Vec<IssueStep> = world.steps_on(issue).cloned().collect();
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
                .unwrap_or(world.clock.now_ms + STEP_LEASE_MS)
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
    world: &mut World,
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
        if let Some(why) = not_keeping(world, &r.issue) {
            not.push(why);
            continue;
        }
        match world.steps.get(&key) {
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
                world.leases.raise(&key, now_ms + STEP_LEASE_MS);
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
