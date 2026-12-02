//! What the read-only status page shows the people who filed the issues
//! (`docs/commands.md`, "The status page"): for each project, what waits on a
//! person, each open issue with its stage and pull requests, and the issues
//! done in the last fourteen days.
//!
//! It is made from the [`World`] by naming each field it shows, never by
//! taking a larger view and leaving parts out, so nothing reaches the page
//! that this file does not name. It holds no agent, role, model, folder, path,
//! secret, brief, plan, check, review point, issue text, setting or settings
//! level. A problem is placed by its key alone ([`subject`]): its text, which
//! may name a path on the daemon's machine, is never read.
//!
//! The rules of [`crate::View`] for a field added later hold here too, and the
//! tests parse a projection an older daemon sent
//! (`tests/fixtures/public-view-288.json`), which is never written again.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, IssueId, ProjectId};
use crate::model::{self, Cost, Stage};
use crate::view::StageWord;
use crate::world::World;

/// How long a done issue stays on the page, in milliseconds: fourteen days.
pub const DONE_FOR_MS: u64 = 14 * DAY_MS;

/// A day, in milliseconds.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The page's data.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicView {
    /// The time the view is counted to, in milliseconds since 1970: the last
    /// event the daemon applied with a time, as [`PublicView::new`] builds it,
    /// and the time the page sent it, as [`PublicView::at`] makes it. The done
    /// issues' day counts are counted to it. Null for a world replayed without
    /// times.
    #[serde(default)]
    pub as_of_ms: Option<u64>,
    /// Whether a person has held the daemon, so it takes no new work.
    #[serde(default)]
    pub held: bool,
    /// When the hold began, in milliseconds since 1970; null while it is not
    /// held, or when the log does not say.
    #[serde(default)]
    pub held_since: Option<u64>,
    /// How many problems name no project or issue: the daemon's own.
    #[serde(default)]
    pub daemon_problems: usize,
    /// Each project and area that issues come from, in the configuration's
    /// order of ids.
    #[serde(default)]
    pub projects: Vec<PublicProject>,
}

/// One project, or one area whose issues come from its own tracker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicProject {
    /// Its id, as issue ids begin (`watch` in `watch#12`).
    pub id: ProjectId,
    /// The web address of its issues, from its tracker; none when it cannot
    /// say.
    #[serde(default)]
    pub issues_url: Option<String>,
    /// What waits on a person, in the order [`PublicView::new`] lists it.
    #[serde(default)]
    pub waiting: Vec<Waiting>,
    /// The issues that are not done, by key.
    #[serde(default)]
    pub open: Vec<OpenIssue>,
    /// The issues done in the last fourteen days, the latest first.
    #[serde(default)]
    pub done: Vec<DoneIssue>,
}

/// An issue that is not done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenIssue {
    /// `project#key`.
    pub id: String,
    /// Its page in its tracker; none when the tracker cannot say.
    #[serde(default)]
    pub url: Option<String>,
    /// Its title, as its tracker has it.
    pub title: String,
    /// Where it is in the loop, in a fixed word.
    pub stage: StageWord,
    /// When it last changed, in milliseconds since 1970; none when no event
    /// with a time has changed it.
    #[serde(default)]
    pub updated_ms: Option<u64>,
    /// Its pull requests, in the order their repositories merge.
    #[serde(default)]
    pub pulls: Vec<PublicPull>,
}

/// A pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicPull {
    /// The project whose repository it is in.
    pub repo: ProjectId,
    /// Its number on the code host.
    pub number: String,
    /// Whether it has merged.
    pub merged: bool,
    /// Its page on the code host, as the code host gives it; none when it
    /// cannot say.
    #[serde(default)]
    pub url: Option<String>,
}

/// An issue done in the last fourteen days.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoneIssue {
    /// `project#key`.
    pub id: String,
    /// Its page in its tracker; none when the tracker cannot say.
    #[serde(default)]
    pub url: Option<String>,
    /// Its title, as its tracker has it.
    pub title: String,
    /// When it was done, in milliseconds since 1970.
    pub done_ms: u64,
    /// Whole days from then to [`PublicView::as_of_ms`].
    pub days_ago: u64,
}

/// Something that waits on a person, on one issue or on the project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Waiting {
    /// A decision an agent recorded, not yet past the point after which
    /// overturning it costs more: a person may look at it. Its reason and its
    /// other options are not shown.
    Decision {
        /// The issue it is about, as `project#key`.
        issue: String,
        /// The issue's page in its tracker.
        #[serde(default)]
        url: Option<String>,
        /// Its number, as `overturn` takes it.
        number: u64,
        /// The question, in a line.
        question: String,
        /// The option the agent took.
        taken: String,
        /// What overturning it costs; none for a ruling from an older log.
        #[serde(default)]
        cost: Option<Cost>,
        /// Whether a person has overturned it.
        overturned: bool,
    },
    /// Something is wrong on the issue, or on the project when `issue` is
    /// none. Only where: what is wrong is not shown.
    Problem {
        /// The issue, as `project#key`; none for the project as a whole.
        #[serde(default)]
        issue: Option<String>,
        /// The issue's page in its tracker.
        #[serde(default)]
        url: Option<String>,
    },
    /// A person stopped an agent on the issue, and no agent starts on it
    /// until a person starts it again.
    Stopped {
        /// The issue, as `project#key`.
        issue: String,
        /// The issue's page in its tracker.
        #[serde(default)]
        url: Option<String>,
        /// When it was stopped, in milliseconds since 1970; none when the log
        /// does not say.
        #[serde(default)]
        since_ms: Option<u64>,
    },
    /// The issue's pull request is approved and waits for a person to merge
    /// it, as the project's `merged_by = "person"` asks (`docs/settings.md`).
    Merge {
        /// The issue, as `project#key`.
        issue: String,
        /// The issue's page in its tracker.
        #[serde(default)]
        url: Option<String>,
        /// The pull request's repository, by its project id.
        repo: ProjectId,
        /// Its number on the code host.
        number: String,
        /// Its page on the code host.
        #[serde(default)]
        pull_url: Option<String>,
    },
    /// A kind this build lacks, from a newer daemon.
    #[serde(other)]
    Unknown,
}

/// What a problem's key names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// An issue.
    Issue(IssueId),
    /// A project or area as a whole.
    Project(ProjectId),
    /// Neither: the daemon itself.
    Daemon,
}

impl PublicView {
    /// The page's data from `world`, with the keys of what is wrong now. Only
    /// the keys are read: a problem's text is never shown.
    pub fn new<'a>(world: &World, problems: impl IntoIterator<Item = &'a String>) -> Self {
        let as_of_ms = world.activity.as_of_ms();
        let mut projects: BTreeMap<ProjectId, PublicProject> = world
            .projects
            .keys()
            .chain(world.areas.keys())
            .map(|id| (id.clone(), project(world, id)))
            .collect();
        let place = |projects: &mut BTreeMap<ProjectId, PublicProject>,
                     id: &ProjectId,
                     waiting: Waiting| {
            projects
                .entry(id.clone())
                .or_insert_with(|| project(world, id))
                .waiting
                .push(waiting);
        };
        // What waits on a person: decisions, then pull requests to merge, then
        // problems, then stopped issues.
        for d in world.decisions.values() {
            let Some(issue) = world.issues.get(&d.issue) else {
                continue;
            };
            if d.point.unwrap_or(model::Point::Merge).passed(issue) {
                continue;
            }
            let waiting = Waiting::Decision {
                issue: d.issue.to_string(),
                url: issue_url(world, &d.issue),
                number: d.id.0,
                question: crate::view::without_paths(world, &d.question),
                taken: crate::view::without_paths(
                    world,
                    d.options.get(d.chosen).map_or("", String::as_str),
                ),
                cost: d.cost,
                overturned: d.overturned_to.is_some(),
            };
            place(&mut projects, &d.issue.project, waiting);
        }
        for i in world.issues.values() {
            let Some((repo, number, _)) = world.person_to_merge(i) else {
                continue;
            };
            let waiting = Waiting::Merge {
                issue: i.id.to_string(),
                url: issue_url(world, &i.id),
                pull_url: world.addresses.get(&repo).and_then(|a| a.pull(&number)),
                repo,
                number,
            };
            place(&mut projects, &i.id.project, waiting);
        }
        let mut daemon_problems = 0;
        let mut seen = Vec::new();
        for key in problems {
            let subject = subject(world, key);
            // One line for each issue or project, however many problems it has.
            if subject != Subject::Daemon && seen.contains(&subject) {
                continue;
            }
            seen.push(subject.clone());
            match subject {
                Subject::Issue(issue) => {
                    let waiting = Waiting::Problem {
                        issue: Some(issue.to_string()),
                        url: issue_url(world, &issue),
                    };
                    place(&mut projects, &issue.project, waiting);
                }
                Subject::Project(project) => {
                    let waiting = Waiting::Problem {
                        issue: None,
                        url: None,
                    };
                    place(&mut projects, &project, waiting);
                }
                Subject::Daemon => daemon_problems += 1,
            }
        }
        for (issue, agent) in &world.stopped_issues {
            if world
                .issues
                .get(issue)
                .is_none_or(|i| i.stage == Stage::Done)
            {
                continue;
            }
            let waiting = Waiting::Stopped {
                issue: issue.to_string(),
                url: issue_url(world, issue),
                since_ms: world.person_stops.get(agent).copied().flatten(),
            };
            place(&mut projects, &issue.project, waiting);
        }
        for i in world.issues.values() {
            let Some(p) = projects.get_mut(&i.id.project) else {
                continue;
            };
            if i.stage != Stage::Done {
                p.open.push(open(world, i));
            } else if let Some(done) = done(world, i, as_of_ms) {
                p.done.push(done);
            }
        }
        for p in projects.values_mut() {
            p.done
                .sort_by(|a, b| b.done_ms.cmp(&a.done_ms).then(a.id.cmp(&b.id)));
        }
        Self {
            as_of_ms,
            held: world.held,
            held_since: world.held_since,
            daemon_problems,
            projects: projects.into_values().collect(),
        }
    }

    /// This view as at `now_ms`: the done issues counted to it, and those done
    /// more than fourteen days before it left out. The daemon builds a view
    /// only when an event changes the world, so a quiet or held one would
    /// otherwise keep an issue done long ago; the page serves each view at the
    /// time it sends it. A `now_ms` before the view's own time changes nothing.
    pub fn at(&self, now_ms: u64) -> Self {
        let now_ms = self.as_of_ms.map_or(now_ms, |t| t.max(now_ms));
        let mut view = self.clone();
        view.as_of_ms = Some(now_ms);
        for p in &mut view.projects {
            p.done
                .retain(|d| now_ms.saturating_sub(d.done_ms) <= DONE_FOR_MS);
            for d in &mut p.done {
                d.days_ago = now_ms.saturating_sub(d.done_ms) / DAY_MS;
            }
        }
        view
    }
}

/// A project or area with nothing in it yet.
fn project(world: &World, id: &ProjectId) -> PublicProject {
    PublicProject {
        id: id.clone(),
        issues_url: world.addresses.get(id).and_then(|a| a.issues.clone()),
        waiting: Vec::new(),
        open: Vec::new(),
        done: Vec::new(),
    }
}

/// The page of `issue` in its tracker, when the tracker gave where its issues
/// are.
fn issue_url(world: &World, issue: &IssueId) -> Option<String> {
    world.addresses.get(&issue.project)?.issue(&issue.key)
}

fn open(world: &World, i: &model::Issue) -> OpenIssue {
    OpenIssue {
        id: i.id.to_string(),
        url: issue_url(world, &i.id),
        title: i.title.clone(),
        stage: i.stage.into(),
        updated_ms: world.updated.at(&i.id),
        pulls: world
            .pulls_of(i)
            .into_iter()
            .map(|(repo, number)| PublicPull {
                repo: repo.clone(),
                number: number.clone(),
                merged: i.merged.contains(repo),
                url: world.addresses.get(repo).and_then(|a| a.pull(number)),
            })
            .collect(),
    }
}

/// `i`, done, when it was done in the fourteen days up to `as_of_ms`. The time
/// it last changed is when it was done, since nothing changes a done issue
/// but a reopen, which makes it open again. An issue the loop never knew open,
/// such as a dependency closed before the loop heard of it, was not done here
/// and is not listed.
fn done(world: &World, i: &model::Issue, as_of_ms: Option<u64>) -> Option<DoneIssue> {
    if !i.was_open {
        return None;
    }
    let done_ms = world.updated.at(&i.id)?;
    let ago = as_of_ms?.saturating_sub(done_ms);
    (ago <= DONE_FOR_MS).then(|| DoneIssue {
        id: i.id.to_string(),
        url: issue_url(world, &i.id),
        title: i.title.clone(),
        done_ms,
        days_ago: ago / DAY_MS,
    })
}

/// What a problem's key names, read from its words alone: an issue id, or an
/// agent on an issue, names that issue; a project's or area's id, also as a
/// possessive (`watch's .temet-work/config.toml at COMMIT`), its code host's
/// name for its repository, or one of its work folders, by id or by path
/// (`remove the worktree PATH`), names the project; anything else is the
/// daemon's own.
pub fn subject(world: &World, key: &str) -> Subject {
    let words: Vec<&str> = key
        .split(|c: char| c.is_whitespace() || c == ',')
        .map(|w| w.trim_matches(|c: char| matches!(c, ':' | '(' | ')' | '"' | '\'' | '.')))
        .map(|w| w.strip_suffix("'s").unwrap_or(w))
        .filter(|w| !w.is_empty())
        .collect();
    for w in &words {
        if let Some(id) = IssueId::parse(w).filter(|id| world.issues.contains_key(id)) {
            return Subject::Issue(id);
        }
        if let Some(issue) = world
            .agents
            .get(&AgentId::new(*w))
            .and_then(|a| a.issue.clone())
        {
            return Subject::Issue(issue);
        }
    }
    for w in &words {
        let id = ProjectId::new(*w);
        if world.projects.contains_key(&id) || world.areas.contains_key(&id) {
            return Subject::Project(id);
        }
        if let Some(p) = world.projects.values().find(|p| p.repo == *w) {
            return Subject::Project(p.id.clone());
        }
        if let Some(f) = world.folders.get(&crate::ids::FolderId::new(*w)) {
            return Subject::Project(f.project.clone());
        }
        if let Some(f) = world.folders.values().find(|f| {
            !f.path.is_empty()
                && w.strip_prefix(f.path.trim_end_matches('/'))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        }) {
            return Subject::Project(f.project.clone());
        }
    }
    Subject::Daemon
}

#[cfg(test)]
#[path = "public_tests.rs"]
mod tests;
