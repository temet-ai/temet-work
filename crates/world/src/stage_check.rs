//! Work on the author's commit before a round reaches its reviewers.

use crate::ids::{IssueId, ProjectId};
use crate::model::{Folder, FolderKind, Issue, Role, Stage, Step};
use crate::tests_changed::ReadyTests;
use crate::{Effect, World};
pub use temet_work_model::stage_check::{Action, Job, Preparation, ResultOf, Update};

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
    pub(crate) use crate::fixture::stage_check::{
        check, finish, group, pushed, reviewers, submission, submit, watch,
    };

    use super::*;
    use crate::Event;
    use crate::ids::GroupId;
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
