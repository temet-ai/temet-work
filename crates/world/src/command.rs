//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

use crate::ids::{AgentId, IssueId};
#[cfg(test)]
use crate::model::Role;
use crate::world::World;
pub use temet_work_model::command::{At, Command, PERSON};

impl World {
    pub fn ruling_review(
        &self,
        issue: &IssueId,
        by: Option<&AgentId>,
    ) -> Option<&crate::model::ReviewState> {
        let i = self.issues.get(issue)?;
        let agent = by.and_then(|id| self.agents.get(id));
        i.active_reviews().find(|r| {
            r.arbitrating
                && agent.is_none_or(|a| {
                    a.stage.as_ref() == Some(&r.stage) && a.execution == Some(r.generation)
                })
        })
    }
}

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub use crate::fixture::command_plan_settings::refining;

#[cfg(test)]
mod plan_settings {
    pub(crate) use crate::fixture::command_plan_settings::{issue, refining};

    use super::*;
    use crate::ids::GroupId;

    #[test]
    fn refiner_and_person_settings_resolve_the_author_model_and_machine() {
        a_refiners_brief_says_its_model_is_the_authors();
    }

    pub fn a_refiners_brief_says_its_model_is_the_authors() {
        let w = refining();
        let launch = w
            .launch(&GroupId::new("watch"), Role::Refiner, &issue(), None)
            .expect("known");
        let task = launch.brief.task;
        assert!(
            task.contains(
                "A model you set is the author's only: the models of reviewers, arbiters and \
                 refiners are a person's to set."
            ),
            "{task}"
        );
        assert!(
            task.contains(
                "Only a person sets runtime, runner, account, variant, permission, ci, merged_by, worktree_cap, warm, warm_life, effort_cap, \
                 compact_at, subagent_model, sandbox, sandbox_hosts, context_budget, fresh_at, review_requests, \
                 trial_issues, replay_budget, analyse_every, analyst_budget, eval_main_score, \
                 eval_cost_ratio, case_test, investigate, setup, brief, webhook_channel, notify, \
                 summary_model, summaries_per_hour, keep_agent_changes, keep_writes, image_branch:"
            ),
            "{task}"
        );
    }
}
