//! A project's client leases: a lock an outside client takes on a project,
//! under a name and key of its own (`kind` and `key`), so that one process on
//! one machine at a time does what the lease is for. The core reads neither
//! name. A person or an outside client takes, renews and gives a lease;
//! anyone may read them.
//!
//! A take is granted when the lease is free, lapsed, or held by the same
//! holder already, and refused, naming its holder, otherwise. Each new holder
//! gets the next epoch, which is never used again, and names it to renew or
//! give the lease, so a holder that lost it cannot renew the next one's.
//!
//! A holder renews its lease (`renew_lease`), which makes no event and writes
//! nothing: the daemon that keeps the project's leases holds the term in
//! memory ([`Terms`]) and ends a lease whose term passed
//! ([`World::lapsed_leases`]). A daemon that loads, or comes to keep a
//! project's leases, cannot know the renewals another daemon took, so it first
//! gives each held lease there a whole term from then
//! ([`World::raise_client_leases`]).
//!
//! The daemon that writes the project's stream ([`World::writes`]), with its
//! work there not paused, keeps the project's leases ([`World::keeps_leases`]).

use std::collections::BTreeSet;

use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, ProjectId};
use crate::model::{ClientLease, LEASE_MOST_MS, LEASE_NAME_CHARS};
use crate::reply::Reply;
use crate::steps::writer_refusal;
use crate::stream::Stream;
use crate::world::World;

/// A lease's project, kind and key.
pub type LeaseKey = (ProjectId, String, String);

/// When each held lease lapses, by its key.
pub type Terms = crate::steps::Leases<LeaseKey>;

/// What a `take_lease` the world grants does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Took {
    /// A new holder takes it, at the next epoch.
    New(ClientLease),
    /// Its holder takes it again: the same epoch, with a new term.
    Again(ClientLease),
}

impl ClientLease {
    /// The name the lease goes by in a reply or a log line: its kind, and its
    /// key after a `/` when it has one.
    pub fn named(&self) -> String {
        named(&self.kind, &self.key)
    }
}

/// The name a lease goes by in a reply: its kind, and its key after a `/`.
fn named(kind: &str, key: &str) -> String {
    if key.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}/{key}")
    }
}

/// Why a lease's kind or key is refused: the kind is empty, either is longer
/// than [`LEASE_NAME_CHARS`], or has a character other than `A-Za-z0-9._/@:-`.
fn names_refusal(kind: &str, key: &str) -> Result<(), String> {
    if kind.is_empty() {
        return Err("a lease names its kind".into());
    }
    for (what, name) in [("kind", kind), ("key", key)] {
        chars_refusal(what, name)?;
    }
    Ok(())
}

/// Why `name`, a lease's `what`, is refused: it is longer than
/// [`LEASE_NAME_CHARS`], or has a character other than `A-Za-z0-9._/@:-`.
fn chars_refusal(what: &str, name: &str) -> Result<(), String> {
    let allowed =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '@' | ':' | '-');
    if name.chars().count() > LEASE_NAME_CHARS {
        return Err(format!(
            "a lease's {what} takes at most {LEASE_NAME_CHARS} characters"
        ));
    }
    if let Some(c) = name.chars().find(|c| !allowed(*c)) {
        return Err(format!(
            "a lease's {what} takes only A-Za-z0-9._/@:- , not {c:?}"
        ));
    }
    Ok(())
}

/// Why a term of `for_ms` is refused: it is none, or longer than
/// [`LEASE_MOST_MS`].
fn term_refusal(for_ms: u64) -> Result<(), String> {
    if for_ms == 0 {
        return Err("a lease is taken or renewed for more than 0 ms".into());
    }
    if for_ms > LEASE_MOST_MS {
        return Err(format!(
            "a lease is taken or renewed for at most {LEASE_MOST_MS} ms, not {for_ms}"
        ));
    }
    Ok(())
}

impl World {
    /// Whether this daemon keeps `project`'s leases: it writes the project's
    /// stream, and its work there is not paused.
    pub fn keeps_leases(&self, project: &ProjectId) -> bool {
        self.writes(&Stream::Project(project.clone())) && self.works_on(project)
    }

    /// Why this daemon keeps no lease of `project`, and who does when it
    /// knows; none when it keeps them, or there is no such project.
    fn lease_refusal(&self, project: &ProjectId) -> Result<(), String> {
        if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
            return Err(format!("there is no project {project}"));
        }
        if self.keeps_leases(project) {
            return Ok(());
        }
        let Some(claims) = self.claims.as_ref() else {
            return Ok(());
        };
        Err(if let Some(why) = &claims.paused {
            format!("this daemon decides nothing now ({why}), so it keeps no lease of {project}")
        } else if let Some(why) = claims.paused_projects.get(project) {
            format!(
                "this daemon has paused {project}'s work ({why}), so it keeps none of its leases"
            )
        } else if let Some(holder) = claims.others.get(&Stream::Project(project.clone())) {
            format!(
                "{project}'s leases are kept by {holder}, which holds its claim: send this to \
                 that daemon"
            )
        } else {
            format!(
                "this daemon does not hold the claim on {project}, so it keeps none of its \
                 leases: send this to the daemon that holds it"
            )
        })
    }

    /// When `lease` lapses: the term this daemon holds of it in memory, or
    /// its record's.
    fn term_of(&self, lease: &ClientLease) -> u64 {
        let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
        self.lease_terms.of(&key).unwrap_or(lease.until_ms)
    }

    /// Whether `lease` has a holder whose term has not passed at `now_ms`.
    fn lease_holds(&self, lease: &ClientLease, now_ms: u64) -> bool {
        lease.holder.is_some() && self.term_of(lease) > now_ms
    }

    /// What a `take_lease` from `by` does, or why it is refused.
    pub fn take_lease(&self, by: Option<&AgentId>, command: &Command) -> Result<Took, String> {
        let Command::TakeLease {
            project,
            kind,
            key,
            holder,
            for_ms,
        } = command
        else {
            return Err(format!("{} is not take_lease", command.name()));
        };
        writer_refusal(by, command)?;
        names_refusal(kind, key)?;
        term_refusal(*for_ms)?;
        if holder.machine.0.is_empty() {
            return Err("a lease's holder names its machine".into());
        }
        chars_refusal("holder's machine", &holder.machine.0)?;
        if self.projects.get(project).is_some_and(|p| p.leaving) {
            return Err(format!(
                "{project} is being removed from the configuration, so it takes no lease"
            ));
        }
        self.lease_refusal(project)?;
        let now_ms = self.clock.now_ms;
        let until_ms = now_ms + for_ms;
        let last = self
            .client_leases
            .get(&(project.clone(), kind.clone(), key.clone()));
        match last {
            Some(l) if self.lease_holds(l, now_ms) => match &l.holder {
                Some(h) if h == holder => Ok(Took::Again(ClientLease {
                    until_ms,
                    ..l.clone()
                })),
                Some(h) => Err(format!(
                    "the lease {} of {project} is held by {} pid {} until {}",
                    l.named(),
                    h.machine,
                    h.pid,
                    self.term_of(l)
                )),
                None => unreachable!("a lease that holds has a holder"),
            },
            _ => Ok(Took::New(ClientLease {
                project: project.clone(),
                kind: kind.clone(),
                key: key.clone(),
                holder: Some(holder.clone()),
                epoch: last.map_or(0, |l| l.epoch) + 1,
                until_ms,
            })),
        }
    }

    /// The lease `project`, `kind` and `key` name, at `epoch`, or why a
    /// renewal or give of it is refused: there is none, or it is at another.
    fn lease_at(
        &self,
        project: &ProjectId,
        kind: &str,
        key: &str,
        epoch: u64,
    ) -> Result<&ClientLease, String> {
        let lease = self
            .client_leases
            .get(&(project.clone(), kind.to_string(), key.to_string()))
            .ok_or_else(|| format!("there is no lease {} of {project}", named(kind, key)))?;
        if lease.epoch != epoch {
            return Err(format!(
                "the lease {} of {project} is at epoch {}, not {epoch}",
                named(kind, key),
                lease.epoch
            ));
        }
        Ok(lease)
    }

    /// The lease a `renew_lease` from `by` keeps, with its new term, or why
    /// it is refused.
    pub fn renew_lease(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<ClientLease, String> {
        let Command::RenewLease {
            project,
            kind,
            key,
            epoch,
            for_ms,
        } = command
        else {
            return Err(format!("{} is not renew_lease", command.name()));
        };
        writer_refusal(by, command)?;
        names_refusal(kind, key)?;
        term_refusal(*for_ms)?;
        self.lease_refusal(project)?;
        let lease = self.lease_at(project, kind, key, *epoch)?;
        let now_ms = self.clock.now_ms;
        if lease.holder.is_none() {
            return Err(format!(
                "the lease {} of {project} was given or lapsed at {}: take it again",
                named(kind, key),
                lease.until_ms
            ));
        }
        if !self.lease_holds(lease, now_ms) {
            return Err(format!(
                "the lease {} of {project} lapsed at {}: take it again",
                named(kind, key),
                self.term_of(lease)
            ));
        }
        Ok(ClientLease {
            until_ms: now_ms + for_ms,
            ..lease.clone()
        })
    }

    /// The lease a `give_lease` from `by` gives, with no holder, or none when
    /// it was given or lapsed already; or why it is refused.
    pub fn give_lease(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Option<ClientLease>, String> {
        let Command::GiveLease {
            project,
            kind,
            key,
            epoch,
        } = command
        else {
            return Err(format!("{} is not give_lease", command.name()));
        };
        writer_refusal(by, command)?;
        names_refusal(kind, key)?;
        self.lease_refusal(project)?;
        let lease = self.lease_at(project, kind, key, *epoch)?;
        Ok(lease.holder.is_some().then(|| ClientLease {
            holder: None,
            until_ms: self.clock.now_ms,
            ..lease.clone()
        }))
    }

    /// `project`'s held leases, by kind and key, each with the term this
    /// daemon holds of it; or why it is refused: this daemon does not keep
    /// them, so the terms are in another's memory.
    pub fn leases_of(&self, project: &ProjectId) -> Result<Vec<ClientLease>, String> {
        self.lease_refusal(project)?;
        let now_ms = self.clock.now_ms;
        let from = (project.clone(), String::new(), String::new());
        Ok(self
            .client_leases
            .range(from..)
            .take_while(|((p, _, _), _)| p == project)
            .map(|(_, l)| l)
            .filter(|l| self.lease_holds(l, now_ms))
            .map(|l| ClientLease {
                until_ms: self.term_of(l),
                ..l.clone()
            })
            .collect())
    }

    /// Moves the term of `lease`, which its holder took again or renewed, to
    /// its `until_ms`, in memory only.
    pub fn set_lease_term(&mut self, lease: &ClientLease) {
        let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
        self.lease_terms.set(&key, lease.until_ms);
    }

    /// A [`Event::LeaseLapsed`] for each held lease whose term passed at
    /// `now_ms`, on a project this daemon keeps the leases of.
    pub fn lapsed_leases(&self, now_ms: u64) -> Vec<Event> {
        self.lease_terms
            .passed(now_ms)
            .filter_map(|k| self.client_leases.get(k).map(|l| (k, l)))
            .filter(|(_, l)| l.holder.is_some() && self.keeps_leases(&l.project))
            .map(|(k, l)| Event::LeaseLapsed {
                lease: ClientLease {
                    holder: None,
                    until_ms: self.lease_terms.of(k).unwrap_or(l.until_ms),
                    ..l.clone()
                },
            })
            .collect()
    }

    /// When the next lease term after `now_ms` passes, so the daemon is called
    /// then; `None` when no lease is held.
    pub fn lease_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.lease_terms.next_after(now_ms)
    }

    /// Gives each held lease on `projects` (every project when none) that
    /// this daemon keeps the leases of a term of at least [`LEASE_MOST_MS`]
    /// from `now_ms`: the renewals another daemon, or this one before it
    /// stopped, took were kept in its memory alone, and the record keeps no
    /// term its holder asked for.
    pub fn raise_client_leases(&mut self, now_ms: u64, projects: Option<&BTreeSet<ProjectId>>) {
        let keys: Vec<LeaseKey> = self
            .client_leases
            .iter()
            .filter(|(_, l)| l.holder.is_some())
            .filter(|(_, l)| projects.is_none_or(|p| p.contains(&l.project)))
            .filter(|(_, l)| self.keeps_leases(&l.project))
            .map(|(k, _)| k.clone())
            .collect();
        for k in &keys {
            self.lease_terms.raise(k, now_ms + LEASE_MOST_MS);
        }
    }

    /// Drops the term of each lease on a project this daemon no longer keeps
    /// the leases of: their keeper holds them.
    pub fn drop_unkept_lease_terms(&mut self) {
        let kept: BTreeSet<ProjectId> = self
            .client_leases
            .keys()
            .map(|(p, _, _)| p)
            .filter(|p| self.keeps_leases(p))
            .cloned()
            .collect();
        self.lease_terms.retain(|(p, _, _)| kept.contains(p));
    }

    /// The terms the leases' records give, for a world loaded from them.
    pub(crate) fn index_client_leases(&mut self) {
        self.lease_terms = Terms::default();
        let held: Vec<(LeaseKey, u64)> = self
            .client_leases
            .iter()
            .filter(|(_, l)| l.holder.is_some() && self.keeps_leases(&l.project))
            .map(|(k, l)| (k.clone(), l.until_ms))
            .collect();
        for (k, u) in &held {
            self.lease_terms.set(k, *u);
        }
    }

    /// Keeps `lease` as an event brings it, with its term when it is held
    /// on a project this daemon keeps the leases of.
    pub(crate) fn keep_lease(&mut self, lease: &ClientLease) {
        let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
        if lease.holder.is_some() && self.keeps_leases(&lease.project) {
            self.lease_terms.set(&key, lease.until_ms);
        } else {
            self.lease_terms.remove(&key);
        }
        self.client_leases.insert(key, lease.clone());
    }
}

impl crate::Host {
    /// The daemon's answer to a lease command from `by` (`take_lease`,
    /// `renew_lease`, `give_lease` and `leases`), or none for another
    /// command. A take or a renewal answers the lease with its term, a give
    /// `done`. Each lease whose term passed is ended first, so a watcher hears
    /// the lapse before the take that follows it. The error stops the daemon:
    /// an event could not be logged.
    pub fn lease_command(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Option<Result<Reply, String>> {
        if !matches!(
            command,
            Command::TakeLease { .. }
                | Command::RenewLease { .. }
                | Command::GiveLease { .. }
                | Command::Leases { .. }
        ) {
            return None;
        }
        self.at_least(now_ms);
        if let Err(why) = self.lapse_leases(now_ms) {
            return Some(Err(why));
        }
        let one = |lease| Reply::Leases {
            leases: vec![lease],
        };
        let refused = |why| Some(Ok(Reply::Refused { why }));
        Some(Ok(match command {
            Command::Leases { project } => match self.world().leases_of(project) {
                Ok(leases) => Reply::Leases { leases },
                Err(why) => return refused(why),
            },
            Command::TakeLease { .. } => match self.world().take_lease(by, command) {
                Err(why) => return refused(why),
                Ok(Took::Again(lease)) => {
                    self.world_mut().set_lease_term(&lease);
                    one(lease)
                }
                Ok(Took::New(lease)) => {
                    if let Err(why) = self.handle(
                        now_ms,
                        Event::LeaseTaken {
                            lease: lease.clone(),
                        },
                    ) {
                        return Some(Err(why));
                    }
                    one(lease)
                }
            },
            Command::RenewLease { .. } => match self.world().renew_lease(by, command) {
                Err(why) => return refused(why),
                Ok(lease) => {
                    self.world_mut().set_lease_term(&lease);
                    one(lease)
                }
            },
            Command::GiveLease {
                project, kind, key, ..
            } => match self.world().give_lease(by, command) {
                Err(why) => return refused(why),
                Ok(None) => Reply::Done {
                    text: format!(
                        "the lease {} of {project} is given already",
                        named(kind, key)
                    ),
                },
                Ok(Some(lease)) => {
                    if let Err(why) = self.handle(now_ms, Event::LeaseGiven { lease }) {
                        return Some(Err(why));
                    }
                    Reply::Done {
                        text: format!("the lease {} of {project} is given", named(kind, key)),
                    }
                }
            },
            _ => return None,
        }))
    }
}

#[cfg(test)]
#[path = "leases_tests.rs"]
mod tests;
