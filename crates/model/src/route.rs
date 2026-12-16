//! Routes: which agents of a machine's file may run the work a role, project, stage,
//! reviewer and machine name, in order.

use crate::ids::{MachineId, ProjectId};
use crate::model::{AgentSpec, Role};

/// What a route can be for: an issue's role, a project's scheduled sessions, or issue
/// summaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Schedule,
    Summary,
    #[serde(untagged)]
    Role(Role),
}

/// Every role, which is what a route that names none is for.
const ROLES: &[Who] = &[
    Who::Role(Role::Refiner),
    Who::Role(Role::Author),
    Who::Role(Role::Reviewer),
    Who::Role(Role::Arbiter),
    Who::Role(Role::Investigator),
    Who::Role(Role::Analyst),
];

impl Who {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "schedule" => Ok(Self::Schedule),
            "summary" => Ok(Self::Summary),
            role => Role::parse(role)
                .map(Self::Role)
                .map_err(|e| format!("{e}; a route also takes schedule and summary")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Summary => "summary",
            Self::Role(role) => role.name(),
        }
    }
}

/// One `[[route]]` of a machine's file. A condition that is empty matches everything.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Route {
    /// Its id.
    pub id: String,
    /// Of the routes that match, the one with the highest is used.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub priority: i64,
    /// What it is for; every role, and neither schedules nor summaries, when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<Who>,
    /// The projects it is for, beside those of [`Self::areas`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectId>,
    /// The areas it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<ProjectId>,
    /// The stages it is for, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<String>,
    /// The reviewer seats it is for, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviewers: Vec<String>,
    /// The machines it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<MachineId>,
    /// The agents it allows, first to last, each with its ladder.
    pub agents: Vec<AgentSpec>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// One start as a route is matched against it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job<'a> {
    /// The machine it runs on.
    pub machine: &'a MachineId,
    /// What starts.
    pub who: Who,
    /// The repository it runs in.
    pub project: Option<&'a ProjectId>,
    /// The areas that repository is in, and the issue's own.
    pub areas: &'a [ProjectId],
    /// Its stage; none for work outside an issue's stages.
    pub stage: Option<&'a str>,
    /// Its reviewer seat.
    pub seat: Option<&'a str>,
}

/// Whether two conditions can hold at once; an empty one always holds.
fn meet<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.is_empty() || b.is_empty() || a.iter().any(|x| b.contains(x))
}

/// Whether `a` holds wherever `b` does.
fn holds<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.is_empty() || (!b.is_empty() && b.iter().all(|x| a.contains(x)))
}

impl Route {
    /// Whether it is for `job`.
    pub fn matches(&self, job: &Job<'_>) -> bool {
        let named = |names: &[String], name: Option<&str>| {
            names.is_empty() || name.is_some_and(|n| names.iter().any(|x| x == n))
        };
        self.reach().contains(&job.who)
            && ((self.projects.is_empty() && self.areas.is_empty())
                || job.project.is_some_and(|p| self.projects.contains(p))
                || job.areas.iter().any(|a| self.areas.contains(a)))
            && named(&self.stages, job.stage)
            && named(&self.reviewers, job.seat)
            && (self.machines.is_empty() || self.machines.contains(job.machine))
    }

    /// What it can match: a reviewer's seat is a reviewer's only.
    pub fn reach(&self) -> &[Who] {
        if !self.reviewers.is_empty() {
            &[Who::Role(Role::Reviewer)]
        } else if self.roles.is_empty() {
            ROLES
        } else {
            &self.roles
        }
    }

    /// Whether some start matches both, where `repos` gives the repositories of an area.
    pub fn overlaps(&self, other: &Self, repos: &dyn Fn(&ProjectId) -> Vec<ProjectId>) -> bool {
        meet(self.reach(), other.reach())
            && meet(&self.places(repos), &other.places(repos))
            && meet(&self.stages, &other.stages)
            && meet(&self.reviewers, &other.reviewers)
            && meet(&self.machines, &other.machines)
    }

    /// Whether every start `other` matches is matched by this one too.
    pub fn covers(&self, other: &Self, repos: &dyn Fn(&ProjectId) -> Vec<ProjectId>) -> bool {
        holds(self.reach(), other.reach())
            && holds(&self.places(repos), &other.places(repos))
            && holds(&self.stages, &other.stages)
            && holds(&self.reviewers, &other.reviewers)
            && holds(&self.machines, &other.machines)
    }

    fn places(&self, repos: &dyn Fn(&ProjectId) -> Vec<ProjectId>) -> Vec<ProjectId> {
        let mut out = self.projects.clone();
        for area in &self.areas {
            out.push(area.clone());
            out.extend(repos(area));
        }
        out
    }

    /// Whether `spec` is one of its agents or on the ladder of one.
    pub fn reaches(&self, spec: &AgentSpec) -> bool {
        self.ladders()
            .any(|a| (&a.id, &a.runtime, &a.model) == (&spec.id, &spec.runtime, &spec.model))
    }

    /// Whether one of its agents, or of their ladders, runs `runtime`.
    pub fn runs(&self, runtime: &str) -> bool {
        self.ladders().any(|a| a.runtime == runtime)
    }

    /// Each of its agents, followed by the agents it escalates to.
    pub fn ladders(&self) -> impl Iterator<Item = &AgentSpec> {
        self.agents
            .iter()
            .flat_map(|a| std::iter::successors(Some(a), |a| a.escalate_to.as_deref()))
    }
}

/// The route a start follows, and what was passed over on the way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routed {
    /// The route's id.
    pub route: String,
    /// Whether it is followed; not when a person set a runtime none of its agents runs.
    pub followed: bool,
    /// Each agent or value passed over, with why.
    pub passed: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> Vec<ProjectId> {
        names.iter().copied().map(ProjectId::new).collect()
    }

    #[test]
    fn a_route_matches_only_what_all_its_conditions_name_and_overlap_follows() {
        let seat = |seats: &[&str]| seats.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let here = MachineId::new("ankh");
        let watch = ProjectId::new("watch");
        let guild = ids(&["guild"]);
        let job = Job {
            machine: &here,
            who: Who::Role(Role::Reviewer),
            project: Some(&watch),
            areas: &guild,
            stage: Some("code-review"),
            seat: Some("angua"),
        };
        let any = Route::default();
        let reviewers = Route {
            roles: vec![Who::Role(Role::Reviewer)],
            ..any.clone()
        };
        let authors = Route {
            roles: vec![Who::Role(Role::Author), Who::Schedule],
            ..any.clone()
        };
        let project = Route {
            projects: ids(&["watch"]),
            ..any.clone()
        };
        let area = Route {
            areas: ids(&["guild"]),
            ..any.clone()
        };
        let post = Route {
            projects: ids(&["post"]),
            ..any.clone()
        };
        let stage = Route {
            stages: seat(&["code-review"]),
            ..any.clone()
        };
        let other_stage = Route {
            stages: seat(&["plan"]),
            ..any.clone()
        };
        let angua = Route {
            reviewers: seat(&["angua"]),
            ..any.clone()
        };
        let away = Route {
            machines: vec![MachineId::new("quirm")],
            ..any.clone()
        };
        for (what, route, matches) in [
            ("no condition", &any, true),
            ("role", &reviewers, true),
            ("other role", &authors, false),
            ("project", &project, true),
            ("area", &area, true),
            ("other project", &post, false),
            ("stage", &stage, true),
            ("other stage", &other_stage, false),
            ("seat", &angua, true),
            ("other machine", &away, false),
        ] {
            assert_eq!(route.matches(&job), matches, "{what}");
        }
        for (who, named) in [(Who::Schedule, true), (Who::Summary, false)] {
            let job = Job {
                who,
                stage: None,
                seat: None,
                ..job.clone()
            };
            assert_eq!(authors.matches(&job), named, "{}", who.name());
            assert!(!any.matches(&job), "{} is named to match", who.name());
        }
        let text = serde_json::to_string(&authors.roles).unwrap();
        assert_eq!(text, r#"["Author","schedule"]"#);
        assert_eq!(
            serde_json::from_str::<Vec<Who>>(&text).unwrap(),
            authors.roles
        );
        let outside = Job {
            stage: None,
            seat: None,
            ..job
        };
        assert!(!stage.matches(&outside) && !angua.matches(&outside));
        let repos = |area: &ProjectId| {
            if area.0 == "guild" {
                ids(&["watch"])
            } else {
                Vec::new()
            }
        };
        for (what, a, b, overlaps, covers) in [
            ("any and role", &any, &reviewers, true, true),
            ("role and any", &reviewers, &any, true, false),
            ("two roles", &reviewers, &authors, false, false),
            ("area and its project", &area, &project, true, true),
            ("project and its area", &project, &area, true, false),
            ("two projects", &project, &post, false, false),
            ("seat and reviewers", &reviewers, &angua, true, true),
            ("seat and authors", &authors, &angua, false, false),
            ("stage and machine", &stage, &away, true, false),
        ] {
            assert_eq!(a.overlaps(b, &repos), overlaps, "{what}: overlaps");
            assert_eq!(a.covers(b, &repos), covers, "{what}: covers");
        }
    }
}
