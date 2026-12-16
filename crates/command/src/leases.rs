//! A project's client leases: a lock an outside client takes on a project under
//! a `kind` and `key` of its own, so that one process at a time does what the
//! lease is for. Each new holder gets the next epoch and names it to renew.

pub use temet_work_model::leases::{LeaseKey, Terms, Took};
use temet_work_model::leases::{chars_refusal, named, names_refusal, term_refusal};

use crate::command::Command;
use crate::ids::{AgentId, ProjectId};
use crate::model::ClientLease;
use crate::steps::writer_refusal;
use crate::stream::Stream;
use crate::world::World;

/// Why this daemon keeps no lease of `project`, and who does when it
/// knows; none when it keeps them, or there is no such project.
pub fn lease_refusal(world: &World, project: &ProjectId) -> Result<(), String> {
    if !world.projects.contains_key(project) && !world.areas.contains_key(project) {
        return Err(format!("there is no project {project}"));
    }
    if world.keeps_leases(project) {
        return Ok(());
    }
    let Some(claims) = world.claims.as_ref() else {
        return Ok(());
    };
    Err(if let Some(why) = &claims.paused {
        format!("this daemon decides nothing now ({why}), so it keeps no lease of {project}")
    } else if let Some(why) = claims.paused_projects.get(project) {
        format!("this daemon has paused {project}'s work ({why}), so it keeps none of its leases")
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
pub fn term_of(world: &World, lease: &ClientLease) -> u64 {
    let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
    world.lease_terms.of(&key).unwrap_or(lease.until_ms)
}

/// Whether `lease` has a holder whose term has not passed at `now_ms`.
pub fn lease_holds(world: &World, lease: &ClientLease, now_ms: u64) -> bool {
    lease.holder.is_some() && term_of(world, lease) > now_ms
}

/// What a `take_lease` from `by` does, or why it is refused.
pub fn take_lease(world: &World, by: Option<&AgentId>, command: &Command) -> Result<Took, String> {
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
    if world.projects.get(project).is_some_and(|p| p.leaving) {
        return Err(format!(
            "{project} is being removed from the configuration, so it takes no lease"
        ));
    }
    lease_refusal(world, project)?;
    let now_ms = world.clock.now_ms;
    let until_ms = now_ms + for_ms;
    let last = world
        .client_leases
        .get(&(project.clone(), kind.clone(), key.clone()));
    match last {
        Some(l) if lease_holds(world, l, now_ms) => match &l.holder {
            Some(h) if h == holder => Ok(Took::Again(ClientLease {
                until_ms,
                ..l.clone()
            })),
            Some(h) => Err(format!(
                "the lease {} of {project} is held by {} pid {} until {}",
                l.named(),
                h.machine,
                h.pid,
                term_of(world, l)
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
fn lease_at<'w>(
    world: &'w World,
    project: &ProjectId,
    kind: &str,
    key: &str,
    epoch: u64,
) -> Result<&'w ClientLease, String> {
    let lease = world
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
    world: &World,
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
    lease_refusal(world, project)?;
    let lease = lease_at(world, project, kind, key, *epoch)?;
    let now_ms = world.clock.now_ms;
    if lease.holder.is_none() {
        return Err(format!(
            "the lease {} of {project} was given or lapsed at {}: take it again",
            named(kind, key),
            lease.until_ms
        ));
    }
    if !lease_holds(world, lease, now_ms) {
        return Err(format!(
            "the lease {} of {project} lapsed at {}: take it again",
            named(kind, key),
            term_of(world, lease)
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
    world: &World,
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
    lease_refusal(world, project)?;
    let lease = lease_at(world, project, kind, key, *epoch)?;
    Ok(lease.holder.is_some().then(|| ClientLease {
        holder: None,
        until_ms: world.clock.now_ms,
        ..lease.clone()
    }))
}
