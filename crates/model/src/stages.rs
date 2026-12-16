//! Which group does each stage of an issue: a group does only the stages its
//! `does` names, and at most one group does each stage for a project and
//! milestone. An issue whose next stage no group does says so (`World::waits`).

use crate::model::AgentSpec;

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
    /// The group's agent for the role, when the group names one, or the agent
    /// a step up the escalation ladder switched an author to.
    pub agent: Option<AgentSpec>,
}

pub enum Pick {
    Task(String),
    Experiment(crate::ids::ExperimentId),
    Escalation,
    Flow(String),
    Workflow(String),
    BuiltIn,
    Agent,
    /// The route of that id ([`crate::route::Route`]).
    Route(String),
}

pub enum StageSource {
    Project,
    Workflow,
    BuiltIn,
}

pub struct Selection {
    pub runtime: Option<(String, Pick)>,
    pub model: Option<(String, Pick)>,
    pub effort: Option<(String, Pick)>,
    pub agent: Option<AgentSpec>,
    /// Whether the issue's own model setting changes which model the agent runs.
    pub model_changed: bool,
    /// The route it follows, when one matches.
    pub routed: Option<crate::route::Routed>,
    /// Why nothing may start with it.
    pub refused: Option<String>,
}

impl From<Selection> for Chosen {
    fn from(v: Selection) -> Self {
        Self {
            runtime: v.runtime.map(|(value, _)| value),
            model: v.model.map(|(value, _)| value),
            effort: v.effort.map(|(value, _)| value),
            agent: v.agent,
        }
    }
}
