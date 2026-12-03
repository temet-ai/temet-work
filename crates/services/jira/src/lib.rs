//! Jira Cloud as a tracker.

#[cfg(feature = "tracker")]
pub mod tracker;

#[cfg(any(all(test, feature = "tracker"), feature = "fixture"))]
pub mod fixture;
