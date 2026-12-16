//! Checks that fail on a repository's default branch as well as on a pull
//! request: the issue waits ([`crate::model::MainRed`]) and one issue is filed
//! for the check.

/// Who files the issue for a red default branch.
pub const FILER: &str = "daemon";
