//! Eval cases: each merged issue of a project as a [`Case`] with its base, head, tests
//! and text, kept for implement when [`judge`] says so, on a [`side`] with canaries,
//! and read only by a person.

use temet_work_model::cases::count_try;
pub use temet_work_model::cases::{
    CANARIES_PER_SIDE, CANARY_COMMAND, CASE_TEST, CASE_WITHIN, Case, CaseBody, CaseProject,
    CaseRow, CaseState, CaseWhole, DIFF_BYTES, Found, Implement, Listed, Refusal, Side, TESTS_VAR,
    TRIES_PER_PASS, TextFrom, Tried, case_text, judge, list_text, listed, side,
};

use crate::effect::Effect;
use crate::ids::{MachineId, ProjectId};
use crate::model::Stage;
use crate::settings::Scope;
use crate::world::World;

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
            .find(|f| &f.project == project && self.keeps(f))
            .map_or_else(|| self.here().clone(), |f| f.machine.clone())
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
                    if c.wants_run() && self.project_held(project).is_none() {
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

#[cfg(test)]
#[path = "cases_tests.rs"]
mod tests;
