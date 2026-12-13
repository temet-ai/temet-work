//! What the app takes from a `repo` answer: the milestones' numbers, which the daemon's view does
//! not carry, and the issues the repository closed in the last week.

use serde_json::Value;
use temet_work_core::{Reply, version::Version};

/// An issue the repository closed this week.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedIssue {
    pub number: u64,
    pub title: String,
    /// The number of the milestone it was in.
    pub milestone: Option<u64>,
}

/// What a `repo` answer says that the list draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoFacts {
    pub labels: Vec<temet_work_core::pane::Label>,
    /// Each milestone's number and title.
    pub milestones: Vec<(u64, String)>,
    /// The issues closed in the last week.
    pub done: Vec<ClosedIssue>,
    pub(crate) versions: std::collections::BTreeMap<u64, Version>,
}

impl RepoFacts {
    /// The number of the milestone titled `title`.
    pub fn number_of(&self, title: &str) -> Option<u64> {
        self.milestones
            .iter()
            .find(|(_, t)| t == title)
            .map(|(n, _)| *n)
    }

    /// The facts in the text of a `repo` reply, as the daemon sent it; none when the text is
    /// another reply.
    pub fn parse(text: &str) -> Option<Self> {
        let Reply::Repo { state } = serde_json::from_str(text).ok()? else {
            return None;
        };
        let list = |name: &str| state.get(name).and_then(Value::as_array).cloned();
        let milestones = list("milestones")
            .unwrap_or_default()
            .iter()
            .filter_map(|m| Some((m["number"].as_u64()?, m["title"].as_str()?.to_string())))
            .collect();
        let done = list("closed")
            .unwrap_or_default()
            .iter()
            .filter_map(|i| {
                Some(ClosedIssue {
                    number: i["number"].as_u64()?,
                    title: i["title"].as_str()?.to_string(),
                    milestone: i["milestone"].as_u64(),
                })
            })
            .collect();
        let versions = ["issues", "closed"]
            .into_iter()
            .flat_map(|key| state[key].as_array().into_iter().flatten())
            .filter_map(|issue| {
                Some((
                    issue["number"].as_u64()?,
                    serde_json::from_value(issue["version"].clone()).ok()?,
                ))
            })
            .collect();
        let labels = list("labels")
            .unwrap_or_default()
            .iter()
            .filter_map(|l| {
                Some(temet_work_core::pane::Label {
                    name: l["name"].as_str()?.to_string(),
                    colour: l["color"].as_str().unwrap_or_default().to_string(),
                })
            })
            .collect();
        Some(Self {
            labels,
            milestones,
            done,
            versions,
        })
    }
}
