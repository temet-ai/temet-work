//! What the loop tells people outside it. [`Notice`] is said once and not kept: an issue
//! that changed stage, a decision an agent recorded. [`Record`] is a condition that waits on
//! a person, kept in its owner's stream under one id from when it began until it clears.

use serde::{Deserialize, Serialize};

use crate::admission::Key;
use crate::event::Event;
use crate::ids::{IssueId, ProjectId};
use crate::model::Stage;
use crate::stream::Stream;
use crate::view::WaitKind;
use crate::world::World;

/// The most characters of text a record carries, the cut mark included.
pub const TEXT: usize = 300;

/// One thing to tell people that is not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// An issue left one stage and entered another.
    Stage {
        /// The issue.
        issue: IssueId,
        /// Its title.
        title: String,
        /// The stage it left.
        from: Stage,
        /// The stage it entered.
        to: Stage,
    },
    /// An agent recorded a decision with `choose`: a person may want to
    /// overturn it before the issue merges.
    Decision {
        /// The issue it is about.
        issue: IssueId,
        /// The issue's title.
        title: String,
        /// The question, in a line.
        question: String,
        /// The option taken.
        took: String,
    },
}

impl Notice {
    /// The issue it is about.
    pub fn issue(&self) -> &IssueId {
        match self {
            Self::Stage { issue, .. } | Self::Decision { issue, .. } => issue,
        }
    }

    /// What it says, in a line, without the issue's title.
    pub fn summary(&self) -> String {
        match self {
            Self::Stage {
                issue, from, to, ..
            } => format!(
                "{issue}: {} to {}",
                crate::text::stage(*from),
                crate::text::stage(*to)
            ),
            Self::Decision { issue, .. } => format!("{issue}: a decision"),
        }
    }
}

/// What kind of condition a record tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An agent's terminal did not start.
    StartFailed,
    /// A stage waits for a person.
    StageHeld,
    /// A project's stage file does not read.
    FlowFile,
    /// A line of the Problems list.
    Problem,
    /// A scheduled run failed.
    ScheduleFailed,
    /// A scheduled run was missed.
    ScheduleMissed,
    /// A kind a newer daemon sent.
    #[serde(other)]
    Unknown,
}

impl Kind {
    /// The kind in words.
    pub fn words(self) -> &'static str {
        match self {
            Self::StartFailed => "start failed",
            Self::StageHeld => "stage held",
            Self::FlowFile => "flow file",
            Self::Problem => "problem",
            Self::ScheduleFailed => "schedule failed",
            Self::ScheduleMissed => "schedule missed",
            Self::Unknown => "notice",
        }
    }
}

/// How a scheduled run went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RunOutcome {
    /// It ran and failed.
    Failed,
    /// It did not run when it was due.
    Missed,
}

/// The condition a record is about, the same for every observation of it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Source {
    /// The start of one role's agent, whatever attempt it is at.
    Start(Key),
    /// An issue's wait for a person.
    Held {
        /// The issue.
        issue: IssueId,
        /// What it waits on.
        wait: WaitKind,
        /// The wait's words, for a wait that names a stage.
        at: String,
    },
    /// A pull request only a person merges.
    Merge {
        /// The issue.
        issue: IssueId,
        /// The pull request's repository.
        repo: ProjectId,
        /// Its number.
        number: String,
    },
    /// A project's stage file.
    Flow(ProjectId),
    /// One outcome of one scheduled run.
    Run {
        /// The project.
        project: ProjectId,
        /// The run's number in its project.
        run: u64,
        /// How it went wrong.
        outcome: RunOutcome,
    },
    /// A line of the Problems list, by its key.
    Problem {
        /// Whose problem it is.
        owner: Stream,
        /// The key, without a commit it names.
        key: String,
    },
}

impl Source {
    /// Both ways the scheduled run `run` of `project` can go wrong.
    pub(crate) fn of_run(project: &ProjectId, run: u64) -> [Self; 2] {
        [RunOutcome::Missed, RunOutcome::Failed].map(|outcome| Self::Run {
            project: project.clone(),
            run,
            outcome,
        })
    }

    /// The stream whose claimant keeps the record.
    pub fn owner(&self) -> Stream {
        match self {
            Self::Start(key) => key.stream(),
            Self::Held { issue, .. } | Self::Merge { issue, .. } => Stream::Issue(issue.clone()),
            Self::Flow(project) | Self::Run { project, .. } => Stream::Project(project.clone()),
            Self::Problem { owner, .. } => owner.clone(),
        }
    }

    /// The kind of record it makes.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Start(_) => Kind::StartFailed,
            Self::Held { .. } | Self::Merge { .. } => Kind::StageHeld,
            Self::Flow(_) => Kind::FlowFile,
            Self::Run { outcome, .. } => match outcome {
                RunOutcome::Failed => Kind::ScheduleFailed,
                RunOutcome::Missed => Kind::ScheduleMissed,
            },
            Self::Problem { .. } => Kind::Problem,
        }
    }

    /// Whether `new` says what `old` does. The numbers in a problem's line may differ: a
    /// count of failures or the time of the next attempt is no change to tell.
    fn says(&self, old: &str, new: &str) -> bool {
        let words = |s: &str| -> String { s.chars().filter(|c| !c.is_ascii_digit()).collect() };
        old == new || (matches!(self, Self::Problem { .. }) && words(old) == words(new))
    }
}

/// One condition told to every front end, from when it began until it clears.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Its id, never given to another occurrence.
    pub id: String,
    /// What kind of condition it is.
    pub kind: Kind,
    /// The project it is about, if it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// The issue it is about, if it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    /// What to show: one line of at most [`TEXT`] characters.
    pub text: String,
    /// Its revision, larger after each change.
    pub version: u64,
    /// When it began, in milliseconds since 1970.
    pub began_ms: u64,
    /// When it ended; none while it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
}

/// A record whose condition lasts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    /// The condition.
    pub source: Source,
    /// The record.
    pub notice: Record,
    /// Whether a person dismissed it: it is hidden until the condition clears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
}

/// What one stream's claimant keeps of notices. The count stays when no record does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owned {
    /// How many records have begun in the stream.
    pub begun: u64,
    /// The records whose condition lasts, dismissed ones included, by when they began.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live: Vec<Live>,
}

/// One step of a record's life.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// The condition appeared.
    Began {
        /// How many records have begun in the stream, this one included.
        begun: u64,
        /// The condition.
        source: Source,
        /// The record.
        notice: Record,
    },
    /// The condition lasts and its text changed.
    Reworded {
        /// The record's id.
        id: String,
        /// The new text.
        text: String,
        /// The version it now has.
        version: u64,
    },
    /// A person hid it until the condition clears.
    Dismissed {
        /// The record's id.
        id: String,
        /// The version it now has.
        version: u64,
    },
    /// The condition cleared.
    Ended {
        /// The record's id.
        id: String,
        /// When, in milliseconds since 1970.
        at_ms: u64,
    },
}

/// `text` as a record carries it: one line, without credentials, of at most [`TEXT`]
/// characters.
pub fn bounded(text: &str) -> String {
    let line = crate::redact::text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match line.char_indices().nth(TEXT) {
        Some(_) => line.chars().take(TEXT - 1).chain(['…']).collect(),
        None => line,
    }
}

/// A condition as it was just looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Observed {
    source: Source,
    /// What to say of it; none when it has cleared.
    text: Option<String>,
}

impl Observed {
    pub(crate) fn seen(source: Source, text: String) -> Self {
        Self {
            source,
            text: Some(text),
        }
    }

    pub(crate) fn cleared(source: Source) -> Self {
        Self { source, text: None }
    }
}

/// The id of the `n`th record of `owner`.
fn id(owner: &Stream, n: u64) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(format!("{} {}", owner.kind(), owner.key()));
    let name: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("{name}-{n}")
}

/// Whether the problem under `key` is told by a notice of its own kind, or says only that a
/// start is still under way or that a schedule waits.
pub(crate) fn told_otherwise(key: &str) -> bool {
    key.starts_with("launch ")
        || key.contains(&format!("'s {} at ", crate::flow::FILE))
        || key.ends_with(crate::schedule::LAST_RUN)
        || key.ends_with(crate::schedule::WAITING)
}

impl World {
    /// The stream whose claimant keeps the record of the problem under `key`: the one that
    /// owns what the line is worked out from, or this daemon's own for what it alone sees.
    pub(crate) fn problem_owner(&self, key: &str) -> Stream {
        let project = |p: &str| Stream::Project(ProjectId::new(p));
        let issue = |id: &str| IssueId::parse(id).map(Stream::Issue);
        if let Some(rest) = key.strip_prefix("gave up: ") {
            if let Some(on) = rest.split_once(": ").and_then(|(id, _)| issue(id)) {
                return on;
            }
        } else if let Some(rest) = key.strip_prefix("schedules of ") {
            return project(rest.split_once(", ").map_or(rest, |(p, _)| p));
        } else if let Some(rest) = key.strip_prefix("after merge of ") {
            return project(rest.split_once(" (").map_or(rest, |(p, _)| p));
        } else if let Some((_, id)) = key
            .strip_prefix("run stage ")
            .and_then(|rest| rest.rsplit_once(" of "))
        {
            return issue(id).unwrap_or(Stream::Global);
        } else if ["quota ", "analyst of ", "summary "]
            .iter()
            .any(|p| key.starts_with(p))
            || crate::outage::of_outage(key)
        {
            return Stream::Global;
        } else if crate::host::of_a_stopped_agent(key) {
            let agent = key.split_once(": ").map_or(key, |(_, id)| id);
            return self
                .agents
                .get(&crate::ids::AgentId::new(agent))
                .and_then(|a| a.issue.clone())
                .map_or(Stream::Global, Stream::Issue);
        } else if let Some((p, _)) =
            key.split_once(&format!("'s {}", crate::files::File::Project.path()))
        {
            return project(p);
        }
        self.origin()
    }

    /// The work whose latest start is `agent`'s; none when another start came after it.
    pub(crate) fn latest_start(&self, agent: &crate::ids::AgentId) -> Option<&Key> {
        self.launches
            .iter()
            .find(|(_, attempts)| attempts.last().is_some_and(|a| a.agent == *agent))
            .map(|(key, _)| key)
    }

    /// Whether the loop still wants an agent for `key`, whatever keeps it from starting one.
    pub(crate) fn start_wanted(&self, key: &Key) -> bool {
        match key {
            Key::Issue { issue, role } | Key::Seat { issue, role, .. } => {
                let Some(i) = self.issues.get(issue) else {
                    return false;
                };
                if self.stopped_issues.contains_key(issue) || !self.needs(i, *role) {
                    return false;
                }
                let Key::Seat { stage, seat, .. } = key else {
                    return true;
                };
                match (&i.flow, seat) {
                    (None, _) => true,
                    (Some(flow), None) => {
                        flow.execution(stage).is_some() || i.review_for(Some(stage)).is_some()
                    }
                    (Some(_), Some(seat)) => i
                        .review_for(Some(stage))
                        .is_some_and(|r| r.seats.contains(seat) && !r.seat_done(seat)),
                }
            }
            Key::Group { group, role } => match role {
                crate::model::Role::Investigator => {
                    self.investigating(group).is_some_and(|i| !i.done)
                }
                crate::model::Role::Analyst => self.analysing(group).is_some_and(|a| !a.done),
                _ => false,
            },
        }
    }

    /// Each wait for a person and each stage file that does not read, with its text, in the
    /// streams this daemon decides.
    pub(crate) fn states_to_tell(&self) -> Vec<(Source, String)> {
        let _graphs = crate::milestone_run::GraphPass::begin();
        let mut pass = crate::workflow::Pass::default();
        let mut flows = std::collections::BTreeMap::new();
        let mut out = Vec::new();
        for i in self.issues.values() {
            if i.stage == Stage::Done || !self.decides(&Stream::Issue(i.id.clone())) {
                continue;
            }
            let about = format!("{} {}", i.id, i.title);
            let mut held = |wait: WaitKind, at: String, words: &str| {
                out.push((
                    Source::Held {
                        issue: i.id.clone(),
                        wait,
                        at,
                    },
                    format!("{about}: {words}"),
                ));
            };
            if let Some(agent) = self.stopped_by(&i.id) {
                held(
                    WaitKind::Stopped,
                    String::new(),
                    &format!("stopped by a person ({agent})"),
                );
            } else if self.controlled(&i.id) && !self.paused(i) && self.unblocked(i) {
                let project = flows
                    .entry(&i.id.project)
                    .or_insert_with(|| self.project_flow(&i.id.project));
                let mut waits = Vec::new();
                self.workflow_waits(i, self.flow_for_view(i, project, &mut pass), &mut waits);
                for wait in waits {
                    held(wait.kind, wait.words.clone(), &wait.words);
                }
            }
            if i.stage == Stage::New {
                for wait in self.stage_waits(i) {
                    if wait.kind == WaitKind::PersonIntake {
                        held(
                            wait.kind,
                            String::new(),
                            &format!("waits for {}", wait.words),
                        );
                    }
                }
            }
            if let Some((repo, number, _)) = self.person_to_merge(i) {
                let pull = self
                    .addresses
                    .get(&repo)
                    .and_then(|a| a.pull(&number))
                    .unwrap_or_else(|| format!("pull request {number} of {repo}"));
                out.push((
                    Source::Merge {
                        issue: i.id.clone(),
                        repo,
                        number,
                    },
                    format!("{about}: waits for a person to merge {pull}"),
                ));
            }
        }
        for p in self.projects.values() {
            if !p.leaving
                && self.decides(&Stream::Project(p.id.clone()))
                && let Some(why) = self.flow_problem(&p.id)
            {
                out.push((
                    Source::Flow(p.id.clone()),
                    format!(
                        "{}'s {}: {}",
                        p.id,
                        crate::flow::FILE,
                        crate::files::without_excerpt(&why)
                    ),
                ));
            }
        }
        out
    }

    fn unblocked(&self, issue: &crate::model::Issue) -> bool {
        issue
            .blockers()
            .all(|id| self.issues.get(id).is_some_and(|b| b.stage == Stage::Done))
    }

    /// The records every front end shows, by owner and when each began.
    pub fn shown_notices(&self) -> impl Iterator<Item = &Record> {
        self.notices
            .values()
            .flat_map(|o| &o.live)
            .filter(|l| !l.dismissed)
            .map(|l| &l.notice)
    }

    /// The lasting record `id` with its owner, unless a person dismissed it.
    pub fn shown_notice(&self, id: &str) -> Option<(&Stream, &Record)> {
        self.notices.iter().find_map(|(owner, o)| {
            o.live
                .iter()
                .find(|l| l.notice.id == id && !l.dismissed)
                .map(|l| (owner, &l.notice))
        })
    }

    /// The record `id` while its condition lasts, dismissed or not.
    pub fn lasting_notice(&self, id: &str) -> Option<&Live> {
        self.notices
            .values()
            .flat_map(|o| &o.live)
            .find(|l| l.notice.id == id)
    }

    fn live_notice(&self, source: &Source) -> Option<&Live> {
        self.notices
            .get(&source.owner())?
            .live
            .iter()
            .find(|l| l.source == *source)
    }

    /// The event `observed` makes of the records as they are.
    pub(crate) fn notice_event(&self, observed: &Observed, now_ms: u64) -> Option<Event> {
        match &observed.text {
            Some(text) => self.notice_seen(&observed.source, text, now_ms),
            None => self.notice_cleared(&observed.source, now_ms),
        }
    }

    /// The event for `source` seen now with `text`; none when its record says so already.
    fn notice_seen(&self, source: &Source, text: &str, now_ms: u64) -> Option<Event> {
        let owner = source.owner();
        let text = bounded(&crate::view::without_paths(self, text));
        let change = match self.live_notice(source) {
            Some(live) if source.says(&live.notice.text, &text) => return None,
            Some(live) => Change::Reworded {
                id: live.notice.id.clone(),
                text,
                version: live.notice.version + 1,
            },
            None => {
                let begun = self.notices.get(&owner).map_or(0, |o| o.begun) + 1;
                let (project, issue) = match &owner {
                    Stream::Global | Stream::Origin(_) => (None, None),
                    Stream::Project(p) => (Some(p.clone()), None),
                    Stream::Issue(i) => (Some(i.project.clone()), Some(i.clone())),
                };
                Change::Began {
                    begun,
                    source: source.clone(),
                    notice: Record {
                        id: id(&owner, begun),
                        kind: source.kind(),
                        project,
                        issue,
                        text,
                        version: 1,
                        began_ms: now_ms,
                        ended_ms: None,
                    },
                }
            }
        };
        Some(Event::NoticeChanged {
            owner,
            change: Box::new(change),
        })
    }

    /// The event for `source` seen to have cleared; none when it has no record.
    fn notice_cleared(&self, source: &Source, now_ms: u64) -> Option<Event> {
        self.live_notice(source).map(|live| Event::NoticeChanged {
            owner: source.owner(),
            change: Box::new(Change::Ended {
                id: live.notice.id.clone(),
                at_ms: now_ms,
            }),
        })
    }

    /// The event that hides the record `id`, or why there is none to hide.
    pub(crate) fn notice_dismissed(&self, id: &str) -> Result<Event, String> {
        let (owner, record) = self.shown_notice(id).ok_or_else(|| no_notice(id))?;
        Ok(Event::NoticeChanged {
            owner: owner.clone(),
            change: Box::new(Change::Dismissed {
                id: id.to_string(),
                version: record.version + 1,
            }),
        })
    }

    /// Takes in one step of a record's life as its owner wrote it.
    pub(crate) fn change_notice(&mut self, owner: &Stream, change: &Change) {
        let o = self.notices.entry(owner.clone()).or_default();
        let find = |live: &mut Vec<Live>, id: &str| live.iter().position(|l| l.notice.id == id);
        match change {
            Change::Began {
                begun,
                source,
                notice,
            } => {
                o.begun = o.begun.max(*begun);
                o.live.retain(|l| l.source != *source);
                o.live.push(Live {
                    source: source.clone(),
                    notice: notice.clone(),
                    dismissed: false,
                });
            }
            Change::Reworded { id, text, version } => {
                if let Some(at) = find(&mut o.live, id) {
                    o.live[at].notice.text.clone_from(text);
                    o.live[at].notice.version = *version;
                }
            }
            Change::Dismissed { id, version } => {
                if let Some(at) = find(&mut o.live, id) {
                    o.live[at].dismissed = true;
                    o.live[at].notice.version = *version;
                }
            }
            Change::Ended { id, .. } => {
                if let Some(at) = find(&mut o.live, id) {
                    o.live.remove(at);
                }
            }
        }
    }
}

/// Why a command about the record `id` is refused when none lasts.
pub(crate) fn no_notice(id: &str) -> String {
    format!("there is no notice {id}: it ended or was dismissed")
}

/// What `temet-work notices` prints of `records`: a line each with the id, version, kind
/// and text, or a JSON array.
pub fn listing<'a>(records: impl Iterator<Item = &'a Record>, json: bool) -> String {
    if json {
        let records: Vec<&Record> = records.collect();
        return serde_json::to_string(&records).unwrap_or_default();
    }
    let lines: String = records
        .map(|r| format!("{} v{} {}: {}\n", r.id, r.version, r.kind.words(), r.text))
        .collect();
    if lines.is_empty() {
        "no notices\n".into()
    } else {
        lines
    }
}

/// The records that last, as the last commits left them, in the order they began.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Board {
    live: std::collections::BTreeMap<String, (Record, bool)>,
}

impl Board {
    /// What `world` keeps.
    pub fn of(world: &World) -> Self {
        Self {
            live: world
                .notices
                .values()
                .flat_map(|o| &o.live)
                .map(|l| (l.notice.id.clone(), (l.notice.clone(), l.dismissed)))
                .collect(),
        }
    }

    /// Every record shown, as the changes that give a front end all of them.
    pub fn puts(&self) -> Vec<crate::follow::Change> {
        self.live
            .values()
            .filter(|(_, dismissed)| !dismissed)
            .map(|(r, _)| crate::follow::Change::Put(crate::follow::Item::Notice(r.clone())))
            .collect()
    }

    /// The changes that turn a front end's copy of this board into one of `next`.
    pub fn until(&self, next: &Self) -> Vec<crate::follow::Change> {
        let shown = |b: &Self| -> Vec<Record> {
            let shown = b.live.values().filter(|(_, dismissed)| !dismissed);
            shown.map(|(r, _)| r.clone()).collect()
        };
        let (had, has) = (shown(self), shown(next));
        let gone = had
            .iter()
            .filter(|r| !has.iter().any(|n| n.id == r.id))
            .map(|r| crate::follow::Change::Gone(crate::follow::Key::Notice(r.id.clone())));
        has.iter()
            .filter(|r| !had.contains(r))
            .map(|r| crate::follow::Change::Put(crate::follow::Item::Notice(r.clone())))
            .chain(gone)
            .collect()
    }

    /// Takes in `change` and gives what a front end hears of it; none for a record it does
    /// not show.
    pub fn apply(&mut self, change: &Change) -> Option<crate::follow::Change> {
        use crate::follow::{Change as Told, Item, Key as At};
        let gone = |id: &str| Told::Gone(At::Notice(id.to_string()));
        match change {
            Change::Began { notice, .. } => {
                let held = self.live.insert(notice.id.clone(), (notice.clone(), false));
                (held.as_ref().map(|(r, _)| r) != Some(notice))
                    .then(|| Told::Put(Item::Notice(notice.clone())))
            }
            Change::Reworded { id, text, version } => {
                let (record, dismissed) = self.live.get_mut(id)?;
                if record.version >= *version {
                    return None;
                }
                record.text.clone_from(text);
                record.version = *version;
                (!*dismissed).then(|| Told::Put(Item::Notice(record.clone())))
            }
            Change::Dismissed { id, version } => {
                let (record, dismissed) = self.live.get_mut(id)?;
                record.version = *version;
                (!std::mem::replace(dismissed, true)).then(|| gone(id))
            }
            Change::Ended { id, .. } => {
                let (_, dismissed) = self.live.remove(id)?;
                (!dismissed).then(|| gone(id))
            }
        }
    }
}

#[cfg(test)]
#[path = "notice_tests.rs"]
mod tests;
