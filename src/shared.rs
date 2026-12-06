//! The loop's side of a store shared with other daemons: the claims it
//! decides under ([`crate::claimer`] takes them), the pause once its
//! renewals have stopped, the events other daemons commit, applied once
//! each, and the refusal of a command about what another daemon holds.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use store::contract::{Cursor, Page};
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
            // JSON, as the store keeps every fact's body.
            body: Some(
                serde_json::json!({
                    "xid": self.followed_to.xid,
                    "position": self.followed_to.position,
                })
                .to_string(),
            ),
        });
    }

    /// Keeps, of `page`, read from where the reader stood at this daemon's
    /// last commit, each sync another daemon committed before this load of
    /// an issue this daemon writes. A project's claimant writes its issues'
    /// syncs, and the issue's holder writes the rows they change once it has
    /// followed them; one committed while the holder was stopped is in no row
    /// the load gave it, and the load's reader starts after it.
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

    /// Applies the syncs [`Shared::missed`] kept, in the order they were
    /// committed, as the loop applies another daemon's events; their rows go
    /// in the next commit.
    pub fn catch_up(&mut self, host: &mut Host) {
        // A sync holds the whole of what the tracker says of its issue, so the
        // last one of each issue is all its rows need.
        let mut last = BTreeMap::new();
        for f in std::mem::take(&mut self.missed) {
            if let Event::IssueSynced { issue, .. } = &f.event {
                last.insert(issue.clone(), f);
            }
        }
        let mut missed: Vec<_> = last.into_values().collect();
        missed.sort_by_key(|f| f.cursor);
        for f in missed {
            if let Err(why) = host.follow(f.at_ms, &f.event) {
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

    /// Drops at once the claim a commit refused for `why` names, when another
    /// daemon now holds it, as the claimer's next turn would: the daemon then
    /// writes nothing more of that stream instead of sending the refused rows
    /// again until that turn. Whether `why` named one.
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

    /// Applies each event of `page` another daemon committed, once: one this
    /// daemon committed, or one the load or an earlier page held, is passed
    /// over. An event this build cannot read pauses its project's work, or
    /// every project's for one under none, until the daemon is upgraded.
    ///
    /// A stream another daemon wrote is that daemon's until the claimer says
    /// otherwise, so this daemon writes none of its rows meanwhile.
    ///
    /// Gives the events it applied, so a follower of the view hears them as
    /// it hears this daemon's own ([`crate::daemon::tell`]).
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
                Stream::Global => host.world().projects.keys().cloned().collect(),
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

    /// Puts in `batch` the last number the loop has applied of each stream it
    /// writes, loaded or followed, which the store checks the stream is still
    /// at ([`temet_work_core::Batch::applied`]).
    pub fn mark(&self, batch: &mut temet_work_core::Batch) {
        for s in batch.writes() {
            let n = self.seqs.get(&s).copied().unwrap_or_default();
            batch.applied.insert(s, n);
        }
    }

    /// Takes the numbers a load after a failed commit gives, in place of what
    /// it held: the world is the load's, so an event it already holds is not
    /// applied again, and a database restored to lower numbers is not
    /// expected at the higher ones.
    pub fn loaded(&mut self, after: &AfterLoad) {
        self.seqs.clone_from(&after.seqs);
        // The commit that failed may have carried the last stamp.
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

    /// Why `command` from `sender` is refused here: it changes an issue
    /// another daemon holds, or what only the holder of the global stream
    /// changes. None for a sender the command is not for, such as a person's
    /// command without the person token: the loop's own check refuses it
    /// ([`World::admit`]) without naming any daemon.
    pub fn refusal(&self, world: &World, sender: &Sender, command: &Command) -> Option<String> {
        if world.admit(sender, command).is_err() {
            return None;
        }
        // A step is refused by the loop itself unless this daemon decides for
        // its issue, with the holder named ([`World::not_deciding`]): the one
        // test that also lapses its steps.
        let reads = matches!(
            command,
            Command::StartStep { .. }
                | Command::ChangeStep { .. }
                | Command::EndStep { .. }
                | Command::ImportSteps { .. }
                | Command::RenewSteps { .. }
                | Command::Issue { .. }
                | Command::Ci { .. }
                | Command::Change { .. }
                | Command::Notes { .. }
                | Command::Timeline { .. }
                | Command::Decisions { .. }
                | Command::Workflow { .. }
                | Command::Steps { .. }
        );
        if reads {
            return None;
        }
        // A stop is about its agent's issue.
        let stopped = match command {
            Command::Stop { agent } => world.agents.get(agent).and_then(|a| a.issue.as_ref()),
            _ => None,
        };
        if let Some(issue) = command.issue().or(stopped) {
            let on = Stream::Issue(issue.clone());
            if !world.writes(&on) {
                let holder = self.claims.others.get(&on).map_or("another daemon", |d| d);
                return Some(format!(
                    "{issue} is worked by {holder}, which holds its claim: send this to that \
                     daemon"
                ));
            }
        }
        let global = matches!(
            command,
            Command::Set { .. }
                | Command::Unset { .. }
                | Command::Hold
                | Command::Resume
                | Command::AddProject { .. }
                | Command::Write { .. }
                | Command::File { .. }
                | Command::Investigated { .. }
                | Command::Analysed { .. }
                | Command::OfferVariant { .. }
                | Command::OverturnVariant { .. }
        );
        if global && !world.writes(&Stream::Global) {
            let holder = self
                .claims
                .others
                .get(&Stream::Global)
                .map_or("another daemon", |d| d);
            return Some(format!(
                "settings, groups, holds and outside writes are {holder}'s, which holds the \
                 global claim: send this to that daemon"
            ));
        }
        None
    }
}

/// Whether the world passes over `event` when it follows it: a workflow set
/// older than the one kept, or a step, an import of an issue's steps, a
/// client's record or text, at a lower version than the world keeps, which no
/// follower of the view hears.
/// One that waits for its issue's rows is not yet in the world, and is
/// heard: it applies once they are read, as nothing newer is kept.
fn ignored(world: &World, event: &Event) -> bool {
    match event {
        Event::WorkflowSet { workflow } => world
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
        Event::RecordSet { record } => world
            .record(&record.project, &record.kind, &record.key)
            .is_some_and(|kept| kept.version > record.version),
        Event::RecordRemoved {
            project,
            kind,
            key,
            version,
            ..
        } => world
            .record(project, kind, key)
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
