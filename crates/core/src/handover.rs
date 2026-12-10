//! What an author that takes another's place is told the old one pushed and
//! posted: read from the code host once per replacement, kept as an event, and
//! printed in the new author's first prompt.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ProjectId};

/// The most commits one repository's handover lists.
pub const MOST_COMMITS: usize = 30;

/// The most comments one repository's handover lists.
pub const MOST_COMMENTS: usize = 10;

/// The most characters of one comment a handover keeps.
pub const COMMENT_CHARS: usize = 300;

/// One pull request to read for a replaced author: where its branch was when
/// that author started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverAsk {
    /// The project.
    pub project: ProjectId,
    /// The pull request's number.
    pub number: String,
    /// The commit at its head when the old author started; none when the daemon
    /// had none on record.
    pub then: Option<String>,
}

/// One commit pushed since.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverCommit {
    /// Its id.
    pub sha: String,
    /// The first line of its message.
    pub subject: String,
}

/// One comment posted on a pull request since.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverComment {
    /// Who posted it.
    pub by: String,
    /// Its text, cut at [`COMMENT_CHARS`] characters.
    pub text: String,
}

/// What one pull request got since the old author started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoHandover {
    /// The project.
    pub project: ProjectId,
    /// The pull request's number.
    pub number: String,
    /// Its head when the old author started, as asked.
    pub then: Option<String>,
    /// Its head now.
    pub now: String,
    /// The commits since, oldest first, at most [`MOST_COMMITS`].
    pub commits: Vec<HandoverCommit>,
    /// How many more commits there are than `commits` lists.
    #[serde(default)]
    pub commits_more: u64,
    /// Whether `then` is no longer on the branch (it was rebased or force
    /// pushed), so `commits` are those from where it left the default branch.
    #[serde(default)]
    pub rewritten: bool,
    /// The comments posted since, oldest first, at most [`MOST_COMMENTS`].
    pub comments: Vec<HandoverComment>,
    /// How many more comments there are than `comments` lists.
    #[serde(default)]
    pub comments_more: u64,
}

/// What a replaced author left, as read once from the code host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    /// The pull requests read.
    pub repos: Vec<RepoHandover>,
    /// Why the read failed; none when it was read.
    pub unread: Option<String>,
}

/// `text` as one line of at most `most` characters.
pub fn cut(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let mut short: String = line.chars().take(most).collect();
    short.push('…');
    short
}

fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

fn count(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

fn repo_text(from: &AgentId, r: &RepoHandover, repo: &str, out: &mut String) {
    let title = format!("- {repo}, pull request {}", r.number);
    if r.commits.is_empty() && r.comments.is_empty() {
        out.push_str(&format!("{title}: nothing was pushed or posted.\n"));
        return;
    }
    out.push_str(&format!("{title}:\n"));
    let pushed = r.commits.len() + r.commits_more as usize;
    match (&r.then, r.rewritten) {
        (_, true) => out.push_str(&format!(
            "  the branch no longer holds {} where {from} started (rebased or force pushed), \
             and is at {}; its {} since it left the default branch:\n",
            r.then.as_deref().map_or("its head", short),
            short(&r.now),
            count(pushed, "commit", "commits"),
        )),
        (Some(then), false) if pushed > 0 => out.push_str(&format!(
            "  the branch was at {} when {from} started and is at {}; {} since:\n",
            short(then),
            short(&r.now),
            count(pushed, "commit", "commits"),
        )),
        (None, false) if pushed > 0 => out.push_str(&format!(
            "  no head was on record when {from} started; the branch is at {} and has {} since \
             it left the default branch:\n",
            short(&r.now),
            count(pushed, "commit", "commits"),
        )),
        _ => out.push_str("  no commits were pushed.\n"),
    }
    for c in &r.commits {
        out.push_str(&format!("  - {} {}\n", short(&c.sha), c.subject));
    }
    if r.commits_more > 0 {
        out.push_str(&format!("  - and {} more\n", r.commits_more));
    }
    if r.comments.is_empty() {
        out.push_str("  no comments were posted.\n");
        return;
    }
    let posted = r.comments.len() + r.comments_more as usize;
    out.push_str(&format!(
        "  {} posted since:\n",
        count(posted, "comment was", "comments were")
    ));
    for c in &r.comments {
        out.push_str(&format!("  - {}: {}\n", c.by, cut(&c.text, COMMENT_CHARS)));
    }
    if r.comments_more > 0 {
        out.push_str(&format!("  - and {} more\n", r.comments_more));
    }
}

/// What the new author's first prompt says of the old one's pushes and
/// comments. `repo_of` names a project's repository.
pub fn text(from: &AgentId, handover: &Handover, repo_of: &dyn Fn(&ProjectId) -> String) -> String {
    if let Some(why) = &handover.unread {
        return format!(
            "What {from}, whom you replace, pushed and posted could not be read: {why}. Check the \
             files, the branch and the pull request yourself.\n"
        );
    }
    let mut out = format!(
        "What {from}, whom you replace, pushed and posted since it started, as the code host \
         shows it:\n"
    );
    if handover
        .repos
        .iter()
        .all(|r| r.commits.is_empty() && r.comments.is_empty())
    {
        out.push_str("Nothing was pushed or posted.\n");
        return out;
    }
    for r in &handover.repos {
        repo_text(from, r, &repo_of(&r.project), &mut out);
    }
    out
}

/// What the new author's first prompt says when its issue has no pull request on
/// record, so nothing could be read.
pub fn unrecorded(from: &AgentId, folders: &[String]) -> String {
    let there = if folders.is_empty() {
        "your work folder".to_string()
    } else {
        format!("your work folder ({})", folders.join(", "))
    };
    format!(
        "What {from}, whom you replace, pushed or posted could not be read: the issue has no \
         pull request on record yet, and a branch is found by the pull request's number. Look \
         in {there} and on the remote (`git fetch`, then `git log` and `git status`) for what \
         it did.\n"
    )
}

/// What the first prompt says when the read was not made or its answer has not
/// arrived.
pub fn not_read(from: &AgentId) -> String {
    format!(
        "What {from}, whom you replace, pushed and posted was not read. Check the files, the \
         branch and the pull request yourself.\n"
    )
}

impl crate::world::World {
    /// The author last started on `issue` when it ended with the issue waiting
    /// on it, or was stopped after its reminders, and no author runs now: the
    /// one the next author takes the place of.
    pub fn replaced_author(&self, issue: &crate::ids::IssueId) -> Option<&crate::model::Agent> {
        use crate::model::{AgentState, Role};
        if self.running(issue, Role::Author).is_some() {
            return None;
        }
        let last = self
            .agents
            .values()
            .filter(|a| {
                a.role == Role::Author
                    && a.issue.as_ref() == Some(issue)
                    && !a.not_started
                    && !self.before_move(a)
            })
            .max_by_key(|a| a.started)?;
        (last.state == AgentState::Ended
            && !last.unassigned
            && !self.person_stops.contains_key(&last.id)
            && (last.ended_waited_on || last.lost_waited_on || last.stopped_idle))
            .then_some(last)
    }

    /// The pull requests of `issue` to read for the author replaced, with where
    /// each was when it started; none when no pull request is on record.
    fn handover_asks(
        &self,
        issue: &crate::model::Issue,
        from: &crate::model::Agent,
    ) -> Vec<HandoverAsk> {
        issue
            .pulls
            .iter()
            .filter(|(project, _)| !issue.merged.contains(*project))
            .map(|(project, number)| HandoverAsk {
                project: project.clone(),
                number: number.clone(),
                then: from.heads.get(project).cloned(),
            })
            .collect()
    }

    /// The read of what the author replaced left, when `issue`'s next author
    /// takes one's place, the issue has a pull request on record and no read of
    /// it was reported yet.
    fn read_handover(&self, issue: &crate::ids::IssueId) -> Option<crate::effect::Effect> {
        let from = self.replaced_author(issue)?;
        if self.handovers.contains_key(&from.id) {
            return None;
        }
        let asks = self.handover_asks(self.issues.get(issue)?, from);
        (!asks.is_empty()).then(|| crate::effect::Effect::ReadHandover {
            issue: issue.clone(),
            from: from.id.clone(),
            since_ms: self.activity.started_ms(&from.id).unwrap_or(0),
            asks,
        })
    }

    /// `effects` with each start of an author that takes another's place,
    /// whose read is not in yet, as the read: the start follows its report.
    pub(crate) fn handing_over(
        &self,
        effects: Vec<crate::effect::Effect>,
    ) -> Vec<crate::effect::Effect> {
        use crate::effect::Effect;
        use crate::model::Role;
        let mut out: Vec<Effect> = Vec::new();
        for e in effects {
            let read = match &e {
                Effect::StartAgent {
                    role: Role::Author,
                    issue,
                    ..
                } => self.read_handover(issue),
                _ => None,
            };
            let e = read.unwrap_or(e);
            if !(matches!(e, Effect::ReadHandover { .. }) && out.contains(&e)) {
                out.push(e);
            }
        }
        out
    }

    /// What the first prompt of the author that takes another's place on
    /// `issue` says that one pushed and posted; none when it replaces none.
    pub fn handover_text(&self, issue: &crate::ids::IssueId) -> Option<String> {
        let from = self.replaced_author(issue)?;
        let i = self.issues.get(issue)?;
        if let Some(h) = self.handovers.get(&from.id) {
            let repo_of = |p: &ProjectId| {
                self.projects
                    .get(p)
                    .map_or_else(|| p.to_string(), |p| p.repo.clone())
            };
            return Some(text(&from.id, h, &repo_of));
        }
        if self.handover_asks(i, from).is_empty() {
            let folders: Vec<String> = i
                .folder
                .iter()
                .chain(&i.other_folders)
                .filter_map(|f| self.folders.get(f))
                .map(|f| f.path.clone())
                .collect();
            return Some(unrecorded(&from.id, &folders));
        }
        Some(not_read(&from.id))
    }

    /// Keeps what a read of a replaced author's pull requests found.
    pub(crate) fn keep_handover(
        &mut self,
        from: &AgentId,
        repos: &[RepoHandover],
        unread: &Option<String>,
    ) {
        if self.agents.contains_key(from) {
            self.handovers
                .entry(from.clone())
                .or_insert_with(|| Handover {
                    repos: repos.to_vec(),
                    unread: unread.clone(),
                });
        }
    }
}

/// Answers the read of what a replaced author left, with nothing pushed or
/// posted, when `w` asks for one.
#[cfg(test)]
pub(crate) fn answer_empty(w: &mut crate::world::World) {
    let asked = w
        .missing()
        .start
        .into_iter()
        .find(|e| matches!(e, crate::effect::Effect::ReadHandover { .. }));
    if let Some(crate::effect::Effect::ReadHandover { issue, from, .. }) = asked {
        w.apply(&crate::event::Event::HandoverRead {
            issue,
            from,
            repos: Vec::new(),
            unread: None,
        });
    }
}
