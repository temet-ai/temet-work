//! A project's client leases: a lock an outside client takes on a project under
//! a `kind` and `key` of its own, so that one process at a time does what the
//! lease is for. Each new holder gets the next epoch and names it to renew.

pub use temet_work_command::leases::{give_lease, renew_lease, take_lease};
use temet_work_command::leases::{lease_holds, lease_refusal, term_of};

use temet_work_model::leases::named;
pub use temet_work_model::leases::{LeaseKey, Terms, Took};

use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, ProjectId};
use crate::model::ClientLease;
use crate::reply::Reply;
use crate::world::World;

/// `project`'s held leases, by kind and key, each with the term this
/// daemon holds of it; or why it is refused: this daemon does not keep
/// them, so the terms are in another's memory.
pub fn leases_of(world: &World, project: &ProjectId) -> Result<Vec<ClientLease>, String> {
    lease_refusal(world, project)?;
    let now_ms = world.clock.now_ms;
    let from = (project.clone(), String::new(), String::new());
    Ok(world
        .client_leases
        .range(from..)
        .take_while(|((p, _, _), _)| p == project)
        .map(|(_, l)| l)
        .filter(|l| lease_holds(world, l, now_ms))
        .map(|l| ClientLease {
            until_ms: term_of(world, l),
            ..l.clone()
        })
        .collect())
}

impl crate::Host {
    /// The daemon's answer to a lease command from `by`, or none for another
    /// command; each lease whose term passed is ended first. The error stops the
    /// daemon: an event could not be logged.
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
        let refused = |why| {
            Some(Ok(Reply::Refused {
                conflict: None,
                why,
            }))
        };
        Some(Ok(match command {
            Command::Leases { project } => match leases_of(self.world(), project) {
                Ok(leases) => Reply::Leases { leases },
                Err(why) => return refused(why),
            },
            Command::TakeLease { .. } => match take_lease(self.world(), by, command) {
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
            Command::RenewLease { .. } => match renew_lease(self.world(), by, command) {
                Err(why) => return refused(why),
                Ok(lease) => {
                    self.world_mut().set_lease_term(&lease);
                    one(lease)
                }
            },
            Command::GiveLease {
                project, kind, key, ..
            } => match give_lease(self.world(), by, command) {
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
