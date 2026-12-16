//! A project's client leases: a lock an outside client takes on a project under
//! a `kind` and `key` of its own, so that one process at a time does what the
//! lease is for. Each new holder gets the next epoch and names it to renew.

use crate::ids::ProjectId;
use crate::model::{ClientLease, LEASE_MOST_MS, LEASE_NAME_CHARS};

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
pub fn named(kind: &str, key: &str) -> String {
    if key.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}/{key}")
    }
}

/// Why a lease's kind or key is refused: the kind is empty, either is longer
/// than [`LEASE_NAME_CHARS`], or has a character other than `A-Za-z0-9._/@:-`.
pub fn names_refusal(kind: &str, key: &str) -> Result<(), String> {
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
pub fn chars_refusal(what: &str, name: &str) -> Result<(), String> {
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
pub fn term_refusal(for_ms: u64) -> Result<(), String> {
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
