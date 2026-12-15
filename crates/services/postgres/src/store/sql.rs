//! Every statement the store sends, each a named file under `sql/`, with its
//! columns listed. A test runs each one against PostgreSQL.

/// Keeps a run of batches in one statement.
pub const COMMIT: &str = include_str!("../../sql/commit.sql");
/// Sends a commit's notifications once it has committed.
pub const NOTIFY: &str = include_str!("../../sql/notify.sql");
/// Every kept object.
pub const LOAD: &str = include_str!("../../sql/load.sql");
/// Events after a cursor, of every kind.
pub const EVENTS_AFTER: &str = include_str!("../../sql/events_after.sql");
/// Events after a cursor, of some kinds.
pub const EVENTS_AFTER_KINDS: &str = include_str!("../../sql/events_after_kinds.sql");
/// Takes one claim.
pub const CLAIM: &str = include_str!("../../sql/claim.sql");
/// Takes the claim on the next ready issue.
pub const CLAIM_NEXT: &str = include_str!("../../sql/claim_next.sql");
/// Takes over a lapsed claim as seen.
pub const TAKE_OVER: &str = include_str!("../../sql/take_over.sql");
/// Lists every claim held.
pub const CLAIMS: &str = include_str!("../../sql/claims.sql");
/// Renews the claims a daemon holds.
pub const RENEW: &str = include_str!("../../sql/renew.sql");
/// Ends the lease of claims a daemon holds.
pub const RELEASE: &str = include_str!("../../sql/release.sql");

/// The issue of one agent, including an ended agent.
pub const AGENT_ISSUE: &str = include_str!("../../sql/agent_issue.sql");

/// One issue's rows, done or not.
pub const ISSUE: &str = include_str!("../../sql/issue.sql");
/// Deletes a thousand state changes of agents of issues done long enough ago.
pub const PRUNE_AGENT_CHANGES: &str = include_str!("../../sql/prune_agent_changes.sql");
/// Deletes a thousand writes finished long enough ago.
pub const PRUNE_WRITES: &str = include_str!("../../sql/prune_writes.sql");
/// What each statement has cost, from `pg_stat_statements`.
pub const STATEMENTS: &str = include_str!("../../sql/statements.sql");
/// Whether the store holds any event.
pub const ANY_EVENT: &str = include_str!("../../sql/any_event.sql");
/// A statement that does nothing, timed as a round trip.
pub const ROUND_TRIP: &str = include_str!("../../sql/round_trip.sql");

/// The notes on one issue, a page at a time.
pub const NOTES: &str = include_str!("../../sql/notes.sql");
/// The notes whose words match, newest first, a page at a time.
pub const SEARCH_NOTES: &str = include_str!("../../sql/search_notes.sql");
/// Repository changes after a project's public cursor.
pub const REPOSITORY_CHANGES: &str = include_str!("../../sql/repository_changes.sql");
/// The newest repository changes of one kind in a project.
pub const RECENT_CHANGES: &str = include_str!("../../sql/recent_changes.sql");
/// One issue's events, a page at a time.
pub const TIMELINE: &str = include_str!("../../sql/timeline.sql");
/// One issue's events before a cursor, newest first.
pub const TIMELINE_BEFORE: &str = include_str!("../../sql/timeline_before.sql");
/// The rows one issue's runs are built from.
pub const RUNS: &str = include_str!("../../sql/runs.sql");
/// One issue's decisions, a page at a time.
pub const DECISIONS: &str = include_str!("../../sql/decisions.sql");
/// One kind of a project's client records, newest write first, a page at a
/// time.
pub const RECORDS: &str = include_str!("../../sql/records.sql");
/// One client text, whole.
pub const TEXT: &str = include_str!("../../sql/text.sql");
/// One project's eval cases, each without its diff and text.
pub const CASES: &str = include_str!("../../sql/cases.sql");
/// One eval case, whole, with its issue's plan, rounds, rulings and review
/// notes.
pub const CASE: &str = include_str!("../../sql/case.sql");

/// Each statement by its file's name.
pub const ALL: &[(&str, &str)] = &[
    ("notes", NOTES),
    ("search_notes", SEARCH_NOTES),
    ("repository_changes", REPOSITORY_CHANGES),
    ("recent_changes", RECENT_CHANGES),
    ("timeline", TIMELINE),
    ("timeline_before", TIMELINE_BEFORE),
    ("runs", RUNS),
    ("decisions", DECISIONS),
    ("records", RECORDS),
    ("text", TEXT),
    ("cases", CASES),
    ("case", CASE),
    ("issue", ISSUE),
    ("agent_issue", AGENT_ISSUE),
    ("prune_agent_changes", PRUNE_AGENT_CHANGES),
    ("prune_writes", PRUNE_WRITES),
    ("statements", STATEMENTS),
    ("any_event", ANY_EVENT),
    ("round_trip", ROUND_TRIP),
    ("commit", COMMIT),
    ("notify", NOTIFY),
    ("load", LOAD),
    ("events_after", EVENTS_AFTER),
    ("events_after_kinds", EVENTS_AFTER_KINDS),
    ("claim", CLAIM),
    ("claim_next", CLAIM_NEXT),
    ("renew", RENEW),
    ("release", RELEASE),
    ("take_over", TAKE_OVER),
    ("claims", CLAIMS),
];
