//! The contract every mirror service runs: the same steps against the fake in
//! this crate and against each service in this repository, on a stand-in for
//! the service that holds one open issue and one open pull request that can
//! merge.

use temet_work_core::work::block_on;
use temet_work_core::write::{Write, Written};

use crate::{After, Mirror};

/// What a service's tests supply so the contract can drive it.
pub trait Harness {
    /// The repository, `OWNER/NAME`, as the service is asked for it.
    fn repo(&self) -> String;

    /// An open issue of the repository.
    fn issue(&self) -> u64;

    /// An open pull request of the repository that can merge.
    fn pull(&self) -> u64;

    /// Has the stand-in make the next write and then send no answer, as a
    /// write whose answer timed out after it reached the service.
    fn lose_next_answer(&mut self);

    /// How many writes reached the stand-in so far.
    fn writes(&self) -> usize;
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

/// Runs the contract. Returns the first step that failed, in words.
pub fn check(mirror: &dyn Mirror, harness: &mut dyn Harness) -> Result<(), String> {
    let repo = harness.repo();
    let state = block_on(mirror.state(&repo)).map_err(|f| format!("the state: {}", f.why))?;
    for key in [
        "repo",
        "url",
        "read_at_ms",
        "following",
        "default_branch",
        "branches",
        "checks",
        "milestones",
        "issues",
        "closed",
        "pulls",
        "labels",
    ] {
        ensure(state.get(key).is_some(), &format!("the state has no {key}"))?;
    }
    ensure(
        state.get("pending").is_none(),
        "the service gave pending, which is the part's",
    )?;

    // A new issue is made once and is in the next state.
    let first = Write::Issue {
        title: "The Watch needs a new kettle".into(),
        body: "Nobby broke it.".into(),
        labels: Vec::new(),
        milestone: None,
    };
    let before = harness.writes();
    let made =
        block_on(mirror.write(&repo, &first)).map_err(|f| format!("a new issue: {}", f.why))?;
    let Written::Issue { issue: number, .. } = made else {
        return Err(format!("a new issue gave {made:?}"));
    };
    ensure(
        harness.writes() == before + 1,
        "a new issue reached the service more than once",
    )?;
    let state = block_on(mirror.state(&repo)).map_err(|f| format!("the state: {}", f.why))?;
    ensure(
        state["issues"]
            .as_array()
            .is_some_and(|l| l.iter().any(|i| i["number"] == number)),
        "the state after a new issue does not hold it",
    )?;

    // A write whose answer is lost is found, and an unmade one is not.
    let second = Write::Issue {
        title: "Who took the Watch's kettle".into(),
        body: "Not Nobby, this time.".into(),
        labels: Vec::new(),
        milestone: None,
    };
    ensure(
        matches!(block_on(mirror.find(&repo, &second, 0)), Ok(None)),
        "an issue never made was found",
    )?;
    harness.lose_next_answer();
    match block_on(mirror.write(&repo, &second)) {
        Err(f) if f.after == After::Unknown => (),
        other => return Err(format!("a write whose answer was lost gave {other:?}")),
    }
    match block_on(mirror.find(&repo, &second, 0)) {
        Ok(Some(Written::Issue { issue, .. })) if issue != number => (),
        other => {
            return Err(format!(
                "the issue whose answer was lost was not found: {other:?}"
            ));
        }
    }

    // Labels and a milestone are set on an issue.
    let issue = harness.issue();
    let labels = Write::Labels {
        issue,
        labels: Vec::new(),
    };
    match block_on(mirror.write(&repo, &labels)) {
        Ok(Written::Labels { issue: n, .. }) if n == issue => (),
        other => return Err(format!("setting labels gave {other:?}")),
    }
    let moved = Write::Move {
        issue,
        milestone: None,
    };
    match block_on(mirror.write(&repo, &moved)) {
        Ok(Written::Move {
            issue: n,
            milestone: None,
        }) if n == issue => (),
        other => {
            return Err(format!(
                "taking an issue out of its milestone gave {other:?}"
            ));
        }
    }

    // A merge is made once, then found, and a second is refused.
    let pull = harness.pull();
    let merge = Write::Merge {
        pull,
        method: None,
        sha: None,
    };
    let merged = match block_on(mirror.write(&repo, &merge)) {
        Ok(m @ Written::Merge { .. }) => m,
        other => return Err(format!("a merge gave {other:?}")),
    };
    match block_on(mirror.find(&repo, &merge, 0)) {
        Ok(Some(found)) if found == merged => (),
        other => return Err(format!("a merge made was not found as made: {other:?}")),
    }
    match block_on(mirror.write(&repo, &merge)) {
        Err(f) if f.after == After::Refused => Ok(()),
        other => Err(format!("a second merge of one pull request gave {other:?}")),
    }
}
