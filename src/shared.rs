//! The loop's side of a store shared with other daemons: the claims it decides under
//! ([`crate::claimer`]), the events other daemons commit, applied once each, and the
//! refusal of a command about what another daemon holds.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use store::contract::{Cursor, Page};
use temet_work_core::schedule::Verb;
use temet_work_core::{AfterLoad, Claims, Command, Event, Fact, Host, Sender, Stream, World};
use tokio::sync::watch;

use crate::claimer::{Claimer, PAUSE_AFTER_MS, Wants};

/// Where the loop lists that it decides nothing because its renewals stopped.
pub const CLAIMS_PROBLEM: &str = "claims";

/// Where the loop lists an event its build cannot read.
pub const UNREAD_PROBLEM: &str = "unread events";

/// The kind of the fact, keyed by the daemon's name, that says where its
/// reader of other daemons' events stood at its last commit
/// ([`Shared::stamp`]).
pub const FOLLOWED: &str = "followed";

/// What the loop keeps of the store it shares.
pub struct Shared {
    /// The claimer, until the writer takes it with the wants it reads.
    claimer: Option<(Claimer, watch::Receiver<Wants>)>,
    /// When the last renewal that succeeded returned, on `clock`.
    renewed: Arc<AtomicU64>,
    clock: fn() -> u64,
    /// What the daemon holds, as the claimer last said, and what pauses it.
    claims: Claims,
    /// Each stream's last number applied, so an event is applied once.
    seqs: BTreeMap<Stream, u64>,
    /// Where the reader of other daemons' events starts.
    from: u64,
    wants: watch::Sender<Wants>,
    /// Where the reader stands: every event before it is applied.
    followed_to: Cursor,
    /// Where it stood at the last commit's [`Shared::stamp`].
    stamped: Option<Cursor>,
    /// The syncs another daemon committed of issues this daemon writes, which
    /// its rows may not hold ([`Shared::catch_up`]).
    missed: Vec<store::contract::Followed>,
}

impl Shared {
    /// The loop's side, with `claimer`'s first claims and where the load
    /// left the events (`after`); `world` is what the daemon loaded.
    pub fn new(claimer: Claimer, claims: Claims, after: AfterLoad, world: &World) -> Self {
        let (wants, rx) = watch::channel(Wants::of(world));
        Self {
            renewed: claimer.renewed(),
            clock: claimer.clock(),
            claimer: Some((claimer, rx)),
            claims,
            seqs: after.seqs,
            from: after.xid,
            wants,
            followed_to: Cursor {
                xid: after.xid,
                position: 0,
            },
            stamped: None,
            missed: Vec::new(),
        }
    }

    /// Where this daemon's reader stood at its last commit before this
    /// start, from the facts its load gave: the syncs committed after that
    /// are the ones its rows may not hold.
    pub fn last_followed(daemon: &str, facts: &[Fact]) -> Option<Cursor> {
        let body = facts
            .iter()
            .find(|f| f.kind == FOLLOWED && f.key == daemon)?
            .body
            .as_ref()?;
        let at: serde_json::Value = serde_json::from_str(body).ok()?;
        Some(Cursor {
            xid: at.get("xid")?.as_u64()?,
            position: at.get("position")?.as_u64()?,
        })
    }

    /// Adds to `facts` where the reader stands, when it has moved since the
    /// last commit: the rows a commit writes hold every event before it.
    pub fn stamp(&mut self, facts: &mut Vec<Fact>) {
        if self.stamped == Some(self.followed_to) || self.claims.daemon.is_empty() {
            return;
        }
        self.stamped = Some(self.followed_to);
        facts.push(Fact {
            kind: FOLLOWED.into(),
            key: self.claims.daemon.clone(),
            body: Some(
                serde_json::json!({
                    "xid": self.followed_to.xid,
                    "position": self.followed_to.position,
                })
                .to_string(),
            ),
        });
    }

    /// Keeps, of `page`, read from where the reader stood at this daemon's last commit,
    /// each sync another daemon committed before this load of an issue this daemon
    /// writes.
    pub fn missed(&mut self, world: &World, page: Page) {
        for f in page.events {
            let loaded = self.seqs.get(&f.stream).copied().unwrap_or_default();
            let Event::IssueSynced { issue, .. } = &f.event else {
                continue;
            };
            if f.seq <= loaded
                && f.daemon != self.claims.daemon
                && world.writes(&Stream::Issue(issue.clone()))
            {
                self.missed.push(f);
            }
        }
    }

    /// Applies the syncs [`Shared::missed`] kept, in the order they were committed, without
    /// counting them again ([`Host::catch_up`]). Their rows go in the next commit.
    pub fn catch_up(&mut self, host: &mut Host) {
        let mut missed = std::mem::take(&mut self.missed);
        missed.sort_by_key(|f| f.cursor);
        for f in missed {
            if let Err(why) = host.catch_up(f.at_ms, &f.event) {
                host.set_problem("follow", Some(why));
            }
        }
    }

    /// The claims the loop decides under now.
    pub fn claims(&self) -> &Claims {
        &self.claims
    }

    /// The claimer and the wants it reads, for the writer, once.
    pub fn take_claimer(&mut self) -> Option<(Claimer, watch::Receiver<Wants>)> {
        self.claimer.take()
    }

    /// Where the reader of other daemons' events starts.
    pub fn from(&self) -> Cursor {
        Cursor {
            xid: self.from,
            position: 0,
        }
    }

    /// Pauses the daemon once no renewal has succeeded for
    /// [`PAUSE_AFTER_MS`], before its claims lapse, and lets it go on after
    /// the next one; lists why while it is paused.
    pub fn check_pause(&mut self, host: &mut Host) {
        let since = (self.clock)().saturating_sub(self.renewed.load(Ordering::SeqCst));
        let paused = (since > PAUSE_AFTER_MS).then(|| {
            format!(
                "no renewal of this daemon's claims has succeeded for {} s, so another daemon may \
                 take them over: it starts and merges nothing until a renewal succeeds",
                since / 1000
            )
        });
        if paused != self.claims.paused {
            self.claims.paused.clone_from(&paused);
            host.set_claims(Some(self.claims.clone()));
            host.set_problem(CLAIMS_PROBLEM, paused);
        }
    }

    /// Drops at once the claim that `why`, a commit's refusal, names when another
    /// daemon now holds it, and says whether `why` named one.
    pub fn refused(&mut self, host: &mut Host, why: &str) -> bool {
        let Some(on) = store::contract::refused_on(why) else {
            return false;
        };
        let mut claims = self.claims.clone();
        match &on {
            Stream::Global => claims.global = false,
            Stream::Project(p) => {
                claims.projects.remove(p);
            }
            Stream::Issue(i) => {
                claims.issues.remove(i);
            }
            Stream::Origin(_) => claims.origin = false,
        }
        claims
            .others
            .entry(on)
            .or_insert_with(|| "another daemon".into());
        self.claimed(host, claims);
        true
    }

    /// Takes `claims` from the claimer, keeping what pauses the daemon.
    pub fn claimed(&mut self, host: &mut Host, mut claims: Claims) {
        claims.paused = self.claims.paused.take();
        claims.paused_projects = std::mem::take(&mut self.claims.paused_projects);
        self.claims = claims;
        host.set_claims(Some(self.claims.clone()));
    }

    /// Applies once each event of `page` another daemon committed, and gives the
    /// events it applied. An event this build cannot read pauses its project's work, or
    /// every project's for one under none, until the daemon is upgraded.
    pub fn followed(&mut self, host: &mut Host, page: Page) -> Vec<Event> {
        self.followed_to = self.followed_to.max(page.next);
        let mut learned = false;
        let mut applied = Vec::new();
        for f in page.events {
            let last = self.seqs.entry(f.stream.clone()).or_default();
            if f.seq <= *last {
                continue;
            }
            *last = f.seq;
            if f.daemon == self.claims.daemon || f.daemon.is_empty() {
                continue;
            }
            let mine = match &f.stream {
                Stream::Global => self.claims.global,
                Stream::Project(p) => self.claims.projects.contains(p),
                Stream::Issue(i) => self.claims.issues.contains(i),
                Stream::Origin(daemon) => *daemon == self.claims.daemon,
            };
            if !mine && !self.claims.others.contains_key(&f.stream) {
                self.claims
                    .others
                    .insert(f.stream.clone(), f.daemon.clone());
                learned = true;
            }
            match host.follow(f.at_ms, &f.event) {
                Ok(_) if ignored(host.world(), &f.event) => {}
                Ok(_) => applied.push(f.event),
                Err(why) => host.set_problem("follow", Some(why)),
            }
        }
        if learned {
            host.set_claims(Some(self.claims.clone()));
        }
        if let Some(u) = page.unread {
            let projects: Vec<_> = match &u.stream {
                Stream::Global | Stream::Origin(_) => {
                    host.world().projects.keys().cloned().collect()
                }
                Stream::Project(p) => vec![p.clone()],
                Stream::Issue(i) => vec![i.project.clone()],
            };
            let why = format!(
                "another daemon kept an event of kind {} on {} that this build cannot read \
                 ({}): its work is paused until this daemon is upgraded",
                u.kind, u.stream, u.why
            );
            for p in projects {
                self.claims.paused_projects.insert(p, why.clone());
            }
            host.set_claims(Some(self.claims.clone()));
            host.set_problem(UNREAD_PROBLEM, Some(why));
        }
        applied
    }

    /// Marks the last number the loop applied for each stream the commit checks.
    pub fn mark(&self, batch: &mut temet_work_core::Batch) {
        for s in batch.guarded_streams() {
            let n = self.seqs.get(&s).copied().unwrap_or_default();
            batch.applied.insert(s, n);
        }
    }

    /// Takes the numbers a load after a failed commit gives, in place of what it held.
    pub fn loaded(&mut self, after: &AfterLoad) {
        self.seqs.clone_from(&after.seqs);
        self.stamped = None;
    }

    /// Tells the claimer what the world now holds to claim.
    pub fn want(&self, world: &World) {
        let now = Wants::of(world);
        self.wants.send_if_modified(|w| {
            let changed = *w != now;
            if changed {
                *w = now;
            }
            changed
        });
    }

    /// Why `command` from `sender` is refused here: it changes an issue another daemon
    /// holds, or what only the holder of the global stream changes. None for a sender
    /// the command is not for, which [`temet_work_core::sender::admit`] refuses.
    pub fn refusal(&self, world: &World, sender: &Sender, command: &Command) -> Option<String> {
        if temet_work_core::sender::admit(world, sender, command).is_err() {
            return None;
        }
        let reads = matches!(
            command,
            Command::Version { .. }
                | Command::StartStep { .. }
                | Command::ChangeStep { .. }
                | Command::EndStep { .. }
                | Command::ImportSteps { .. }
                | Command::RenewSteps { .. }
                | Command::Issue { .. }
                | Command::Ci { .. }
                | Command::Change { .. }
                | Command::Notes { .. }
                | Command::Questions { .. }
                | Command::NotesAsRead { .. }
                | Command::Changes { .. }
                | Command::Timeline { .. }
                | Command::Runs { .. }
                | Command::Merged { .. }
                | Command::Scores { .. }
                | Command::Experiments
                | Command::Notices { .. }
                | Command::Decisions { .. }
                | Command::Cases { .. }
                | Command::Offerings
                | Command::Preview { .. }
                | Command::BriefParts { .. }
                | Command::PreviewWorkflow { .. }
                | Command::Workflow { .. }
                | Command::Steps { .. }
                | Command::Called { .. }
                | Command::Points { .. }
        );
        if reads {
            return None;
        }
        if let Command::Schedule { project, verb } = command
            && let Verb::Run { .. } | Verb::Switch { .. } = verb
        {
            return temet_work_core::schedule::schedule_holder_refusal(world, project);
        }
        if let Command::ApplyWorkflow { members, .. } = command {
            return members
                .iter()
                .find_map(|m| temet_work_core::workflow::workflow_claim_refusal(world, &m.issue));
        }
        let stopped = match command {
            Command::ResumeAgent { agent, .. } | Command::Stop { agent } => {
                world.agents.get(agent).and_then(|a| a.issue.as_ref())
            }
            _ => None,
        };
        if let Some(issue) = command.issue().or(stopped) {
            let on = Stream::Issue(issue.clone());
            if matches!(command, Command::StartStage { .. }) && !world.decides(&on) {
                return Some(temet_work_core::workflow::START_CLAIM.into());
            }
            if !world.writes(&on) {
                let holder = self.claims.others.get(&on).map_or("another daemon", |d| d);
                return Some(format!(
                    "{issue} is worked by {holder}, which holds its claim: send this to that \
                     daemon"
                ));
            }
        }
        if let Command::ReadTracker { project }
        | Command::BuildCases { project }
        | Command::Warm { project, .. }
        | Command::Emit { project, .. }
        | Command::PauseProject { project }
        | Command::StartProject { project }
        | Command::RunMilestone { project, .. }
        | Command::PauseMilestone { project, .. }
        | Command::ResumeMilestone { project, .. }
        | Command::StopMilestone { project, .. }
        | Command::CancelMilestoneAt { project, .. } = command
        {
            let on = Stream::Project(project.clone());
            if !world.writes(&on) {
                let holder = self.claims.others.get(&on).map_or("another daemon", |d| d);
                return Some(format!(
                    "{project} is worked by {holder}, which holds its claim: send this to that \
                     daemon"
                ));
            }
        }
        if let Command::DismissNotice { id, .. } = command {
            let (on, _) = temet_work_core::notice::shown_notice(world, id)?;
            if !world.writes(on) {
                let holder = match on {
                    Stream::Origin(daemon) => daemon.as_str(),
                    _ => self.claims.others.get(on).map_or("another daemon", |d| d),
                };
                return Some(format!(
                    "the notice {id} is {holder}'s, which keeps it: send this to that daemon"
                ));
            }
            return None;
        }
        let global = matches!(
            command,
            Command::Set { .. }
                | Command::Unset { .. }
                | Command::Hold
                | Command::Resume
                | Command::Write { .. }
                | Command::File { part_of: None, .. }
                | Command::Investigated { .. }
                | Command::Offer { .. }
                | Command::Analysed { .. }
                | Command::OverturnOffering { .. }
        );
        if global && !world.writes(&Stream::Global) {
            let holder = self
                .claims
                .others
                .get(&Stream::Global)
                .map_or("another daemon", |d| d);
            return Some(format!(
                "settings, holds and outside writes are {holder}'s, which holds the global claim: \
                 send this to that daemon"
            ));
        }
        None
    }
}

/// Whether the world passes over `event` when it follows it: a workflow set, step,
/// step import, record or text older than the one the world keeps. One that waits for
/// its issue's rows is not passed over.
fn ignored(world: &World, event: &Event) -> bool {
    match event {
        Event::WorkflowSet { workflow } | Event::WorkflowRenamed { workflow, .. } => world
            .workflows
            .get(&workflow.issue)
            .is_some_and(|kept| kept.at_ms > workflow.at_ms),
        Event::StepStarted { step }
        | Event::StepChanged { step }
        | Event::StepEnded { step }
        | Event::StepLost { step } => world
            .steps
            .get(&(step.issue.clone(), step.step))
            .is_some_and(|kept| kept.version > step.version),
        Event::StepsImported { issue, steps } => {
            let top = steps.iter().map(|s| s.version).max().unwrap_or(0);
            world.steps_on(issue).any(|kept| kept.version > top)
        }
        Event::RecordSet { record } => {
            temet_work_core::records::record(world, &record.project, &record.kind, &record.key)
                .is_some_and(|kept| kept.version > record.version)
        }
        Event::RecordRemoved {
            project,
            kind,
            key,
            version,
            ..
        } => temet_work_core::records::record(world, project, kind, key)
            .is_some_and(|kept| kept.version > *version),
        Event::TextKept {
            project,
            key,
            version,
            ..
        } => world
            .text_mark(project, key)
            .is_some_and(|kept| kept.version > *version),
        _ => false,
    }
}
