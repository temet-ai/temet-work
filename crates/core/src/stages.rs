//! Which group does each stage of an issue. A group does only the stages its
//! `does` names (decision 127): a group that refines takes new issues and starts
//! refiners, one that authors places authors on ready issues and then holds
//! them, and reviewers and arbiters come from the group that reviews or
//! arbitrates the issue's project and milestone. The machine file refuses two
//! groups that do one stage for the same project and milestone, so at most one
//! group does each. An issue whose next stage no group does says so
//! ([`World::waits`]).

use crate::effect::Effect;
use crate::ids::{GroupId, IssueId, ProjectId};
use crate::model::{AgentSpec, Group, Issue, Role, Stage, Step};
use crate::settings::{Scope, Value};
use crate::world::World;

/// What an agent is started as: its runtime, model and effort, and the group
/// agent they came from when they did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    /// The runtime; none for the build's default.
    pub runtime: Option<String>,
    /// The model; none for the runtime's own default.
    pub model: Option<String>,
    /// The effort; none for the runtime's own default.
    pub effort: Option<String>,
    /// Where its runtime sends its model calls; none for a runtime that takes
    /// no provider.
    pub provider: Option<String>,
    /// Whether a `provider` setting gave [`Chosen::provider`], rather than the
    /// group's agent or the runtime's first.
    pub provider_set: bool,
    /// The region its provider calls; none for the provider's own default.
    pub aws_region: Option<String>,
    /// The model its runtime runs background work on; none for the runtime's
    /// own choice.
    pub background_model: Option<String>,
    /// The group's agent for the role, when the group names one.
    pub agent: Option<AgentSpec>,
}

impl World {
    /// The group the configuration lists that does `step` for `issue`: it
    /// names the step and its scope covers the issue.
    pub fn group_for(&self, issue: &Issue, step: Step) -> Option<&Group> {
        self.groups
            .values()
            .find(|g| g.does(step) && self.takes(g, issue))
    }

    /// The group whose agent does `step` on `issue` now: the group that holds
    /// it, when that group does the step and still covers the issue (a group
    /// the configuration no longer lists finishes what it holds), else the one
    /// that does the step for the issue's project and milestone.
    pub fn stage_group(&self, issue: &Issue, step: Step) -> Option<GroupId> {
        if let Some(id) = &issue.group {
            match self.groups.get(id) {
                // A group the world does not hold names no stages: its issue
                // goes on as it did before groups named them.
                None => return Some(id.clone()),
                // An issue of a project the configuration no longer lists
                // finishes in the group that took it.
                Some(g)
                    if g.does(step) && (self.in_scope(g, issue) || self.project_leaving(issue)) =>
                {
                    return Some(id.clone());
                }
                Some(_) => {}
            }
        }
        self.group_for(issue, step).map(|g| g.id.clone())
    }

    /// The step `issue` waits on next: refining for a new or refining one, an
    /// author for a ready one or one being worked on, a reviewer in review and an
    /// arbiter with the arbiter, while its approval is not in. None once it
    /// merges, and for an issue past its agents.
    pub fn next_step(&self, issue: &Issue) -> Option<Step> {
        match issue.stage {
            Stage::New | Stage::Refining => Some(Step::Refine),
            Stage::Ready | Stage::Working | Stage::Fixing { .. } => Some(Step::Author),
            Stage::InReview { .. } if !issue.review_ok => Some(Step::Review),
            Stage::Arbitration { .. } if !issue.review_ok => Some(Step::Arbitrate),
            _ => None,
        }
    }

    /// The pull request a person is to merge next for `issue`, which is merging
    /// by a person (`merged_by`): the first one not yet merged, in the order
    /// the daemon merges them ([`World::repos_of`]). Its repository, its number
    /// and its address on the code host, when the host gave the repository's.
    /// None for an issue that is not merging, or merges by the daemon. The
    /// daemon's wait for the main pipeline between repositories does not apply:
    /// a person merges when they judge it fit.
    pub fn person_to_merge(&self, issue: &Issue) -> Option<(ProjectId, String, Option<String>)> {
        if issue.stage != Stage::Merging || !self.person_merges(&issue.id) {
            return None;
        }
        let (repo, number) = self
            .pulls_of(issue)
            .into_iter()
            .find(|(repo, _)| !issue.merged.contains(*repo))?;
        let url = self
            .addresses
            .get(repo)
            .and_then(|a| a.code.as_deref())
            .map(|code| format!("{}/pull/{number}", code.trim_end_matches('/')));
        Some((repo.clone(), number.clone(), url))
    }

    /// Why `issue` never moves on, when no group does its next step: "no group
    /// authors rota's Next issues"; or, merging by a person, "a person to merge
    /// https://example.com/ankh-morpork/rota/pull/57". None while a group does
    /// the step, and for an issue that is done or merging by the daemon.
    pub fn waits(&self, issue: &Issue) -> Option<String> {
        if let Some((repo, number, url)) = self.person_to_merge(issue) {
            return Some(match url {
                Some(url) => format!("a person to merge {url}"),
                None => format!("a person to merge pull request {number} of {repo}"),
            });
        }
        let step = self.next_step(issue)?;
        if self.stage_group(issue, step).is_some() {
            return None;
        }
        Some(Self::none_does(issue, step))
    }

    /// That no group does `step` for issues like `issue`: "no group authors
    /// rota's Next issues", "no group refines rota's issues with no milestone".
    pub fn none_does(issue: &Issue, step: Step) -> String {
        let of = &issue.id.project;
        match &issue.milestone {
            Some(m) => format!("no group {} {of}'s {m} issues", step.verb()),
            None => format!("no group {} {of}'s issues with no milestone", step.verb()),
        }
    }

    /// Each effect that starts an agent on an issue, started by the group that
    /// does that agent's stage of the issue now ([`World::stage_group`]); one
    /// no group does is dropped, and the issue says why it waits
    /// ([`World::waits`]).
    pub(crate) fn retarget(&self, effects: Vec<Effect>) -> Vec<Effect> {
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::StartAgent {
                    role,
                    issue,
                    folder,
                    group,
                } => {
                    let Some(i) = self.issues.get(&issue) else {
                        return Some(Effect::StartAgent {
                            group,
                            role,
                            issue,
                            folder,
                        });
                    };
                    self.stage_group(i, Step::of(role))
                        .map(|group| Effect::StartAgent {
                            group,
                            role,
                            issue,
                            folder,
                        })
                }
                Effect::StartReview { issue, round } => {
                    let reviews = self
                        .issues
                        .get(&issue)
                        .is_none_or(|i| self.stage_group(i, Step::Review).is_some());
                    reviews.then_some(Effect::StartReview { issue, round })
                }
                other => Some(other),
            })
            .collect()
    }

    /// The runtime, model and effort an agent of `role` that `group` starts on
    /// `issue` runs (decision 125): a value a person or a plan set for the
    /// issue, else the group's agent for the role. A model or effort the agent
    /// gives is its runtime's, so it goes only with that runtime.
    pub fn chosen(&self, group: &GroupId, role: Role, issue: Option<&IssueId>) -> Chosen {
        let agent = self
            .groups
            .get(group)
            .and_then(|g| g.agents.get(&role))
            .cloned();
        let task = |key: &str| -> Option<String> {
            let at = Scope::Task(issue?.clone());
            self.settings
                .get(&(at.clone(), Some(role), key.to_string()))
                .or_else(|| self.settings.get(&(at, None, key.to_string())))
                .map(|e| e.value.to_string())
        };
        let runtime = task("runtime").or_else(|| agent.as_ref().map(|a| a.runtime.clone()));
        let runs = runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()));
        let own = agent
            .as_ref()
            .filter(|a| runs.as_deref() == Some(a.runtime.as_str()));
        let model = runs
            .as_ref()
            .and_then(|r| task(&format!("model.{r}")))
            .or_else(|| task("model"))
            .or_else(|| own.map(|a| a.model.clone()));
        let effort = task("effort").or_else(|| own.and_then(|a| a.effort.clone()));
        // Where its model calls go (decision 158): a value at any level of the
        // chain, else the agent's own, else the runtime's first provider. A
        // runtime that takes none calls its own provider whatever the setting
        // says, so it has none (decision 161).
        let takes = runs
            .as_ref()
            .and_then(|r| self.catalog.get("runtime").and_then(|c| c.takes.get(r)));
        if takes.is_some_and(|t| t.providers.is_empty()) {
            return Chosen {
                runtime,
                model,
                effort,
                agent,
                ..Chosen::default()
            };
        }
        let scope = self.agent_scope(group, issue);
        let set = self.text_at(&scope, Some(role), "provider");
        let provider_set = set.is_some();
        let provider = set
            .or_else(|| own.and_then(|a| a.provider.clone()))
            .or_else(|| takes.and_then(|t| t.providers.first().cloned()));
        let aws_region = self
            .text_at(&scope, Some(role), "aws_region")
            .or_else(|| own.and_then(|a| a.aws_region.clone()));
        let background_model = self
            .text_at(&scope, Some(role), "background_model")
            .or_else(|| own.and_then(|a| a.background_model.clone()));
        Chosen {
            runtime,
            model,
            effort,
            provider,
            provider_set,
            aws_region,
            background_model,
            agent,
        }
    }

    /// The runtime the author of `issue` runs: the issue's own, else that of the
    /// agent the group that authors it names, else the build's default.
    pub fn author_runtime(&self, issue: &Issue) -> Option<String> {
        let group = self.stage_group(issue, Step::Author)?;
        let chosen = self.chosen(&group, Role::Author, Some(&issue.id));
        chosen
            .runtime
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }

    /// The text each of `repos` adds to `role`'s brief: the file its own
    /// `[briefs]` names for the role, under the repository's name.
    pub fn brief_notes(&self, repos: &[ProjectId], role: Role) -> Vec<(ProjectId, String)> {
        repos
            .iter()
            .filter_map(|p| {
                let e = self.settings.get(&(
                    Scope::Project(p.clone()),
                    Some(role),
                    "brief".to_string(),
                ))?;
                match &e.value {
                    Value::Text(t) => Some((p.clone(), t.clone())),
                    _ => None,
                }
            })
            .collect()
    }
}
