//! Closing an issue in its tracker with its plan's finding that nothing changes, with no branch.

pub use temet_work_model::finding::PROBLEM;
pub(crate) use temet_work_model::finding::finding_move_refusal;
pub use temet_work_model::finding::{Change, Closing, Comment, FINDING_BYTES};

use crate::World;
use crate::flow::Flow;
use crate::ids::IssueId;
use crate::model::Plan;

/// Takes `plan`'s change and finding in, or says why they do not go together or with `flow`.
pub(crate) fn check_finding(
    world: &World,
    issue: &IssueId,
    plan: &mut Plan,
    flow: impl FnOnce() -> Result<Flow, String>,
) -> Result<(), String> {
    let finding = plan
        .finding
        .take()
        .map(|f| crate::text::clean(&f).trim().to_owned())
        .filter(|f| !f.is_empty());
    if plan.change.is_none() {
        return match finding {
            None => Ok(()),
            Some(_) => Err("a finding goes with change: none".into()),
        };
    }
    let Some(finding) = finding else {
        return Err("change: none needs a finding that says why nothing changes".into());
    };
    if finding.len() > FINDING_BYTES {
        return Err(format!(
            "a finding holds at most {FINDING_BYTES} bytes, and this one has {}",
            finding.len()
        ));
    }
    for (name, given) in [
        ("bug_test", plan.bug_test.is_some()),
        ("repos", !plan.repos.is_empty()),
    ] {
        if given {
            return Err(format!("change: none leaves no work for {name}"));
        }
    }
    if let Some(i) = world.issues.get(issue) {
        if !i.pieces.is_empty() {
            return Err(format!(
                "{issue} is done in pieces, so its plan cannot say change: none"
            ));
        }
        if !i.pulls.is_empty() || !i.merged.is_empty() {
            return Err(format!(
                "{issue} has a pull request, so its plan cannot say change: none"
            ));
        }
    }
    if let Some(why) = flow()?.finding_refusal() {
        return Err(why);
    }
    plan.finding = Some(finding);
    Ok(())
}
