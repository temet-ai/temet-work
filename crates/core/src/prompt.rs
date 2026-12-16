//! The parts of a stage prompt, its change read and its delivery record.

use crate::ids::IssueId;
use crate::model::Role;
pub use temet_work_model::prompt::{
    Change, Gather, Heads, Modes, Piece, Prompt, Read, Receipt, Reference, Request, ResultRead,
    Revision,
};

impl crate::Host {
    pub(crate) fn preview(
        &self,
        selector: &str,
        stage: &str,
        json: bool,
    ) -> Result<crate::Answer, String> {
        use crate::flow::Kind;
        let w = self.world();
        let id = if let Some(key) = selector.strip_prefix('#') {
            let mut known = w.issues.keys().filter(|id| id.key == key);
            let id = known
                .next()
                .ok_or_else(|| format!("unknown issue {selector}. Give project#key"))?;
            if known.next().is_some() {
                return Err(format!("{selector} is ambiguous. Give project#key"));
            }
            id.clone()
        } else {
            IssueId::parse(selector).ok_or("give an issue as project#key or #key")?
        };
        let i = w
            .issues
            .get(&id)
            .ok_or_else(|| format!("unknown issue {id}"))?;
        let flow = w.issue_flow(&id);
        let arbiter = stage.strip_suffix(" (arbiter)");
        let name = arbiter.unwrap_or(stage);
        let role = match (flow.stage_by_name(name).map(|s| s.kind), arbiter.is_some()) {
            (Some(Kind::Review), true) => Role::Arbiter,
            (Some(Kind::Review), false) => Role::Reviewer,
            (Some(Kind::Session), false) if flow.is_pre_worktree(name) => Role::Refiner,
            (Some(Kind::Session), false) => Role::Author,
            _ => {
                return Err(format!(
                    "no session stage {stage} for {id}. Choose from {}",
                    flow.stages
                        .iter()
                        .filter(|s| matches!(s.kind, Kind::Review | Kind::Session))
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        };
        let round = i.review_for(Some(name)).map_or(i.round.max(1), |r| r.round);
        if matches!(role, Role::Reviewer | Role::Arbiter)
            && let Some(request) = w.change_request(i, name, round)
        {
            let read = self.change_reader(&request);
            let mut world = w.clone();
            let name = name.to_owned();
            return Ok(crate::Answer::Later(Box::new(move || {
                world.gathered.insert(
                    request.key(),
                    Gather {
                        request,
                        changes: Some(std::sync::Arc::new(read())),
                    },
                );
                world.show_prompt(&id, &name, role, json)
            })));
        }
        w.show_prompt(&id, name, role, json).map(crate::Answer::Now)
    }
}
