//! Accounts kept in separate config folders, and which one an agent starts
//! under: the first account the `account` setting lists for its runtime and
//! machine.

/// The setting that lists the accounts an agent may start under.
pub const ACCOUNT: &str = "account";

/// The runtime an `account.<runtime>` key lists the accounts of.
pub fn account_runtime(key: &str) -> Option<&str> {
    key.strip_prefix("account.").filter(|r| !r.is_empty())
}

/// The names in an `account` value: separated by commas, each trimmed, the
/// empty ones left out.
pub fn names(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

/// Which account an agent about to start runs under ([`World::account_pick`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The daemon's own sign-in: no `account` value is set, or none of the
    /// accounts it lists is of the agent's runtime on the agent's machine.
    Own,
    /// The first listed account of the agent's runtime and machine.
    Take(String),
}
