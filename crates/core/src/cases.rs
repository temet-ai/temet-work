//! Eval cases: each merged issue of a project as a [`Case`] with its base, head, tests
//! and text, kept for implement when [`judge`] says so, on a [`side`] with canaries,
//! and read only by a person.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::effect::Effect;
use crate::ids::{MachineId, ProjectId};
use crate::model::Stage;
use crate::settings::Scope;
use crate::tests_changed::{BugRun, RunOutcome};
use crate::world::{LOCAL, World};

/// How many canaries each side holds once it has that many kept cases.
pub const CANARIES_PER_SIDE: usize = 5;

/// The test command of a canary: it cannot pass.
pub const CANARY_COMMAND: &str = "exit 1";

/// How long a case's run may take, both commits and the checkouts: the most
/// the build's default runner gives one program.
pub const CASE_WITHIN: std::time::Duration = std::time::Duration::from_secs(600);

/// How many times a case that cannot be judged is tried in one pass of a
/// build; after that it waits for the next `cases build`.
pub const TRIES_PER_PASS: u32 = 2;

/// The setting that names the command that runs a case's tests.
pub const CASE_TEST: &str = "case_test";

/// The environment variable a case's test command gets: the test paths, one
/// per line.
pub const TESTS_VAR: &str = "TEMET_WORK_CASE_TESTS";

/// The most bytes of a merged diff a case keeps; a larger one is refused.
pub const DIFF_BYTES: usize = 16 * 1024 * 1024;

/// Which set a case is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The working set, which an analyst may read.
    Working,
    /// The holdout, which only a person reads.
    Holdout,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

impl Side {
    /// The side in a word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Holdout => "holdout",
            Self::Unknown => "unknown",
        }
    }
}

/// The side of the case `key` of `project`: the holdout when the 64-bit
/// FNV-1a hash of `project#key` is 0 modulo 5, about one case in five.
pub fn side(project: &ProjectId, key: &str) -> Side {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let id = format!("{project}#{key}");
    let hash = id
        .bytes()
        .fold(OFFSET, |h, b| (h ^ u64::from(b)).wrapping_mul(PRIME));
    if hash % 5 == 0 {
        Side::Holdout
    } else {
        Side::Working
    }
}

/// How far a case has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseState {
    /// The code host or the daemon named it; nothing is read yet.
    Listed,
    /// Its commits, diff and test files are read.
    Found,
    /// It is finished and never changes again.
    Finished,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

/// What became of a case's use for implement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Implement {
    /// Its tests fail at the base and pass at the head.
    Kept,
    /// It is refused, for the reason.
    Refused(Refusal),
}

/// Where a case's issue text came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextFrom {
    /// The text at the issue's first step, as the daemon kept it.
    Start,
    /// The tracker's text as it stood at the merge, from its edit history.
    Merge,
    /// The text read when the case was built: the tracker keeps no history,
    /// or its history cannot say what the text was at the merge.
    Now,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

impl TextFrom {
    /// The word `cases` prints.
    pub fn word(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Merge => "merge",
            Self::Now => "now",
            Self::Unknown => "unknown",
        }
    }
}

/// Why a case, or its use for implement, is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// No merged pull request closed the issue.
    NoMergedPull,
    /// More than one merged pull request closed it.
    SeveralPulls,
    /// Its change spans several repositories.
    SeveralRepos,
    /// The code host does not say which pull request closed an issue.
    NotOffered {
        /// What the code host said.
        what: String,
    },
    /// Its diff is over [`DIFF_BYTES`].
    TooLarge,
    /// Its pull request or commits could not be read now; tried again.
    Unreadable {
        /// Why.
        why: String,
    },
    /// No `case_test` setting names the test command.
    NoTestCommand,
    /// The change adds or changes no test file.
    NoTestFile,
    /// Its tests pass at the base commit.
    PassesAtBase,
    /// Its tests fail at the merged commit.
    FailsAtHead {
        /// The last lines of the run at the head.
        tail: String,
    },
    /// Its tests could not be judged now (timed out, another run held the
    /// worktree, an exec error); tried again.
    NotRun {
        /// Why.
        why: String,
    },
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

impl Refusal {
    /// The reason, in words.
    pub fn reason(&self) -> String {
        match self {
            Self::NoMergedPull => "no merged pull request closed it".into(),
            Self::SeveralPulls => "several merged pull requests closed it".into(),
            Self::SeveralRepos => "its change spans several repositories".into(),
            Self::NotOffered { what } => what.clone(),
            Self::TooLarge => "its diff is over 16 MB".into(),
            Self::Unreadable { why } => format!("could not be read: {why}"),
            Self::NoTestCommand => "no case_test setting names the test command".into(),
            Self::NoTestFile => "the change adds or changes no test file".into(),
            Self::PassesAtBase => "passes at the base commit".into(),
            Self::FailsAtHead { .. } => "fails at the merged commit".into(),
            Self::NotRun { why } => format!("not run: {why}"),
            Self::Unknown => "a reason this build does not know".into(),
        }
    }

    /// Whether it is for good: a case refused so is finished. One that is not
    /// is tried again.
    pub fn is_final(&self) -> bool {
        !matches!(self, Self::Unreadable { .. } | Self::NotRun { .. })
    }
}

/// How often a case has been tried in a pass of its project's build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    /// The pass ([`CaseProject::pass`]).
    pub pass: u64,
    /// The tries in it that could not judge the case.
    pub count: u32,
}

/// One eval case: the meta the world keeps. The diff and the text are kept in
/// the store only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    /// The project.
    pub project: ProjectId,
    /// The issue's key in the project's tracker, or `canary-N`.
    pub key: String,
    /// Its set.
    pub side: Side,
    /// For a canary, the key of the kept case it copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canary_of: Option<String>,
    /// When its pull request merged, in milliseconds since 1970; 0 when not
    /// known.
    #[serde(default)]
    pub merged_ms: u64,
    /// The merged pull request's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<String>,
    /// The ref its head is fetched by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_ref: Option<String>,
    /// The merged pull request's head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The commit that merged it on the default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
    /// Where the head last left the default branch: the tests run here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The commit the issue's first step started from, when the daemon kept
    /// one; not used for the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_base: Option<String>,
    /// The key of the issue's text at its first step, in the project's texts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_key: Option<String>,
    /// The test files the diff adds or changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<String>,
    /// The command that runs them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Where its text came from, once it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_from: Option<TextFrom>,
    /// The last run of its tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<BugRun>,
    /// How far it has got.
    pub state: CaseState,
    /// The refusal of the whole case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
    /// What became of its use for implement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implement: Option<Implement>,
    /// The machine it holds a build slot on, while its run waits or runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<MachineId>,
    /// Its tries in a pass that could not judge it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tried: Option<Tried>,
    /// Why its last try could not judge it, while it is not finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Its set version, once finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
}

impl Case {
    /// A case the code host or the daemon named, on its side.
    pub fn listed(project: &ProjectId, key: &str, pull: Option<String>, merged_ms: u64) -> Self {
        Self {
            project: project.clone(),
            key: key.to_string(),
            side: side(project, key),
            canary_of: None,
            merged_ms,
            pull,
            pull_ref: None,
            head: None,
            merge: None,
            base: None,
            start_base: None,
            text_key: None,
            tests: Vec::new(),
            command: None,
            text_from: None,
            run: None,
            state: CaseState::Listed,
            refused: None,
            implement: None,
            slot: None,
            tried: None,
            why: None,
            version: None,
        }
    }

    /// Whether it is finished.
    pub fn finished(&self) -> bool {
        self.state == CaseState::Finished
    }

    /// Whether it is kept for implement.
    pub fn kept(&self) -> bool {
        self.implement == Some(Implement::Kept)
    }

    /// Whether it is a canary.
    pub fn is_canary(&self) -> bool {
        self.canary_of.is_some()
    }

    /// Its tries in `pass` that could not judge it.
    pub fn tries_in(&self, pass: u64) -> u32 {
        self.tried.filter(|t| t.pass == pass).map_or(0, |t| t.count)
    }

    /// Whether its run is due: it is found, not judged, and has a command and
    /// tests.
    pub fn wants_run(&self) -> bool {
        self.state == CaseState::Found
            && self.implement.is_none()
            && self.refused.is_none()
            && self.command.is_some()
            && !self.tests.is_empty()
    }

    /// Whether its text is due: it is found and has none.
    pub fn wants_text(&self) -> bool {
        self.state == CaseState::Found && self.refused.is_none() && self.text_from.is_none()
    }

    /// Where it stands, in a line, for `cases`.
    pub fn standing(&self) -> String {
        if let Some(r) = &self.refused {
            return if r.is_final() {
                format!("refused: {}", r.reason())
            } else {
                format!("not finished: {}", r.reason())
            };
        }
        if !self.finished() {
            return match &self.why {
                Some(why) => format!("not finished: {why}"),
                None => "not finished: being built".into(),
            };
        }
        match &self.implement {
            Some(Implement::Kept) => "kept for implement".into(),
            Some(Implement::Refused(r)) => format!("refused for implement: {}", r.reason()),
            None => "not judged for implement".into(),
        }
    }
}

/// A project whose cases a person asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseProject {
    /// How many builds a person has asked for: each starts a pass in which
    /// every unfinished case is tried again.
    pub pass: u64,
    /// When the code host last listed its merged issues; none while a listing
    /// is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_ms: Option<u64>,
    /// When the last listing was made, which the next one lists from; none
    /// for a whole listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<u64>,
}

/// One issue the code host listed as closed by a merged pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// The issue's key.
    pub key: String,
    /// The merged pull requests that closed it, by number: more than one is
    /// refused.
    #[serde(default)]
    pub pulls: Vec<String>,
    /// When the last of them merged, in milliseconds since 1970.
    #[serde(default)]
    pub merged_ms: u64,
}

/// What the code host found of a case's pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The merged pull request's number.
    pub pull: String,
    /// The ref its head is fetched by.
    pub pull_ref: String,
    /// Its head.
    pub head: String,
    /// The commit that merged it.
    pub merge: String,
    /// Where the head last left the default branch.
    pub base: String,
    /// The test files the diff adds or changes.
    pub tests: Vec<String>,
    /// When it merged, in milliseconds since 1970.
    #[serde(default)]
    pub merged_ms: u64,
}

/// Whether `run` keeps a case for implement: its tests fail at the base and
/// pass at the head. A run that passes at the base, or fails at the head, is
/// refused for good; one that did not run at either is tried again.
pub fn judge(run: &BugRun) -> Result<(), Refusal> {
    use RunOutcome::{Failed, Passed};
    match (run.at_base.outcome, run.at_head.outcome) {
        (Failed, Passed) => Ok(()),
        (Passed, _) => Err(Refusal::PassesAtBase),
        (Failed, Failed) => Err(Refusal::FailsAtHead {
            tail: run.at_head.tail.clone(),
        }),
        (Failed, _) => Err(Refusal::NotRun {
            why: format!("at the head: {}", last_line(&run.at_head.tail)),
        }),
        _ => Err(Refusal::NotRun {
            why: format!("at the base: {}", last_line(&run.at_base.tail)),
        }),
    }
}

/// The last line of a run's kept output that says something, as the one-line
/// reason a case was not run; its whole tail stays on the case.
fn last_line(tail: &str) -> &str {
    tail.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("it printed nothing")
}

impl World {
    /// The set version of `project`: the highest version of its cases, 0
    /// when none is finished.
    pub fn case_version(&self, project: &ProjectId) -> u64 {
        self.cases
            .range((project.clone(), String::new())..)
            .take_while(|((p, _), _)| p == project)
            .filter_map(|(_, c)| c.version)
            .max()
            .unwrap_or(0)
    }

    /// The cases of `project`, by key.
    pub fn cases_of(&self, project: &ProjectId) -> impl Iterator<Item = &Case> + '_ {
        let project = project.clone();
        self.cases
            .range((project.clone(), String::new())..)
            .take_while(move |((p, _), _)| *p == project)
            .map(|(_, c)| c)
    }

    /// The case of `project` worked on now: the unfinished one with the
    /// fewest tries in this pass, then the earliest merge, then the key, that
    /// may still be tried in this pass. None before the first listing.
    pub fn current_case(&self, project: &ProjectId) -> Option<&Case> {
        let p = self.case_projects.get(project)?;
        p.listed_ms?;
        self.cases_of(project)
            .filter(|c| !c.finished() && c.tries_in(p.pass) < TRIES_PER_PASS)
            .min_by_key(|c| (c.tries_in(p.pass), c.merged_ms, c.key.clone()))
    }

    /// The machine `project`'s case runs on: that of its first work folder,
    /// else this one.
    pub fn case_machine(&self, project: &ProjectId) -> MachineId {
        self.folders
            .values()
            .find(|f| &f.project == project)
            .map_or_else(|| MachineId::new(LOCAL), |f| f.machine.clone())
    }

    /// How many cases hold a build slot on `machine`.
    pub(crate) fn case_slots(&self, machine: &MachineId) -> usize {
        self.cases
            .values()
            .filter(|c| c.slot.as_ref() == Some(machine))
            .count()
    }

    /// Gives a build slot to each project's current case whose run is due, when its
    /// machine has one spare and no issue waits for one there; a case whose run is not
    /// due gives its slot up.
    pub(crate) fn settle_case_slots(&mut self) {
        for c in self.cases.values_mut() {
            if c.slot.is_some() && !c.wants_run() {
                c.slot = None;
            }
        }
        let projects: Vec<ProjectId> = self.case_projects.keys().cloned().collect();
        for project in projects {
            let Some(c) = self.current_case(&project) else {
                continue;
            };
            if !c.wants_run() || c.slot.is_some() {
                continue;
            }
            let key = (project.clone(), c.key.clone());
            let machine = self.case_machine(&project);
            let waited = self.issues.values().any(|i| {
                self.slot_short(i).as_ref() == Some(&machine)
                    || self.author_slot_wait(i).as_ref() == Some(&machine)
            });
            if self.slot_spare(&machine)
                && !waited
                && let Some(c) = self.cases.get_mut(&key)
            {
                c.slot = Some(machine);
            }
        }
    }

    /// What the cases need done: each project's listing while one is due,
    /// then its current case's read of its pull request, its text and its
    /// run. A run waits while the daemon is held; reads go on.
    pub(crate) fn missing_cases(&self) -> Vec<Effect> {
        let mut out = Vec::new();
        for (project, p) in &self.case_projects {
            if !self.projects.contains_key(project) {
                continue;
            }
            if p.listed_ms.is_none() {
                out.push(Effect::ListCases {
                    project: project.clone(),
                    since_ms: p.since_ms,
                });
                continue;
            }
            let Some(c) = self.current_case(project) else {
                continue;
            };
            match c.state {
                CaseState::Listed => out.push(Effect::FindCase {
                    project: project.clone(),
                    key: c.key.clone(),
                    pull: c.pull.clone(),
                }),
                CaseState::Found => {
                    if c.wants_text() {
                        out.push(Effect::ReadCaseText {
                            project: project.clone(),
                            key: c.key.clone(),
                            at_ms: c.merged_ms,
                        });
                    }
                    if c.wants_run() && c.slot.is_some() && !self.held {
                        out.push(Effect::RunCase {
                            project: project.clone(),
                            key: c.key.clone(),
                        });
                    }
                }
                CaseState::Finished | CaseState::Unknown => {}
            }
        }
        out
    }

    /// Applies a case event, and keeps a case project's listing due when an
    /// issue of it reaches Done.
    pub(crate) fn apply_case(&mut self, event: &crate::Event) {
        use crate::Event as E;
        match event {
            E::CasesAsked { project } => {
                let p = self.case_projects.entry(project.clone()).or_default();
                p.pass += 1;
                p.listed_ms = None;
                p.since_ms = None;
            }
            E::CasesListed {
                project,
                at_ms,
                listed,
            } => {
                let Some(p) = self.case_projects.get_mut(project) else {
                    return;
                };
                p.listed_ms = Some(*at_ms);
                p.since_ms = Some(*at_ms);
                for l in listed {
                    let key = (project.clone(), l.key.clone());
                    if self.cases.contains_key(&key) {
                        continue;
                    }
                    let mut c =
                        Case::listed(project, &l.key, l.pulls.first().cloned(), l.merged_ms);
                    if l.pulls.len() > 1 {
                        c.refused = Some(Refusal::SeveralPulls);
                    }
                    self.cases.insert(key.clone(), c);
                    self.finish_case(&key);
                }
                let done: Vec<(String, Option<String>, bool)> = self
                    .issues
                    .values()
                    .filter(|i| {
                        &i.id.project == project && i.stage == Stage::Done && !i.merged.is_empty()
                    })
                    .map(|i| {
                        let several = i.merged.len() > 1 || i.pulls.len() > 1;
                        let pull = i
                            .pulls
                            .get(project)
                            .or_else(|| i.pulls.values().next())
                            .cloned();
                        (i.id.key.clone(), pull, several)
                    })
                    .collect();
                for (k, pull, several) in done {
                    let key = (project.clone(), k.clone());
                    if self.cases.contains_key(&key) {
                        continue;
                    }
                    let mut c = Case::listed(project, &k, pull, 0);
                    if several {
                        c.refused = Some(Refusal::SeveralRepos);
                    }
                    self.cases.insert(key.clone(), c);
                    self.finish_case(&key);
                }
            }
            E::CaseFound {
                project,
                key,
                found,
            } => {
                let command = self.text_at(&Scope::Project(project.clone()), None, "case_test");
                let issue = crate::ids::IssueId::new(project.0.as_str(), key.as_str());
                let mut start_base = None;
                let mut text_key = None;
                for ((_, _), s) in self
                    .steps
                    .range((issue.clone(), 0)..)
                    .take_while(|((i, _), _)| i == &issue)
                {
                    if start_base.is_none() {
                        start_base = s.base.clone();
                    }
                    if text_key.is_none() {
                        text_key = s.issue_text.clone();
                    }
                }
                let k = (project.clone(), key.clone());
                let Some(c) = self.cases.get_mut(&k) else {
                    return;
                };
                if c.finished() {
                    return;
                }
                c.state = CaseState::Found;
                c.refused = None;
                c.why = None;
                c.pull = Some(found.pull.clone());
                c.pull_ref = Some(found.pull_ref.clone());
                c.head = Some(found.head.clone());
                c.merge = Some(found.merge.clone());
                c.base = Some(found.base.clone());
                c.tests = found.tests.clone();
                if found.merged_ms > 0 {
                    c.merged_ms = found.merged_ms;
                }
                c.start_base = start_base;
                if let Some(t) = text_key {
                    c.text_key = Some(t);
                    c.text_from = Some(TextFrom::Start);
                }
                c.command = command;
                if c.command.is_none() {
                    c.implement = Some(Implement::Refused(Refusal::NoTestCommand));
                } else if c.tests.is_empty() {
                    c.implement = Some(Implement::Refused(Refusal::NoTestFile));
                }
                self.finish_case(&k);
            }
            E::CaseRefused {
                project,
                key,
                refusal,
            } => {
                let k = (project.clone(), key.clone());
                let pass = self.case_pass(project);
                let Some(c) = self.cases.get_mut(&k) else {
                    return;
                };
                if c.finished() {
                    return;
                }
                c.slot = None;
                if refusal.is_final() {
                    c.refused = Some(refusal.clone());
                    self.finish_case(&k);
                } else {
                    c.why = Some(refusal.reason());
                    count_try(c, pass);
                }
            }
            E::CaseText { project, key, from } => {
                let k = (project.clone(), key.clone());
                let pass = self.case_pass(project);
                let Some(c) = self.cases.get_mut(&k) else {
                    return;
                };
                if c.finished() {
                    return;
                }
                match from {
                    Ok(f) => {
                        c.text_from = Some(*f);
                        self.finish_case(&k);
                    }
                    Err(why) => {
                        c.why = Some(format!("its text could not be read: {why}"));
                        count_try(c, pass);
                    }
                }
            }
            E::CaseRan { project, key, run } => {
                let k = (project.clone(), key.clone());
                let pass = self.case_pass(project);
                let Some(c) = self.cases.get_mut(&k) else {
                    return;
                };
                c.slot = None;
                if c.finished() || c.implement.is_some() {
                    return;
                }
                c.run = Some(run.clone());
                match judge(run) {
                    Ok(()) => {
                        c.implement = Some(Implement::Kept);
                        c.why = None;
                    }
                    Err(r) if r.is_final() => {
                        c.implement = Some(Implement::Refused(r));
                        c.why = None;
                    }
                    Err(r) => {
                        c.why = Some(r.reason());
                        count_try(c, pass);
                    }
                }
                self.finish_case(&k);
            }
            _ => {}
        }
    }

    /// The pass of `project`'s build.
    fn case_pass(&self, project: &ProjectId) -> u64 {
        self.case_projects.get(project).map_or(0, |p| p.pass)
    }

    /// Finishes the case at `key` when it is done: its whole refusal is for
    /// good, or its use for implement is judged and its text is in. It takes
    /// the project's next version, and then its side's canaries are made.
    fn finish_case(&mut self, key: &(ProjectId, String)) {
        let version = self.case_version(&key.0) + 1;
        let Some(c) = self.cases.get_mut(key) else {
            return;
        };
        if c.finished() {
            return;
        }
        let whole = c.refused.as_ref().is_some_and(Refusal::is_final);
        let judged = c.implement.is_some() && c.text_from.is_some();
        if !whole && !judged {
            return;
        }
        c.state = CaseState::Finished;
        c.slot = None;
        c.why = None;
        c.version = Some(version);
        if c.kept() && !c.is_canary() {
            let source = c.clone();
            self.add_canary(&source);
        }
    }

    /// Makes a canary of `source`, a newly finished kept case, while its side
    /// holds fewer than [`CANARIES_PER_SIDE`]: a copy whose test is
    /// [`CANARY_COMMAND`], on the same side, with the next version.
    fn add_canary(&mut self, source: &Case) {
        let project = &source.project;
        let of_side = self
            .cases_of(project)
            .filter(|c| c.is_canary() && c.side == source.side)
            .count();
        if of_side >= CANARIES_PER_SIDE {
            return;
        }
        let Some(n) = (1..=2 * CANARIES_PER_SIDE).find(|n| {
            !self
                .cases
                .contains_key(&(project.clone(), format!("canary-{n}")))
        }) else {
            return;
        };
        let key = format!("canary-{n}");
        let canary = Case {
            key: key.clone(),
            canary_of: Some(source.key.clone()),
            command: Some(CANARY_COMMAND.to_string()),
            implement: Some(Implement::Kept),
            state: CaseState::Finished,
            run: None,
            slot: None,
            tried: None,
            why: None,
            refused: None,
            version: Some(self.case_version(project) + 1),
            ..source.clone()
        };
        self.cases.insert((project.clone(), key), canary);
    }
}

/// Counts a try of `c` in `pass`.
fn count_try(c: &mut Case, pass: u64) {
    let count = c.tries_in(pass) + 1;
    c.tried = Some(Tried { pass, count });
}

/// A case's diff and text, which the store alone keeps: a put with one of
/// them keeps the other as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseBody {
    /// The merged diff.
    pub diff: Option<String>,
    /// The issue's text.
    pub text: Option<String>,
}

/// A case as `cases` lists it: its meta, and what the store holds beside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseRow {
    /// The case.
    pub case: Case,
    /// Whether the store holds its diff.
    pub has_diff: bool,
    /// Whether the store holds its text, its own or by its text key.
    pub has_text: bool,
    /// Whether its issue recorded review points or review notes: it is a
    /// review case.
    pub review: bool,
}

/// The cases of `rows` a `cases` read lists as data: the holdout's only with
/// `holdout`.
pub fn listed(rows: &[CaseRow], holdout: bool) -> Vec<Case> {
    rows.iter()
        .filter(|r| holdout || r.case.side != Side::Holdout)
        .map(|r| r.case.clone())
        .collect()
}

/// A case whole, as `cases --case` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseWhole {
    /// The case.
    pub case: Case,
    /// The merged diff.
    pub diff: Option<String>,
    /// The issue's text.
    pub text: Option<String>,
    /// The issue's plan, as recorded.
    pub plan: Option<crate::model::Plan>,
    /// Its review rounds.
    pub rounds: Vec<crate::model::Review>,
    /// The arbiters' rulings on it.
    pub rulings: Vec<crate::model::Decision>,
    /// Notes written by its review and arbitration stages.
    pub notes: Vec<crate::model::Note>,
}

/// The list `cases` prints for `project`: its set version, the counts, the
/// canaries of each side, then each case with where it stands. Holdout cases
/// are counted but not listed unless `holdout`.
pub fn list_text(project: &ProjectId, rows: &[CaseRow], holdout: bool) -> String {
    let version = rows
        .iter()
        .filter_map(|r| r.case.version)
        .max()
        .unwrap_or(0);
    let real: Vec<&CaseRow> = rows.iter().filter(|r| !r.case.is_canary()).collect();
    let finished = real.iter().filter(|r| r.case.finished()).count();
    let kept = real
        .iter()
        .filter(|r| r.case.finished() && r.case.kept())
        .count();
    let mut out = format!(
        "Cases of {project}, set version {version}: {} listed, {finished} finished, {kept} kept \
         for implement, {} not finished\n",
        real.len(),
        real.len() - finished
    );
    for side in [Side::Working, Side::Holdout] {
        let of_side = real.iter().filter(|r| r.case.side == side).count();
        let kept_side = real
            .iter()
            .filter(|r| r.case.side == side && r.case.finished() && r.case.kept())
            .count();
        let canaries = rows
            .iter()
            .filter(|r| r.case.is_canary() && r.case.side == side)
            .count();
        out.push_str(&format!(
            "{}: {of_side} cases, {kept_side} kept, canaries: {canaries} of {CANARIES_PER_SIDE}\n",
            side.word()
        ));
    }
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for r in &real {
        *reasons.entry(r.case.standing()).or_default() += 1;
    }
    out.push_str("By where they stand:\n");
    for (reason, n) in &reasons {
        out.push_str(&format!("  {n} {reason}\n"));
    }
    if !holdout {
        out.push_str("Holdout cases are counted, not listed; --holdout lists them.\n");
    }
    for r in rows {
        if r.case.side == Side::Holdout && !holdout {
            continue;
        }
        let c = &r.case;
        let mut uses = vec!["plan"];
        if r.review {
            uses.push("review");
        }
        if c.finished() && c.kept() {
            uses.push("implement");
        }
        let version = c.version.map_or_else(String::new, |v| format!(" v{v}"));
        let canary = c
            .canary_of
            .as_ref()
            .map_or_else(String::new, |s| format!(" (canary of {s})"));
        let text = c.text_from.map_or("none", TextFrom::word);
        out.push_str(&format!(
            "{}{canary} [{}]{version}: {}; uses: {}; text: {text}\n",
            c.key,
            c.side.word(),
            c.standing(),
            if c.refused.as_ref().is_some_and(Refusal::is_final) {
                "none".to_string()
            } else {
                uses.join(", ")
            }
        ));
    }
    out
}

/// One case whole, as `cases --case` prints it: where it stands, its text and
/// where it came from, its commits, tests and command, both runs' last lines,
/// the plan, review points and rulings recorded, and the diff.
pub fn case_text(whole: &CaseWhole) -> String {
    let c = &whole.case;
    let mut out = format!("Case {} of {} [{}]", c.key, c.project, c.side.word());
    if let Some(v) = c.version {
        out.push_str(&format!(", version {v}"));
    }
    out.push('\n');
    if let Some(of) = &c.canary_of {
        out.push_str(&format!("Canary of {of}: its hidden test cannot pass.\n"));
    }
    out.push_str(&format!("{}\n", c.standing()));
    let line =
        |name: &str, v: &Option<String>| format!("{name}: {}\n", v.as_deref().unwrap_or("none"));
    out.push_str(&line("pull request", &c.pull));
    out.push_str(&line("pull ref", &c.pull_ref));
    out.push_str(&line("base", &c.base));
    out.push_str(&line(
        "start base",
        &c.start_base
            .clone()
            .or_else(|| Some("none recorded for this issue".into())),
    ));
    out.push_str(&line("head", &c.head));
    out.push_str(&line("merge", &c.merge));
    out.push_str(&format!(
        "tests: {}\n",
        if c.tests.is_empty() {
            "none".to_string()
        } else {
            c.tests.join(", ")
        }
    ));
    out.push_str(&line("command", &c.command));
    if let Some(run) = &c.run {
        for (name, r) in [("at the base", &run.at_base), ("at the head", &run.at_head)] {
            out.push_str(&format!("run {name}: {:?}\n", r.outcome).to_lowercase());
            for l in r.tail.lines() {
                out.push_str(&format!("  | {l}\n"));
            }
        }
    }
    out.push_str(&format!(
        "text from: {}\n",
        c.text_from.map_or("none", TextFrom::word)
    ));
    if c.text_from == Some(TextFrom::Now) {
        out.push_str(
            "  (the tracker's history could not say what the text was at the merge, so this is \
             the text when the case was built)\n",
        );
    }
    match &whole.text {
        Some(t) => {
            out.push_str("--- text\n");
            out.push_str(t);
            if !t.ends_with('\n') {
                out.push('\n');
            }
        }
        None => out.push_str("--- text: none held\n"),
    }
    match &whole.plan {
        Some(p) => {
            out.push_str("--- plan\n");
            for (n, check) in p.checks.iter().enumerate() {
                out.push_str(&format!("{}. {}\n", n + 1, check.done_when));
                if !check.proven_by.is_empty() {
                    out.push_str(&format!("   shown by: {}\n", check.proven_by));
                }
            }
            if let Some(b) = &p.bug_test {
                out.push_str(&format!("bug test: {b}\n"));
            }
        }
        None => out.push_str("--- plan: none recorded\n"),
    }
    if whole.rounds.is_empty() {
        out.push_str("--- review points: none recorded\n");
    } else {
        out.push_str("--- review points\n");
        for r in &whole.rounds {
            let verdict = if r.approve { "approve" } else { "block" };
            out.push_str(&format!("round {}: {verdict}\n", r.round));
            for p in &r.points {
                out.push_str(&format!("  - {p}\n"));
            }
        }
    }
    if whole.rulings.is_empty() {
        out.push_str("--- rulings: none recorded\n");
    } else {
        out.push_str("--- rulings\n");
        for d in &whole.rulings {
            let approve = matches!(d.kind, crate::model::DecisionKind::Ruling { approve: true });
            out.push_str(&format!(
                "{}: {}: {}\n",
                if approve { "approve" } else { "send back" },
                d.question,
                d.reason
            ));
        }
    }
    if !whole.notes.is_empty() {
        out.push_str("--- review notes\n");
        for n in &whole.notes {
            out.push_str(&format!("{}\n", n.text));
        }
    }
    match &whole.diff {
        Some(d) => {
            out.push_str("--- diff\n");
            out.push_str(d);
            if !d.ends_with('\n') {
                out.push('\n');
            }
        }
        None => out.push_str("--- diff: none held\n"),
    }
    out
}

#[cfg(test)]
#[path = "cases_tests.rs"]
mod tests;
