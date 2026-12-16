//! A person's refine (`temet-work refine`): an issue's title, the checks the
//! person holds it to, and a send to a refiner. `docs/commands.md` says what a
//! send does at each stage; [`World::apply`] carries it out.

use crate::effect::Effect;
use crate::ids::{GroupId, IssueId};
use crate::model::{CheckState, Issue, Role, Stage, Step};
use crate::world::World;
pub use temet_work_model::refine::title;

impl World {
    /// The group a person's send hands `issue` to: the group that took it, when
    /// that group refines, else the group that refines the issue's project and
    /// milestone ([`World::group_for`]). None when no group refines it.
    pub fn sending_group(&self, issue: &Issue) -> Option<GroupId> {
        match &issue.group {
            Some(g)
                if issue.stage != Stage::New
                    && self.groups.get(g).is_none_or(|g| g.does(Step::Refine)) =>
            {
                Some(g.clone())
            }
            _ => self.group_for(issue, Step::Refine).map(|g| g.id.clone()),
        }
    }

    /// What a person's send (`temet-work refine --send`) does to `issue`: it goes
    /// to a refiner of [`World::sending_group`] at once and is taken back as a
    /// move is ([`World::take_back`]), keeping its group and plan.
    pub(crate) fn send_to_refiner(&mut self, issue: &IssueId, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get(issue) else {
            return;
        };
        if i.finishing() || i.stage == Stage::Done {
            return;
        }
        let Some(group) = self.sending_group(i) else {
            return;
        };
        self.take_back(issue, Stage::Refining, out);
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        i.set_checks(CheckState::Waiting);
        i.stage = Stage::Refining;
        i.group = Some(group.clone());
        out.push(Effect::StartAgent {
            group,
            role: Role::Refiner,
            issue: issue.clone(),
            folder: None,
        });
    }
}
