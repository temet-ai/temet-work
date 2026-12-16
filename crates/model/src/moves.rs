//! A person's move of an issue to another stage (`temet-work move`): which moves
//! the loop takes, what each does to the issue's agents, folders, pull requests
//! and review rounds, and what the reply says.

use crate::finding::finding_move_refusal;
use crate::flow::Flow;
use crate::model::{Issue, Stage};
use crate::view::StageWord;

use crate::flow::{Kind, Stage as Node};
use crate::model::Step;
use std::collections::BTreeMap;

impl Issue {
    pub fn move_serial(&self) -> Option<u64> {
        self.flow.as_ref()?.last_move.as_ref().map(|m| m.0)
    }

    pub fn move_wait(&self) -> Option<&'static str> {
        self.move_serial()?;
        if self.plan.is_none()
            && self
                .active_reviews()
                .any(|r| r.pre_worktree && r.source_note.is_none())
        {
            return Some("waiting for a plan");
        }
        if self.finding().is_some() {
            return (self.stage == Stage::Merging && !self.review_ok)
                .then_some("waiting for review approval");
        }
        let post = self.pending_command().is_some_and(|j| !j.pre)
            || self.active_reviews().any(|r| !r.pre_worktree)
            || self.stage == Stage::Merging;
        if matches!(self.stage, Stage::InReview { .. })
            && self.active_review().is_none()
            && self.pending_command().is_none()
            && self
                .flow
                .as_ref()
                .is_some_and(|f| f.last_move.as_ref().is_some_and(|m| m.1 == f.stage))
            && !self.review_ok
        {
            return Some("waiting for a merge");
        }
        if post && self.pulls.is_empty() {
            return Some("waiting for a pull request");
        }
        if self.stage == Stage::Merging {
            if !self.review_ok {
                return Some("waiting for review approval");
            }
            if self
                .pulls
                .keys()
                .any(|p| self.heads.get(p).is_none_or(String::is_empty))
            {
                return Some("waiting for a pull request head");
            }
            if self.checks_ok != Some(true) {
                return Some("waiting for CI");
            }
        }
        None
    }
}

pub fn lane(node: &Node) -> StageWord {
    match node.kind {
        Kind::Session if node.is_worktree() => StageWord::Ready,
        Kind::Session => StageWord::New,
        Kind::Review => StageWord::InReview,
        Kind::Merge => StageWord::Merging,
        Kind::Run => StageWord::Unknown,
    }
}

pub fn input(node: &Node) -> String {
    let name = &node.name;
    if matches!(name.as_str(), "new" | "ready")
        || name.starts_with("flow:")
        || StageWord::ALL
            .iter()
            .any(|w| w.name() == name && *w != lane(node))
    {
        format!("flow:{name}")
    } else {
        name.clone()
    }
}

pub fn allowed(i: &Issue, flow: &Flow, target: &Node, queue: bool) -> Result<(), String> {
    let id = &i.id;
    if i.stage == Stage::Done {
        return Err(format!("{id} is done: reopen it in its tracker"));
    }
    if i.has_merged || !i.merged.is_empty() {
        let repos = i
            .merged
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "{id} has its pull request in {repos} merged: the loop cannot undo a merge"
        ));
    }
    if i.selection.issued.is_some() {
        return Err(format!("{id} has a merge in flight"));
    }
    if i.selection
        .closing
        .as_ref()
        .is_some_and(|c| c.comment == crate::finding::Comment::Sent)
    {
        return Err(format!("{id} has its finding on the way to its tracker"));
    }
    if let Some(why) = finding_move_refusal(i, flow, target, &BTreeMap::new()) {
        return Err(why);
    }
    let name = &target.name;
    let active = i.active_reviews().any(|r| r.stage == *name)
        || i.pending_command().is_some_and(|job| job.stage == *name)
        || (i.stage == Stage::New && flow.stage_of(Step::Refine) == Some(target))
        || flow.place(i).is_some_and(|p| {
            p.stage == *name
                && (p.kind != Kind::Run || !flow.before_merge(name))
                && !(i.review_ok && p.kind == Kind::Review)
        });
    if active
        && !(queue
            && matches!(
                i.stage,
                Stage::Refining | Stage::Working | Stage::Fixing { .. }
            ))
    {
        return Err(format!("{id} is already at {name}"));
    }
    Ok(())
}
