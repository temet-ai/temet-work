//! Work on the author's commit before a round reaches its reviewers.

use crate::flow::Run;
use crate::ids::{IssueId, ProjectId};
use crate::model::{Folder, FolderKind, Issue, Role, Stage, Step};
use crate::tests_changed::ReadyTests;
use crate::{Effect, World};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub repo: ProjectId,
    pub action: Action,
    pub head: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Rebase {
        branch: String,
    },
    Check {
        stage: String,
        session: bool,
        run: Run,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultOf {
    Checked {
        commit: String,
        passed: bool,
        tail: String,
    },
    Updated(Update),
    Conflict {
        branch: String,
        base: String,
        files: String,
    },
    Dirty {
        reason: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub head: String,
    pub base: String,
    pub previous: String,
    pub default_branch: String,
    pub merged: Vec<String>,
    pub omitted: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preparation {
    pub sequence: u64,
    jobs: Vec<Job>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    waiting: Vec<Job>,
    submitted: Option<ReadyTests>,
    passes: BTreeSet<(ProjectId, String, String)>,
    pub updates: BTreeMap<ProjectId, Update>,
    old_heads: BTreeMap<ProjectId, String>,
}

impl Job {
    fn passed(&self, passes: &BTreeSet<(ProjectId, String, String)>) -> bool {
        matches!(&self.action, Action::Check { run, .. }
            if !self.head.is_empty() && passes.contains(&(self.repo.clone(), run.command.clone(), self.head.clone())))
    }
}

impl Preparation {
    pub fn empty(&self) -> bool {
        self.sequence == 0
    }

    pub fn pending(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub fn stale(&self, repo: &ProjectId, head: &str) -> bool {
        self.old_heads.get(repo).is_some_and(|h| h == head)
    }

    pub(crate) fn awaiting_push(&self) -> bool {
        !self.old_heads.is_empty()
    }

    pub fn awaiting_head(&self, repo: &ProjectId) -> bool {
        self.old_heads.contains_key(repo)
    }

    pub(crate) fn saw_head(&mut self, repo: &ProjectId) {
        self.old_heads.remove(repo);
    }

    pub(crate) fn admit_checks(&mut self, flow: &crate::flow::Flow) {
        self.jobs.append(&mut self.waiting);
        for job in std::mem::take(&mut self.jobs) {
            if matches!(&job.action, Action::Check { stage, session: false, .. } if !flow.control.allows(stage))
            {
                self.waiting.push(job);
            } else {
                self.jobs.push(job);
            }
        }
    }

    pub(crate) fn replace_head(&mut self, repo: &ProjectId, head: &str, first: bool) {
        if first && let Some(tests) = &mut self.submitted {
            tests.head = head.to_owned();
        }
        for job in self
            .jobs
            .iter_mut()
            .chain(&mut self.waiting)
            .filter(|j| &j.repo == repo)
        {
            job.head = head.to_owned();
        }
        if self.pending() {
            self.sequence += 1;
        }
    }

    pub(crate) fn session(&self) -> bool {
        matches!(
            self.jobs.first().map(|j| &j.action),
            Some(Action::Check { session: true, .. })
        )
    }

    pub(crate) fn begin(&mut self, tests: &Option<ReadyTests>, first: Option<&ProjectId>) -> bool {
        self.jobs.clear();
        self.waiting.clear();
        self.updates.clear();
        self.old_heads.clear();
        self.submitted = None;
        if let Some(mut saved) = tests.clone().filter(|t| !t.preparation.is_empty()) {
            self.sequence += 1;
            self.jobs = std::mem::take(&mut saved.preparation);
            for job in &mut self.jobs {
                if Some(&job.repo) == first && job.head.is_empty() {
                    job.head.clone_from(&saved.head);
                }
            }
            self.jobs.retain(|job| {
                !matches!(job.action, Action::Check { session: true, .. })
                    || !job.passed(&self.passes)
            });
            if self.session() {
                self.submitted = Some(saved);
                return true;
            }
        }
        false
    }

    pub(crate) fn cancel(&mut self) {
        self.waiting.clear();
        if self.pending() {
            self.jobs.clear();
            self.submitted = None;
            self.sequence += 1;
        }
    }
}

impl Issue {
    pub fn preparing(&self) -> Option<&Job> {
        let job = self.preparation.jobs.first()?;
        match self.stage {
            Stage::Working | Stage::Fixing { .. } if self.preparation.session() => Some(job),
            Stage::InReview { .. } | Stage::Arbitration { .. }
                if !self.review_ok && !self.preparation.session() =>
            {
                Some(job)
            }
            _ => None,
        }
    }

    pub(crate) fn prepare_effect(&self) -> Option<Effect> {
        let job = self.preparing()?;
        Some(Effect::PrepareReview {
            issue: self.id.clone(),
            repo: job.repo.clone(),
            sequence: self.preparation.sequence,
        })
    }
}

impl World {
    pub fn stage_folder(&self, item: &Issue, repo: &ProjectId) -> Option<&Folder> {
        item.folder
            .iter()
            .chain(&item.other_folders)
            .filter_map(|id| self.folders.get(id))
            .find(|f| &f.project == repo)
    }

    /// Work requested by a fresh submission. A hand-maintained clone needs
    /// confirmation of the pull request from the code host before a rebase.
    pub fn before_review(&self, id: &IssueId, verified_pulls: bool) -> Option<ReadyTests> {
        self.review_jobs(id, verified_pulls, &self.issue_flow(id))
    }

    fn review_jobs(
        &self,
        id: &IssueId,
        verified_pulls: bool,
        flow: &crate::flow::Flow,
    ) -> Option<ReadyTests> {
        let item = self.issues.get(id)?;
        let author = flow.stage_of(Step::Author);
        let reviews = flow.executed_review_stages().into_iter().filter(|s| {
            !flow.is_pre_worktree(&s.name)
                && !item.review_waived
                && !item
                    .flow
                    .as_ref()
                    .is_some_and(|f| f.waived_reviews.contains(&s.name))
        });
        let mut jobs = Vec::new();
        let repos: Vec<_> = self
            .repos_of(item)
            .into_iter()
            .filter(|r| !item.merged.contains(r))
            .collect();
        let mut first_review = true;
        for (stage, session) in author
            .into_iter()
            .map(|s| (s, true))
            .chain(reviews.map(|s| (s, false)))
        {
            if !session && first_review {
                first_review = false;
                for repo in &repos {
                    let facts = self.project_flow(repo).facts;
                    if facts.rebase_before_review()
                        && let Some(folder) = self.stage_folder(item, repo)
                        && (verified_pulls
                            || !matches!(folder.kind, FolderKind::Clone)
                            || facts.rebase_before_review == Some(true))
                    {
                        let branch = self.issue_branch(id, repo, facts.branch(&id.key));
                        jobs.push(Job {
                            repo: repo.clone(),
                            head: String::new(),
                            action: Action::Rebase { branch },
                        });
                    }
                }
            }
            for repo in &repos {
                let local;
                let check = if let Some(input) = item
                    .selection
                    .get(&stage.name)
                    .and_then(|s| s.inputs.get(repo))
                {
                    input.local.as_ref().unwrap_or(stage).check.as_ref()
                } else if repo == &id.project
                    || (self.issue_flows_enabled() && self.saved_stages(id).is_some())
                {
                    stage.check.as_ref()
                } else {
                    local = self.project_flow(repo);
                    local
                        .stage_by_name(&stage.name)
                        .filter(|s| {
                            s.kind == stage.kind
                                && !local.is_pre_worktree(&s.name)
                                && local.author_index().is_some()
                                && (!session || s.is_worktree())
                        })
                        .and_then(|s| s.check.as_ref())
                };
                if let Some(run) = check {
                    jobs.push(Job {
                        repo: repo.clone(),
                        head: String::new(),
                        action: Action::Check {
                            stage: stage.name.clone(),
                            session,
                            run: run.clone(),
                        },
                    });
                }
            }
        }
        (!jobs.is_empty()).then_some(ReadyTests {
            paths: Default::default(),
            preparation: jobs,
            size: Vec::new(),
            changes: Vec::new(),
            base: String::new(),
            head: String::new(),
        })
    }

    pub(crate) fn refresh_review_checks(&mut self, id: &IssueId, flow: &crate::flow::Flow) {
        let Some(item) = self.issues.get(id).filter(|i| i.preparation.session()) else {
            return;
        };
        let mut next = self
            .review_jobs(id, true, flow)
            .map(|tests| tests.preparation)
            .unwrap_or_default();
        let session = |job: &Job| matches!(job.action, Action::Check { session: true, .. });
        next.retain(|job| !session(job));
        for job in &mut next {
            if let Some(head) = item.heads.get(&job.repo) {
                job.head.clone_from(head);
            }
        }
        let preparation = &mut self.issues.get_mut(id).unwrap().preparation;
        preparation.jobs.retain(session);
        preparation.jobs.extend(next);
    }

    pub(crate) fn waits_for_preparation(&self, e: &Effect) -> bool {
        match e {
            Effect::StartReview { issue, .. }
            | Effect::RunBugTest { issue, .. }
            | Effect::StartAgent {
                issue,
                role: Role::Author | Role::Reviewer,
                ..
            }
            | Effect::RequestFix { issue, .. } => self
                .issues
                .get(issue)
                .is_some_and(|i| i.preparing().is_some()),
            _ => false,
        }
    }

    pub(crate) fn finish_stage_job(
        &mut self,
        id: &IssueId,
        repo: &ProjectId,
        sequence: u64,
        result: &ResultOf,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        let Some(job) = i
            .preparing()
            .filter(|j| &j.repo == repo && i.preparation.sequence == sequence)
            .cloned()
        else {
            return;
        };
        let first = self.repos_of(i).first() == Some(repo);
        let session = i.preparation.session();
        let round = if session { i.next_round() } else { i.round };
        let i = self.issues.get_mut(id).unwrap();
        match (&job.action, result) {
            (
                Action::Check { stage, run, .. },
                ResultOf::Checked {
                    commit,
                    passed,
                    tail,
                },
            ) => {
                if commit.is_empty() || (!job.head.is_empty() && *commit != job.head) {
                    return;
                }
                if !passed {
                    i.selection.failed_check = Some((repo.clone(), commit.clone(), stage.clone()));
                    i.preparation.cancel();
                    let point = format!(
                        "{} check failed in {repo} at {commit}\n{}",
                        stage,
                        crate::tests_changed::tail(tail)
                    );
                    self.command_result(
                        id,
                        repo,
                        commit,
                        &format!("stage-check:{stage}:{sequence}"),
                        point.clone(),
                    );
                    if !session
                        && self.issues[id].flow.is_some()
                        && pass.definition(self, id).revise_target(stage).is_some()
                    {
                        let sent = self.issues[id].send_backs;
                        let step = self.failed_again(id, round, "review check", false);
                        self.rewind_to_target(id, stage, round, vec![point], false, out, pass);
                        let i = self.issues.get_mut(id).unwrap();
                        if i.send_backs == sent {
                            Self::step_up(i, step, out);
                        }
                    } else {
                        self.issues.get_mut(id).unwrap().round = round;
                        self.check_failed(id, vec![point], "stage check", out);
                    }
                    return;
                }
                i.preparation
                    .passes
                    .insert((repo.clone(), run.command.clone(), commit.clone()));
                if first
                    && let Some(tests) = i.preparation.submitted.as_mut()
                    && tests.head.is_empty()
                {
                    tests.head = commit.clone();
                }
                i.heads.insert(repo.clone(), commit.clone());
            }
            (Action::Rebase { .. }, ResultOf::Updated(update)) => {
                let original = if update.previous.is_empty() {
                    &update.head
                } else {
                    &update.previous
                };
                if !job.head.is_empty() && *original != job.head {
                    return;
                }
                if !update.head.is_empty() {
                    i.heads.insert(repo.clone(), update.head.clone());
                }
                if !update.previous.is_empty() && update.previous != update.head {
                    i.preparation
                        .old_heads
                        .insert(repo.clone(), update.previous.clone());
                    i.forget_checks();
                    if first && let Some(tests) = i.tests.as_mut() {
                        tests.base = Some(update.base.clone());
                        tests.head = Some(update.head.clone());
                        tests.bug = None;
                    }
                }
                i.preparation.updates.insert(repo.clone(), update.clone());
            }
            (Action::Rebase { .. }, ResultOf::Conflict { .. }) | (_, ResultOf::Dirty { .. }) => {
                let point = match result {
                    ResultOf::Conflict {
                        branch,
                        base,
                        files,
                    } => format!(
                        "{repo}: {branch} conflicts with {base} in {files}. Resolve the conflict and push the branch."
                    ),
                    ResultOf::Dirty { reason } => format!("{repo}: {reason}"),
                    _ => unreachable!(),
                };
                i.preparation.cancel();
                Self::send_back(i, round, vec![point], true, Vec::new(), out);
                return;
            }
            _ => return,
        }
        i.preparation.jobs.remove(0);
        i.preparation.sequence += 1;
        if let Some(head) = i.heads.get(repo) {
            for next in i
                .preparation
                .jobs
                .iter_mut()
                .chain(&mut i.preparation.waiting)
                .filter(|j| &j.repo == repo)
            {
                next.head.clone_from(head);
            }
        }
        if session && !i.preparation.session() {
            let tests = i.preparation.submitted.take();
            let definition = pass.definition(self, id);
            let reviewed = !definition.has(Step::Author) || definition.has(Step::Review);
            Self::enter_ready(
                self.issues.get_mut(id).unwrap(),
                id,
                definition,
                reviewed,
                &tests,
                out,
            );
        }
        self.next_stage_job(id, out, pass);
        let i = self.issues.get_mut(id).unwrap();
        if i.review_request().is_some()
            && !i.preparation.session()
            && !i.preparation.awaiting_push()
        {
            i.checks_ok = Some(true);
            self.offer_requested(id, out);
        } else if !i.preparation.awaiting_push() {
            self.admit_merge(id, out);
        }
    }

    pub(crate) fn check_pushed_head(
        &mut self,
        id: &IssueId,
        repo: &ProjectId,
        head: &str,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let i = &self.issues[id];
        if i.preparation.empty() || i.review_ok || !matches!(i.stage, Stage::InReview { .. }) {
            return;
        }
        let Some(tests) = self.review_jobs(id, true, pass.definition(self, id)) else {
            return;
        };
        let first = self.repos_of(i).first() == Some(repo);
        let i = self.issues.get_mut(id).unwrap();
        i.preparation.updates.remove(repo);
        if first && let Some(report) = &mut i.tests {
            report.head = Some(head.to_owned());
            report.bug = None;
        }
        i.preparation.waiting.retain(|job| &job.repo != repo);
        for mut job in tests.preparation {
            if &job.repo == repo && matches!(job.action, Action::Check { session: false, .. }) {
                job.head = head.to_owned();
                i.preparation.jobs.push(job);
            }
        }
        if i.preparation.pending() {
            i.preparation.sequence += 1;
            self.next_stage_job(id, out, pass);
        }
    }

    pub(crate) fn resume_checks(
        &mut self,
        id: &IssueId,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let i = &self.issues[id];
        if i.preparation.waiting.is_empty() || i.selection.deferred.is_some() {
            return;
        }
        let def = pass.definition(self, id);
        let preparation = &mut self.issues.get_mut(id).unwrap().preparation;
        let busy = preparation.pending();
        preparation.admit_checks(def);
        if !busy && preparation.pending() {
            self.offer_stage_job(id, out);
        }
    }

    pub(crate) fn next_stage_job(
        &mut self,
        id: &IssueId,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        if self.controlled(id)
            && self
                .issues
                .get(id)
                .is_some_and(|i| i.preparation.pending() && i.selection.deferred.is_none())
        {
            let def = pass.definition(self, id);
            self.issues
                .get_mut(id)
                .unwrap()
                .preparation
                .admit_checks(def);
        }
        self.offer_stage_job(id, out);
    }

    pub(crate) fn offer_stage_job(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get_mut(id) else {
            return;
        };
        while i
            .preparing()
            .is_some_and(|j| j.passed(&i.preparation.passes))
        {
            i.preparation.jobs.remove(0);
            i.preparation.sequence += 1;
        }
        if let Some(effect) = i.prepare_effect() {
            out.push(effect);
        } else if let Some(round) = self.bug_test_due(&self.issues[id]) {
            let test = Effect::RunBugTest {
                issue: id.clone(),
                round,
            };
            if !out.contains(&test) {
                out.push(test);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ids::{AgentId, FolderId, GroupId, MachineId};
    use crate::model::{AgentState, FlowState};
    use crate::{Command, Event};

    pub(crate) fn watch(session: &str, review: &str, rebase: bool) -> (World, IssueId) {
        let id = IssueId::new("watch", "12");
        let mut w = World::default();
        let project = id.project.clone();
        w.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        let text = format!(
            "[project]\nrebase_before_review={rebase}\n[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n{session}\n[[stage]]\nname='review'\nreviewers=['vimes']\n{review}"
        );
        w.apply(&Event::ProjectFileRead {
            project: project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), text)].into(),
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let folder = FolderId::new("watch-1");
        w.apply(&Event::FolderAdded {
            folder: folder.clone(),
            project,
            machine: MachineId::new("morpork"),
            path: "/work/watch".into(),
            kind: FolderKind::Worktree {
                checkout: "/watch".into(),
            },
        });
        let i = w.issues.get_mut(&id).unwrap();
        i.folder = Some(folder);
        i.stage = Stage::Working;
        i.flow = Some(FlowState {
            stage: "implement".into(),
            generation: 1,
            ..Default::default()
        });
        (w, id)
    }

    pub(crate) fn submit(w: &mut World, id: &IssueId) -> Vec<Effect> {
        w.apply(&submission(w, id))
    }

    /// `id` worked by a group that does its reviews.
    fn group(w: &mut World, id: &IssueId) {
        let group = GroupId::new("watch");
        w.apply(&Event::GroupCreated {
            group: group.clone(),
            name: "Night watch".into(),
            projects: vec![id.project.clone()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        w.issues.get_mut(id).unwrap().group = Some(group);
    }

    fn pushed(id: &IssueId, head: &str) -> Event {
        Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: head.into(),
        }
    }

    /// How many reviewers `effects` start or tell.
    fn reviewers(effects: &[Effect]) -> usize {
        effects
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Effect::StartReview { .. }
                        | Effect::StartAgent {
                            role: Role::Reviewer,
                            ..
                        }
                )
            })
            .count()
    }

    fn submission(w: &World, id: &IssueId) -> Event {
        let mut tests = w.before_review(id, true);
        if let Some(t) = tests.as_mut() {
            t.head = "cafe".into();
        }
        Event::PullRequestReady {
            issue: id.clone(),
            pull: Some("57".into()),
            pulls: BTreeMap::new(),
            replies: vec![],
            tests,
        }
    }

    pub(crate) fn finish(w: &mut World, id: &IssueId, result: ResultOf) -> Vec<Effect> {
        w.apply(&Event::ReviewWorkFinished {
            issue: id.clone(),
            repo: id.project.clone(),
            sequence: w.issues[id].preparation.sequence,
            result: Box::new(result),
        })
    }

    pub(crate) fn check(commit: &str, passed: bool) -> ResultOf {
        ResultOf::Checked {
            commit: commit.into(),
            passed,
            tail: "the third lamp is out".into(),
        }
    }

    #[test]
    fn session_stage_check_resumes_author_with_tail_escalates_and_reuses_pass_at_same_commit() {
        let (mut w, id) = watch("check='make test'", "check='make test'", false);
        let group = GroupId::new("watch");
        let author = AgentId::new("author-1");
        w.apply(&Event::AgentStarted {
            agent: author.clone(),
            group: group.clone(),
            role: Role::Author,
            issue: Some(id.clone()),
            machine: MachineId::new("morpork"),
            folder: w.issues[&id].folder.clone(),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: Some("vimes".into()),
            brief: None,
            base: None,
            issue_text: None,
        });
        let start = submit(&mut w, &id);
        assert!(
            start
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. })),
            "{start:?}"
        );
        assert_eq!(w.issues[&id].stage, Stage::Working);
        assert!(!w.waiting_on(&w.agents[&author]));
        let sequence = w.issues[&id].preparation.sequence;
        assert!(submit(&mut w, &id).is_empty());
        assert_eq!(w.issues[&id].preparation.sequence, sequence);
        let duplicate = Command::Ready {
            issue: id.clone(),
            pull: None,
            pulls: Default::default(),
            replies: vec![],
        };
        assert!(
            w.events(Some(&author), &duplicate)
                .unwrap_err()
                .contains("already being prepared")
        );
        let mut passed = w.clone();
        let mut live = w.clone();
        assert!(finish(&mut live, &id, check("cafe", false)).iter().any(
            |e| matches!(e, Effect::RequestFix { points, .. } if points[0].contains("third lamp"))
        ));
        w.apply(&Event::AgentChanged {
            agent: author.clone(),
            state: AgentState::Ended,
            lost: false,
        });
        finish(&mut w, &id, check("cafe", false));
        let i = &w.issues[&id];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert_eq!(i.send_backs, 1);
        assert!(i.fix[0].contains("third lamp"));
        assert!(
            w.notes
                .values()
                .any(|n| n.kind == crate::model::NoteKind::Result && n.text == i.fix[0])
        );
        let launch = w
            .launch(&group, Role::Author, &id, i.folder.as_ref())
            .unwrap();
        let resume = launch.resume.expect("the author resumes");
        assert_eq!(resume.from, author);
        assert!(resume.message.contains("third lamp"), "{}", resume.message);
        w.catalog.insert(
            "runtime".into(),
            crate::settings::Choice {
                key: "runtime".into(),
                allowed: vec!["hex".into()],
                default: Some("hex".into()),
                takes: [(
                    "hex".into(),
                    crate::settings::Takes {
                        efforts: vec!["low".into(), "high".into()],
                        ..Default::default()
                    },
                )]
                .into(),
                accounts: vec![],
                resumes: vec![],
            },
        );
        w.issues.get_mut(&id).unwrap().group = Some(group.clone());
        submit(&mut w, &id);
        finish(&mut w, &id, check("cafe", false));
        assert_eq!(w.issues[&id].send_backs, 2);
        assert_eq!(w.issues[&id].escalations.len(), 1);
        let out = finish(&mut passed, &id, check("cafe", true));
        assert!(passed.issues[&id].preparing().is_none(), "{out:?}");
        assert_eq!(passed.issues[&id].stage, Stage::InReview { round: 1 });
        let i = passed.issues.get_mut(&id).unwrap();
        i.stage = Stage::Fixing { round: 1 };
        let again = submit(&mut passed, &id);
        assert!(
            !again
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        assert!(!passed.issues[&id].preparation.pending());
        let (mut w, id) = watch("check='make test'", "check='make test'", true);
        submit(&mut w, &id);
        finish(&mut w, &id, check("cafe", true));
        let out = finish(
            &mut w,
            &id,
            ResultOf::Updated(Update {
                head: "cafe".into(),
                base: "face".into(),
                ..Default::default()
            }),
        );
        assert!(
            !out.iter()
                .chain(&w.missing().start)
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        assert!(!w.issues[&id].preparation.pending());
    }

    pub(crate) fn add_check(log: &mut [Event], id: &IssueId, stage: &str, rebase: bool) {
        let mut jobs = Vec::new();
        if rebase {
            jobs.push(Job {
                repo: id.project.clone(),
                head: "cafe".into(),
                action: Action::Rebase {
                    branch: "watch-12".into(),
                },
            });
        }
        jobs.push(Job {
            repo: id.project.clone(),
            head: "cafe".into(),
            action: Action::Check {
                stage: stage.into(),
                session: stage == "implement",
                run: Run {
                    command: format!("make {stage}"),
                    on: MachineId::new("morpork"),
                    timeout_minutes: 5,
                    check: None,
                },
            },
        });
        if rebase {
            jobs.push(jobs[1].clone());
        }
        let ready = log
            .iter_mut()
            .find(|e| matches!(e, Event::PullRequestReady { .. }))
            .unwrap();
        let Event::PullRequestReady { tests, .. } = ready else {
            unreachable!()
        };
        *tests = Some(ReadyTests {
            paths: vec![],
            preparation: jobs,
            changes: vec![],
            size: vec![],
            base: "face".into(),
            head: "cafe".into(),
        });
    }

    fn manual_preparation() {
        use crate::world::tests::{named, observed, review_submission};
        let mut log = review_submission();
        let id = IssueId::new("ankh", "12");
        let (mut released, _) = World::replay(&log);
        assert!(released.issues[&id].waiting_for_review());
        let mut workflow = released.workflows[&id].clone();
        workflow.runs = true;
        workflow.until = None;
        workflow.at_ms += 1;
        let effects = released.apply(&Event::WorkflowSet { workflow });
        assert_eq!(reviewers(&effects), 1, "{effects:?}");
        assert_eq!(released.issues[&id].checks_ok, None, "CI still runs");
        assert_eq!(reviewers(&released.missing().start), 1);
        add_check(&mut log, &id, "review", true);
        let (mut w, _) = World::replay(&log);
        assert!(
            !w.missing()
                .start
                .iter()
                .any(|e| matches!(e, Effect::PrepareReview { .. }))
        );
        let request = w.events(None, &named(&w, &id, "review")).unwrap();
        assert!(matches!(
            w.apply(&request[0]).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        let update = ResultOf::Updated(Update {
            previous: "cafe".into(),
            head: "feed".into(),
            ..Default::default()
        });
        assert!(matches!(
            finish(&mut w, &id, update).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert!(w.issues[&id].selection.readiness.is_empty());
        let mut failure = w.clone();
        let effects = finish(&mut failure, &id, check("feed", false));
        assert!(!effects.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
        )));
        assert!(failure.issues[&id].review_request().is_none());
        assert!(
            failure
                .events(None, &named(&failure, &id, "review"))
                .unwrap_err()
                .contains("check failed")
        );
        assert!(finish(&mut w, &id, check("feed", true)).is_empty());
        assert!(w.issues[&id].preparing().is_none());
        assert!(w.missing().start.is_empty());
        w.apply(&Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: "feed".into(),
        });
        w.apply(&observed(&id, "feed"));
        let effects = w.apply(&Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        });
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(
                    e,
                    Effect::StartAgent {
                        role: Role::Reviewer,
                        ..
                    }
                ))
                .count(),
            1
        );
    }

    fn occupy_command(w: &mut World, effect: &Effect) -> crate::capacity::Slot {
        let machine = w.start_machine(effect).unwrap();
        w.slots.insert(
            machine.clone(),
            crate::machine::Limits {
                commands: Some(1),
                ..Default::default()
            },
        );
        let slot = crate::capacity::Slot {
            machine,
            owner: crate::Stream::Project(ProjectId::new("guild")),
            command: true,
            job: "guild test".into(),
        };
        w.apply(&Event::SlotRequested {
            slot: slot.clone(),
            ticket: 0,
        });
        slot
    }

    fn waits_for_command_and_runs_after_release(
        w: &mut World,
        e: &Effect,
        slot: crate::capacity::Slot,
    ) {
        assert!(w.slot_for(e).unwrap().command, "{e:?}");
        assert!(w.waits_for_slot(e), "{e:?}");
        assert!(!w.missing().start.contains(e), "{e:?}");
        w.apply(&Event::SlotReleased { slot, ticket: 0 });
        assert!(!w.waits_for_slot(e), "{e:?}");
        assert_eq!(
            w.missing().start.iter().filter(|job| *job == e).count(),
            1,
            "{e:?}"
        );
    }

    #[test]
    fn review_stage_check_runs_after_rebase_sends_failure_to_on_revise_and_starts_no_reviewer() {
        manual_preparation();
        {
            use crate::merge_check::tests as merging;
            let mut w = merging::watch();
            let id = IssueId::new("watch", "12");
            let effect = merging::run(&id);
            assert_eq!(merging::ready(&mut w, &id), std::slice::from_ref(&effect));
            let held = occupy_command(&mut w, &effect);
            waits_for_command_and_runs_after_release(&mut w, &effect, held);
        }
        let (mut changed, id) = watch("check='make test'", "check='make review'", false);
        changed.apply(&Event::IssueFlowsEnabled);
        submit(&mut changed, &id);
        let sequence = changed.issues[&id].preparation.sequence;
        changed.apply(&crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"plan"},
                {"name":"implement","checkout":"worktree","check":"make later"},
                {"name":"inspect","reviewers":["angua"],"check":"make bell"},
                {"name":"merge","merge":true}
            ]),
            1,
        ));
        assert_eq!(changed.issues[&id].preparation.sequence, sequence);
        assert!(
            matches!(&changed.issues[&id].preparing().unwrap().action,Action::Check{run,..} if run.command=="make test")
        );
        finish(&mut changed, &id, check("cafe", true));
        assert!(
            matches!(&changed.issues[&id].preparing().unwrap().action,Action::Check{run,..} if run.command=="make bell")
        );
        assert_eq!(
            changed.issues[&id].active_review().unwrap().seats,
            ["angua"]
        );
        for (target, expected) in [
            ("", Stage::Fixing { round: 1 }),
            ("on_revise='plan'", Stage::Refining),
        ] {
            let (mut w, id) = watch("", &format!("check='make review'\n{target}"), true);
            group(&mut w, &id);
            assert_eq!(reviewers(&submit(&mut w, &id)), 0);
            assert!(matches!(
                w.issues[&id].preparing().unwrap().action,
                Action::Rebase { .. }
            ));
            let rebase = w.issues[&id].prepare_effect().unwrap();
            let held = occupy_command(&mut w, &rebase);
            assert!(w.slot_for(&rebase).is_none());
            assert!(w.missing().start.contains(&rebase));
            let ci = Event::ChecksFinished {
                issue: id.clone(),
                passed: true,
                failing: vec![],
                on_main: vec![],
            };
            assert!(w.apply(&ci).is_empty());
            assert_eq!(reviewers(&w.missing().start), 0);
            let result = Update {
                head: "feed".into(),
                base: "beef".into(),
                previous: "cafe".into(),
                default_branch: "main".into(),
                merged: vec!["beef Repair the roof".into()],
                omitted: 0,
            };
            finish(&mut w, &id, ResultOf::Updated(result));
            assert!(matches!(
                w.issues[&id].preparing().unwrap().action,
                Action::Check { session: false, .. }
            ));
            let review = w.issues[&id].prepare_effect().unwrap();
            waits_for_command_and_runs_after_release(&mut w, &review, held);
            let mut passed = w.clone();
            passed.apply(&crate::runs::tests::start_on(
                &id,
                "angua",
                Role::Reviewer,
                "morpork",
                "opus",
            ));
            assert!(
                !passed.issues[&id].told,
                "a reviewer recorded during the stage's check is not told"
            );
            let effects = finish(&mut passed, &id, check("feed", true));
            assert_eq!(reviewers(&effects), 0, "the rebased commit is not seen yet");
            assert_eq!(reviewers(&passed.apply(&pushed(&id, "feed"))), 1);
            assert_eq!(passed.issues[&id].checks_ok, None, "CI still runs");
            let effects = finish(&mut w, &id, check("feed", false));
            assert_eq!(reviewers(&effects), 0);
            assert_eq!(w.issues[&id].send_backs, 1, "{target}");
            assert_eq!(w.issues[&id].stage, expected, "{target}");
            assert!(w.issues[&id].fix[0].contains("third lamp"));
        }
    }
    #[test]
    fn parallel_reviews_share_the_rebase_and_check_both_stages_at_the_same_head() {
        let (mut w, id) = watch(
            "",
            "check='make lamps'\n[[stage]]\nname='watch'\nafter='implement'\nreviewers=['carrot']\ncheck='make boots'",
            true,
        );
        group(&mut w, &id);
        let mut gated = w.clone();
        gated.apply(&Event::IssueFlowsEnabled);
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&id, serde_json::Value::Null, 1)
        else {
            unreachable!()
        };
        workflow.until = Some("watch".into());
        gated.apply(&Event::WorkflowSet {
            workflow: workflow.clone(),
        });
        let ready = submission(&gated, &id);
        let before = crate::selection::RESOLUTIONS.get();
        assert!(matches!(
            gated.apply(&ready).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert_eq!(crate::selection::RESOLUTIONS.get() - before, 1);
        let mut gated = World::from_loaded(gated.objects(), Default::default());
        let rebase = ResultOf::Updated(Update {
            head: "beef".into(),
            previous: "cafe".into(),
            ..Default::default()
        });
        assert!(matches!(
            finish(&mut gated, &id, rebase).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert!(
            matches!(&gated.issues[&id].preparing().unwrap().action, Action::Check { stage, .. } if stage == "watch")
        );
        finish(&mut gated, &id, check("beef", true));
        assert!(gated.issues[&id].preparing().is_none());
        assert_eq!(gated.issues[&id].active_reviews().count(), 1);
        workflow.at_ms += 1;
        workflow.until = None;
        let release = Event::WorkflowSet { workflow };
        assert!(matches!(
            gated.apply(&release).as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        let job = gated.issues[&id].preparing().unwrap();
        assert_eq!(job.head, "beef");
        assert!(matches!(&job.action, Action::Check { stage, .. } if stage == "review"));
        assert!(gated.apply(&release).is_empty());
        finish(&mut gated, &id, check("beef", true));
        assert_eq!(gated.issues[&id].active_reviews().count(), 2);
        let effects = submit(&mut w, &id);
        assert_eq!(
            effects
                .iter()
                .filter(|e| matches!(e, Effect::PrepareReview { .. }))
                .count(),
            1
        );
        for _ in 0..2 {
            assert_eq!(
                w.missing()
                    .start
                    .iter()
                    .filter(|e| matches!(e, Effect::PrepareReview { .. }))
                    .count(),
                1
            );
        }
        let mut follower = w.clone();
        follower.claims = Some(crate::Claims::default());
        assert!(follower.missing().start.is_empty());
        let stages: Vec<_> = w.issues[&id]
            .preparation
            .jobs
            .iter()
            .map(|job| match &job.action {
                Action::Rebase { .. } => "rebase",
                Action::Check { stage, .. } => stage.as_str(),
            })
            .collect();
        assert_eq!(stages, ["rebase", "review", "watch"]);
        let updated = Update {
            head: "beef".into(),
            previous: "cafe".into(),
            default_branch: "main".into(),
            base: "face".into(),
            merged: Vec::new(),
            omitted: 0,
        };
        finish(&mut w, &id, ResultOf::Updated(updated));
        let previous = w.issues[&id].preparation.sequence;
        for remaining in [1, 0] {
            let job = w.issues[&id].preparing().unwrap();
            assert_eq!(job.head, "beef");
            assert!(finish(&mut w, &id, check("cafe", true)).is_empty());
            assert_eq!(w.issues[&id].preparation.jobs.len(), remaining + 1);
            if remaining == 0 {
                assert!(
                    w.apply(&Event::ReviewWorkFinished {
                        issue: id.clone(),
                        repo: id.project.clone(),
                        sequence: previous,
                        result: Box::new(check("beef", true)),
                    })
                    .is_empty()
                );
                assert_eq!(w.issues[&id].preparation.jobs.len(), 1);
            }
            let out = finish(&mut w, &id, check("beef", true));
            assert_eq!(reviewers(&out), 0);
            assert_eq!(w.issues[&id].preparation.jobs.len(), remaining);
        }
        assert_eq!(w.issues[&id].active_reviews().count(), 2);
        let ci = Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        };
        assert!(w.apply(&ci).is_empty());
        assert_eq!(w.issues[&id].checks_ok, None);
        for (head, starts) in [("beef", 2), ("fade", 0)] {
            assert_eq!(reviewers(&w.apply(&pushed(&id, head))), starts, "{head}");
        }
        let jobs = &w.issues[&id].preparation.jobs;
        assert_eq!(jobs.len(), 2);
        assert!(
            jobs.iter()
                .all(|j| j.head == "fade" && matches!(j.action, Action::Check { .. }))
        );
        assert!(w.apply(&ci).is_empty());
        for starts in [0, 2] {
            let effects = finish(&mut w, &id, check("fade", true));
            assert_eq!(reviewers(&effects), starts);
        }
        w.apply(&ci);
        assert_eq!(w.issues[&id].checks_ok, Some(true));
    }

    #[test]
    fn rebase_before_review_gates_review_briefs_merged_commits_and_treats_conflicts_uncounted() {
        let (mut w, id) = watch("", "check='make review'", true);
        w.apply(&Event::IssueBranchesRead {
            issue: id.clone(),
            project: id.project.clone(),
            pulls: vec![],
            linked: vec!["vimes/lamps".into()],
        });
        submit(&mut w, &id);
        assert_eq!(
            w.issues[&id].preparing().unwrap().action,
            Action::Rebase {
                branch: "vimes/lamps".into()
            }
        );
        let mut conflict = w.clone();
        finish(
            &mut conflict,
            &id,
            ResultOf::Conflict {
                branch: "vimes/lamps".into(),
                base: "main".into(),
                files: "watch.rs, bells.rs".into(),
            },
        );
        let blocked = &conflict.issues[&id];
        assert_eq!(blocked.send_backs, 0);
        assert_eq!(blocked.fix.len(), 1);
        assert!(blocked.fix[0].contains("watch.rs, bells.rs"));
        assert!(blocked.fix_keeps_round);
        let result = Update {
            head: "feed".into(),
            base: "beef".into(),
            previous: "cafe".into(),
            default_branch: "main".into(),
            merged: vec!["beef Repair the roof".into()],
            omitted: 0,
        };
        finish(&mut w, &id, ResultOf::Updated(result));
        assert!(matches!(
            w.issues[&id].preparing().unwrap().action,
            Action::Check { session: false, .. }
        ));
        w.apply(&Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: "cafe".into(),
        });
        let i = &w.issues[&id];
        assert_eq!(i.heads[&id.project], "feed");
        assert_eq!(i.tests.as_ref().unwrap().head.as_deref(), Some("feed"));
        let mut passed = w.clone();
        finish(&mut passed, &id, check("feed", true));
        let brief = passed
            .launch(&GroupId::new("watch"), Role::Reviewer, &id, None)
            .unwrap()
            .brief
            .task;
        assert!(brief.contains("beef Repair the roof"), "{brief}");
        let text = crate::brief::next_round(&passed.issues[&id], 1, &[], &[]);
        assert!(text.contains("beef Repair the roof"), "{text}");
    }
}
