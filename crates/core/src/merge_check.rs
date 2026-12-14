//! One issue at a time checks its change and merges in each repository.

use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Stage};
use crate::{Effect, World};
use std::collections::BTreeMap;

/// A project's current check, held until this issue merges or leaves merging.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MergeCheck {
    /// The issue holding the worktree.
    pub issue: IssueId,
    /// The pull request head under review.
    pub head: String,
    /// The default branch head the check passed on, absent while running.
    pub main: Option<String>,
    #[serde(default)]
    pub execution: u32,
    #[serde(default)]
    pub attempt: u32,
}

impl World {
    pub fn next_merge(&self, i: &Issue) -> Option<ProjectId> {
        self.repos_of(i)
            .into_iter()
            .find(|r| i.pulls.contains_key(r) && !i.merged.contains(r))
    }

    pub(crate) fn index_merge_command(&mut self, repo: &ProjectId) {
        if let Some(run) = self.flow_of(repo).0.merge_check() {
            self.merge_commands.insert(repo.clone(), run);
        } else {
            self.merge_commands.remove(repo);
            if !self.issue_flows_enabled()
                && let Some(p) = self.projects.get_mut(repo)
            {
                p.merge_check = None;
            }
        }
    }

    pub(crate) fn merge_check_runs(&self, issue: &IssueId, repo: &ProjectId) -> bool {
        self.slot_for(&Effect::RunMergeCheck {
            issue: issue.clone(),
            repo: repo.clone(),
        })
        .is_some_and(|s| self.active_slots.contains(&s))
    }

    /// The release of each unfinished check that does not run and whose issue's merge waits for a
    /// person.
    pub(crate) fn idle_merge_checks(&self) -> Vec<crate::Event> {
        let mut pass = crate::workflow::Pass::default();
        self.projects
            .iter()
            .filter_map(|(repo, p)| {
                let check = p.merge_check.as_ref().filter(|c| c.main.is_none())?;
                let i = self.issues.get(&check.issue)?;
                (self.decides(&crate::Stream::Issue(i.id.clone()))
                    && pass.blocked(self, i)
                    && !self.merge_check_runs(&i.id, repo))
                .then(|| crate::Event::MergeCheckReleased {
                    issue: i.id.clone(),
                    repo: repo.clone(),
                    execution: check.execution,
                    attempt: check.attempt,
                })
            })
            .collect()
    }

    /// The work still owed on a daemon merge, including after a restart.
    pub fn merge_action(&self, i: &Issue) -> Option<Effect> {
        self.merge_action_in(i, &mut Default::default())
    }

    pub(crate) fn merge_action_in(
        &self,
        i: &Issue,
        pass: &mut crate::workflow::Pass,
    ) -> Option<Effect> {
        if i.finding().is_some() || pass.blocked(self, i) || self.move_blocked(i) {
            return None;
        }
        let issue = i.id.clone();
        if let Some(repo) = self.next_merge(i)
            && self.merge_command(&i.id, &repo).is_some()
        {
            let check = self.projects.get(&repo)?.merge_check.as_ref()?;
            if check.issue != issue || i.heads.get(&repo).map_or("", String::as_str) != check.head {
                return None;
            }
            if check.main.is_none() {
                return Some(Effect::RunMergeCheck { issue, repo });
            }
        }
        Some(Effect::Merge { issue })
    }

    pub(crate) fn settle_merge_checks(&mut self, out: &mut Vec<Effect>) {
        self.settle_merge_checks_in(out, &mut crate::workflow::Pass::default());
    }

    pub(crate) fn settle_merge_checks_in(
        &mut self,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        if !self.issue_flows_enabled() && self.merge_commands.is_empty() {
            return;
        }
        let mut waiting: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for i in self.issues.values().filter(|i| i.stage == Stage::Merging) {
            if let Some(repo) = self.next_merge(i)
                && self.merge_command(&i.id, &repo).is_some()
                && !self.person_merges(&i.id)
                && !pass.blocked(self, i)
                && !self.move_blocked(i)
                && !self.paused(i)
            {
                waiting.entry(repo).or_default().push(i);
            }
        }
        for (repo, p) in &self.projects {
            if p.merge_check.is_some() {
                waiting.entry(repo.clone()).or_default();
            }
        }
        for (ref repo, candidates) in waiting {
            let Some(p) = self.projects.get(repo) else {
                continue;
            };
            if let Some(check) = &p.merge_check
                && let Some(i) = self.issues.get(&check.issue)
                && i.stage == Stage::Merging
                && check.execution == i.selection.merge_execution
                && self.next_merge(i).as_ref() == Some(repo)
                && i.heads.get(repo).map_or("", String::as_str) == check.head
                && pass.blocked(self, i)
                && (check.main.is_none() || candidates.is_empty())
            {
                continue;
            }
            if let Some(check) = &p.merge_check
                && candidates.iter().any(|i| {
                    check.issue == i.id
                        && check.execution == i.selection.merge_execution
                        && i.heads.get(repo).map_or("", String::as_str) == check.head
                })
            {
                continue;
            }
            let next = candidates.into_iter().min_by_key(|i| {
                i.group
                    .as_ref()
                    .and_then(|g| self.groups.get(g))
                    .map(|g| self.rank(g, i))
                    .unwrap_or_else(|| (usize::MAX, usize::MAX, i.order, i.id.key.clone()))
            });
            self.projects.get_mut(repo).expect("project").merge_check = next.map(|i| {
                out.push(Effect::RunMergeCheck {
                    issue: i.id.clone(),
                    repo: repo.clone(),
                });
                MergeCheck {
                    issue: i.id.clone(),
                    head: i.heads.get(repo).cloned().unwrap_or_default(),
                    main: None,
                    execution: i.selection.merge_execution,
                    attempt: 0,
                }
            });
        }
        out.retain(|e| match e {
            Effect::Merge { issue } => {
                self.merge_action_in(&self.issues[issue], pass).as_ref() == Some(e)
            }
            _ => true,
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::flow::tests::saved;
    use crate::model::{NoteKind, Step};
    use crate::{Event, Verdict};
    use serde_json::json;

    pub(crate) fn watch() -> World {
        let mut w = World::default();
        let project = ProjectId::new("watch");
        w.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::ProjectFileRead {
            project,
            commit: "c0".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                "[[stage]]\nname='merge'\nmerge=true\ncheck='make check'".into(),
            )]
            .into(),
        });
        w
    }

    fn submit(w: &mut World, issue: &IssueId) {
        w.apply(&Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(issue.key.clone()),
            pulls: BTreeMap::new(),
            replies: vec![],
            tests: None,
        });
    }

    fn head(issue: &IssueId, commit: &str) -> Event {
        Event::PullHead {
            issue: issue.clone(),
            repo: issue.project.clone(),
            number: issue.key.clone(),
            head: commit.into(),
        }
    }

    fn green(w: &mut World, issue: &IssueId) -> Vec<Effect> {
        w.apply(&Event::ChecksFinished {
            issue: issue.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        })
    }

    pub(crate) fn ready(w: &mut World, issue: &IssueId) -> Vec<Effect> {
        begin(w, issue);
        submit(w, issue);
        w.apply(&head(issue, "feed"));
        let out = green(w, issue);
        if w.issues[issue].stage == Stage::Merging {
            return out;
        }
        approve(w, issue)
    }

    fn begin(w: &mut World, issue: &IssueId) {
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        w.issues.get_mut(issue).unwrap().stage = Stage::Working;
        w.start_session(issue, Step::Author, &mut Default::default());
    }

    pub(crate) fn stages(name: &str) -> serde_json::Value {
        json!([
            {"name":"implement","checkout":"worktree"},
            {"name":"review","reviewers":["angua"]},
            {"name":name,"merge":true,"check":"make bell","on":"morpork"},
            {"name":"ring","run":"make ring","on":"morpork"}
        ])
    }

    pub(crate) fn policy(
        issue: &IssueId,
        stages: &serde_json::Value,
        runs: bool,
        at: u64,
    ) -> Event {
        let Event::WorkflowSet { mut workflow } = saved(issue, stages.clone(), at) else {
            unreachable!()
        };
        workflow.runs = runs;
        Event::WorkflowSet { workflow }
    }

    pub(crate) fn observed(issue: &IssueId, commit: &str) -> crate::workflow::PullReadiness {
        crate::workflow::PullReadiness {
            number: issue.key.clone(),
            head: commit.into(),
            draft: false,
            conflicting: false,
            checks: crate::workflow::PullChecks::Passed,
        }
    }

    fn readiness(issue: &IssueId, commit: &str) -> Event {
        Event::PullReadiness {
            issue: issue.clone(),
            repo: issue.project.clone(),
            observation: observed(issue, commit),
            withdrawn: false,
        }
    }

    fn approve(w: &mut World, issue: &IssueId) -> Vec<Effect> {
        let Some(review) = w.issues[issue].active_review().cloned() else {
            return w.apply(&Event::ReviewFinished {
                issue: issue.clone(),
                round: 1,
                verdict: Verdict::Approve,
                failed: None,
                open: None,
                size: None,
                opened: None,
                took_ms: None,
            });
        };
        w.apply(&Event::SeatReviewRecorded {
            issue: issue.clone(),
            stage: review.stage.clone(),
            generation: review.generation,
            round: review.round,
            seat: review.seats[0].clone(),
            agent: None,
            verdict: Verdict::Approve,
            failed: vec![],
            open: vec![],
            dispute: false,
            report: None,
        })
    }

    fn flows() -> (World, IssueId) {
        let mut w = watch();
        let id = IssueId::new("watch", "12");
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&Event::AfterMergeStagesEnabled);
        crate::after_merge::tests::checkout(&mut w, &id.project);
        (w, id)
    }

    /// `watch#12`, approved, whose workflow waits for a person before its merge stage `name`.
    pub(crate) fn waiting(name: &str) -> (World, IssueId) {
        let (mut w, id) = flows();
        w.apply(&policy(&id, &stages(name), true, 1));
        begin(&mut w, &id);
        submit(&mut w, &id);
        w.apply(&head(&id, "feed"));
        w.apply(&readiness(&id, "feed"));
        green(&mut w, &id);
        w.apply(&policy(&id, &stages(name), false, 2));
        assert!(approve(&mut w, &id).is_empty());
        assert!(w.missing().start.is_empty());
        (w, id)
    }

    pub(crate) fn start(w: &mut World, issue: &IssueId, stage: &str) -> Vec<Effect> {
        let events = w
            .events(None, &crate::world::tests::named(w, issue, stage))
            .unwrap();
        assert_eq!(events.len(), 1);
        w.apply(&events[0])
    }

    fn ran(issue: &IssueId, main: &str, execution: u32, attempt: u32, passed: bool) -> Event {
        let mut event = checked(issue, main, passed);
        if let Event::MergeCheckRan {
            execution: e,
            attempt: a,
            ..
        } = &mut event
        {
            (*e, *a) = (execution, attempt);
        }
        event
    }

    fn merged(issue: &IssueId, repo: &ProjectId) -> Event {
        Event::Merged {
            snapshot: None,
            issue: issue.clone(),
            repo: Some(repo.clone()),
            commit: Some(format!("{repo}-merged")),
        }
    }

    pub(crate) fn run(issue: &IssueId) -> Effect {
        Effect::RunMergeCheck {
            issue: issue.clone(),
            repo: issue.project.clone(),
        }
    }

    fn checked(issue: &IssueId, main: &str, passed: bool) -> Event {
        Event::MergeCheckRan {
            execution: 0,
            attempt: 0,
            issue: issue.clone(),
            repo: issue.project.clone(),
            head: "feed".into(),
            main: main.into(),
            passed,
            tail: "bell failed to ring".into(),
        }
    }

    #[test]
    fn a_merge_check_runs_before_the_merge_and_a_failure_sends_the_issue_back() {
        let mut w = watch();
        let first = IssueId::new("watch", "12");
        let second = IssueId::new("watch", "11");
        assert_eq!(ready(&mut w, &first), [run(&first)]);
        w.projects.get_mut(&first.project).unwrap().merge_check = None;
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(w.missing().start, [run(&first)]);
        assert!(ready(&mut w, &second).is_empty());
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(w.missing().start, [run(&first)]);
        assert!(w.apply(&checked(&second, "c0", true)).is_empty());
        assert_eq!(
            w.apply(&checked(&first, "c0", true)),
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        assert_eq!(
            w.missing().start,
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(
            w.missing().start,
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        let next = w.apply(&Event::Merged {
            snapshot: None,
            issue: first.clone(),
            repo: Some(first.project.clone()),
            commit: Some("c1".into()),
        });
        assert!(next.contains(&run(&second)));
        assert_eq!(w.missing().start, [run(&second)]);
        let failed = checked(&second, "c1", false);
        let out = w.apply_at(42, &failed);
        let i = &w.issues[&second];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert!(i.fix_keeps_round);
        assert_eq!(i.send_backs, 1);
        assert!(
            matches!(&out[..], [Effect::RequestFix { issue, points }] if *issue == second && *points == i.fix && points[0].contains("make check") && points[0].contains("feed") && points[0].contains("c1")),
            "{out:?}"
        );
        assert!(
            matches!(w.notes_on(&second).as_slice(), [note] if note.kind == NoteKind::Result && note.at_ms == 42 && note.text.ends_with("bell failed to ring"))
        );
        assert!(w.projects[&second.project].merge_check.is_none());
        assert!(w.apply(&failed).is_empty());
        assert_eq!(w.notes_on(&second).len(), 1);

        let mut w = watch();
        person_merges(&mut w);
        assert!(ready(&mut w, &first).is_empty());
        assert!(w.projects[&first.project].merge_check.is_none());
        assert!(w.missing().start.is_empty());
        a_failed_named_merge_goes_back_and_needs_a_fresh_start();
    }

    fn a_failed_named_merge_goes_back_and_needs_a_fresh_start() {
        use crate::follow::tests::compare_start;
        let (mut w, id) = waiting("land");
        let merge = Effect::Merge { issue: id.clone() };
        assert_eq!(start(&mut w, &id, "land"), [run(&id)]);
        let failed = ran(&id, "c0", 1, 0, false);
        assert!(w.apply_at(42, &failed).is_empty());
        let i = &w.issues[&id];
        assert!(i.selection.start.is_none());
        assert!(i.fix[0].contains("make bell") && i.fix[0].contains("c0"));
        assert_eq!(i.send_backs, 1);
        assert!(
            matches!(w.notes_on(&id).as_slice(), [note] if note.kind == NoteKind::Result && note.text.ends_with("bell failed to ring"))
        );
        let waits = crate::view::issue_view(&w, &w.issues[&id]).waits;
        assert!(
            waits
                .iter()
                .any(|w| w.words == "waits for a person to start implement"),
            "{waits:?}"
        );
        compare_start(&w, &id, "land", "has not approved");
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert!(w.missing().start.is_empty());
        assert!(w.apply(&failed).is_empty());

        w.apply(&policy(&id, &stages("land"), true, 3));
        submit(&mut w, &id);
        w.apply(&readiness(&id, "feed"));
        green(&mut w, &id);
        w.apply(&policy(&id, &stages("land"), false, 4));
        assert!(approve(&mut w, &id).is_empty());
        compare_start(&w, &id, "land", "");
        assert_eq!(start(&mut w, &id, "land"), [run(&id)]);
        assert_eq!(w.issues[&id].merge_attempt(), (2, Some(2)));
        assert!(w.apply(&failed).is_empty());
        assert_eq!(w.notes_on(&id).len(), 1);
        assert_eq!(w.apply(&ran(&id, "c0", 2, 0, true)), [merge]);
    }

    fn named_starts_reach_the_merge_from_each_wait() {
        use crate::follow::tests::compare_start;
        use crate::stage_check::tests::{check, finish};
        let (mut w, id) = flows();
        let merge = |id: &IssueId| Effect::Merge { issue: id.clone() };
        let bare = json!([
            {"name":"implement","checkout":"worktree","check":"make lamps"},
            {"name":"land","merge":true}
        ]);
        w.apply(&policy(&id, &bare, true, 1));
        begin(&mut w, &id);
        w.apply(&policy(&id, &bare, false, 2));
        let mut plain = w.clone();
        submit(&mut plain, &id);
        plain.apply(&head(&id, "feed"));
        compare_start(&plain, &id, "land", "readiness is unknown");
        plain.apply(&readiness(&id, "feed"));
        compare_start(&plain, &id, "land", "");
        assert_eq!(start(&mut plain, &id, "land"), [merge(&id)]);
        assert_eq!(plain.missing().start, [merge(&id)]);

        w.apply(&Event::PullRequestReady {
            issue: id.clone(),
            pull: Some(id.key.clone()),
            pulls: BTreeMap::new(),
            replies: vec![],
            tests: w.before_review(&id, true),
        });
        w.apply(&head(&id, "feed"));
        w.apply(&readiness(&id, "feed"));
        assert!(w.missing().start.is_empty());
        assert!(matches!(
            start(&mut w, &id, "land").as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert!(matches!(
            w.missing().start.as_slice(),
            [Effect::PrepareReview { .. }]
        ));
        assert_eq!(finish(&mut w, &id, check("feed", true)), [merge(&id)]);

        let (mut later, id) = flows();
        later.apply(&policy(&id, &stages("land"), true, 1));
        begin(&mut later, &id);
        submit(&mut later, &id);
        later.apply(&head(&id, "feed"));
        later.apply(&readiness(&id, "feed"));
        approve(&mut later, &id);
        later.apply(&policy(&id, &stages("land"), false, 2));
        assert!(green(&mut later, &id).is_empty());
        assert!(later.observes_waiting_merge(&later.issues[&id]));
        assert_eq!(later.issues[&id].stage, Stage::Ready);
        compare_start(&later, &id, "land", "");
        let mut pushed = later.clone();
        assert!(pushed.apply(&head(&id, "cafe")).is_empty());
        pushed.apply(&readiness(&id, "cafe"));
        compare_start(&pushed, &id, "land", "has not approved");
        assert_eq!(start(&mut later, &id, "land"), [run(&id)]);
    }

    fn one_start_merges_each_repository_in_order() {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let (mut w, _) = flows();
        let area = ProjectId::new("city");
        let repos = [ProjectId::new("watch"), ProjectId::new("guild")];
        w.apply(&Event::ProjectAdded {
            project: repos[1].clone(),
            tracker: String::new(),
            name: "ankh-morpork/guild".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::AreaDefined {
            area: area.clone(),
            name: "Ankh-Morpork".into(),
            projects: repos.to_vec(),
            tracker: "fake".into(),
            tracker_name: "CITY".into(),
        });
        let id = IssueId::new("city", "12");
        let text = "[[stage]]\nname='implement'\ncheckout='worktree'\n[[stage]]\nname='land'\nmerge=true\ncheck='make bell'\non='morpork'\n[[stage]]\nname='ring'\nrun='make ring'\non='morpork'\n";
        for repo in &repos {
            w.apply(&Event::ProjectFileRead {
                project: repo.clone(),
                commit: "c0".into(),
                text: None,
                briefs: [(crate::flow::FILE.into(), text.into())].into(),
            });
        }
        w.apply(&policy(&id, &json!(null), true, 1));
        begin(&mut w, &id);
        w.issues.get_mut(&id).unwrap().plan = Some(crate::model::Plan {
            repos: repos.to_vec(),
            ..Default::default()
        });
        w.apply(&Event::PullRequestReady {
            issue: id.clone(),
            pull: None,
            pulls: repos
                .iter()
                .map(|r| (r.clone(), format!("{r}-1")))
                .collect(),
            replies: vec![],
            tests: None,
        });
        for repo in &repos {
            let number = format!("{repo}-1");
            w.apply(&Event::PullHead {
                issue: id.clone(),
                repo: repo.clone(),
                number: number.clone(),
                head: "feed".into(),
            });
            let mut observation = observed(&id, "feed");
            observation.number = number;
            w.apply(&Event::PullReadiness {
                issue: id.clone(),
                repo: repo.clone(),
                observation,
                withdrawn: false,
            });
        }
        green(&mut w, &id);
        w.apply(&policy(&id, &json!(null), false, 2));
        assert!(approve(&mut w, &id).is_empty());
        let name = w.issue_flow(&id).merge_stage().unwrap().name.clone();
        compare_start(&w, &id, &name, "");
        let check = |repo: &ProjectId| Effect::RunMergeCheck {
            issue: id.clone(),
            repo: repo.clone(),
        };
        let passed = |repo: &ProjectId| {
            let mut event = ran(&id, "c0", 1, 0, true);
            if let Event::MergeCheckRan { repo: r, .. } = &mut event {
                *r = repo.clone();
            }
            event
        };
        let mut out = start(&mut w, &id, &name);
        for repo in &repos {
            assert_eq!(out, [check(repo)]);
            let mut held = w.clone();
            held.apply(&Event::Held);
            held.apply(&Event::Resumed);
            assert_eq!(held.missing().start, [check(repo)]);
            compare_start(&w, &id, &name, "pending");
            assert_eq!(
                w.apply(&passed(repo)),
                [Effect::Merge { issue: id.clone() }]
            );
            out = w.apply(&merged(&id, repo));
        }
        assert!(out.is_empty(), "{out:?}");
        let i = &w.issues[&id];
        assert!(i.selection.start.is_none());
        assert_eq!(i.stage, Stage::Merging);
        assert_eq!(i.after_merge.len(), 2);
        let mut again = World::from_loaded(w.objects(), w.catalog.clone());
        assert!(again.missing().start.is_empty());
        assert!(again.after_merge_again().is_empty());
        for repo in &repos {
            assert!(again.apply(&merged(&id, repo)).is_empty());
            let queue = &again.projects[repo].after_merge;
            assert_eq!(queue.waiting_stage(&id), Some("ring"));
            let kept = serde_json::to_string(queue).unwrap();
            assert!(kept.contains(&format!("{repo}-merged")), "{kept}");
        }
        compare_start(&again, &id, &name, "no unmerged pull request");
        assert!(again.events(None, &named(&again, &id, "ring")).is_ok());
        assert!(!w.workflows[&id].runs);
    }

    fn person_merges(w: &mut World) {
        w.apply(&Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: None,
            key: "merged_by".into(),
            value: crate::settings::Value::Text("person".into()),
            by: "person".into(),
        });
    }

    #[test]
    fn main_moving_before_the_merge_runs_the_check_again() {
        let mut w = watch();
        let id = IssueId::new("watch", "12");
        let next = IssueId::new("watch", "11");
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&saved(
            &id,
            json!([
                {"name":"implement","checkout":"worktree","brief":"Cast the bell."},
                {"name":"land","merge":true,"check":"make bell","on":"quirm","timeout_minutes":3},
                {"name":"ring","run":"make ring","on":"quirm"},
                {"name":"listen","run":"make listen","on":"quirm"}
            ]),
            1,
        ));
        let result = |main: &str, attempt, passed| {
            let mut event = checked(&id, main, passed);
            if let Event::MergeCheckRan {
                execution,
                attempt: serial,
                ..
            } = &mut event
            {
                *execution = 1;
                *serial = attempt;
            }
            event
        };
        assert_eq!(ready(&mut w, &id), [run(&id)]);
        let author = w.issues[&id].selection.get("implement").unwrap().clone();
        let mut review = w.clone();
        review.apply(&saved(
            &id,
            json!([
                {"name":"implement","checkout":"worktree"},
                {"name":"inspect","reviewers":["angua"]},
                {"name":"land","merge":true}
            ]),
            2,
        ));
        let mut wrong_pull = head(&id, "cafe");
        if let Event::PullHead { number, .. } = &mut wrong_pull {
            *number = "57".into();
        }
        review.apply(&wrong_pull);
        assert_eq!(review.issues[&id].selection, w.issues[&id].selection);
        review.apply(&head(&id, "cafe"));
        assert_eq!(review.issues[&id].active_review().unwrap().seats, ["angua"]);

        let mut retry = w.clone();
        retry.apply(&saved(
            &id,
            json!([
                {"name":"implement","checkout":"worktree","brief":"Replace the bell."},
                {"name":"land","merge":true,"check":"make chime"},
                {"name":"ring","run":"make peal","on":"morpork"}
            ]),
            2,
        ));
        let failed = result("c0", 0, false);
        assert!(
            matches!(retry.apply(&failed).as_slice(), [Effect::RequestFix { points, .. }] if points[0].contains("make bell"))
        );
        let selection = &retry.issues[&id].selection;
        assert!(selection.merges.is_empty());
        assert_eq!(selection.stages, std::slice::from_ref(&author));
        submit(&mut retry, &id);
        assert_eq!(green(&mut retry, &id), [run(&id)]);
        let pending = retry.projects[&id.project].merge_check.clone().unwrap();
        assert_eq!(
            (pending.head.as_str(), pending.attempt, pending.execution),
            ("feed", 0, 2)
        );
        assert_eq!(
            retry.merge_command(&id, &id.project).unwrap().command,
            "make chime"
        );
        let commands = retry.after_merge_commands(&id, &id.project);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].command, "make peal");
        assert_eq!(retry.issue_flow(&id).after_merge(), commands);
        assert!(retry.apply(&failed).is_empty());
        assert_eq!(
            retry.projects[&id.project].merge_check.as_ref(),
            Some(&pending)
        );
        assert_eq!(retry.issues[&id].stage, Stage::Merging);

        assert_eq!(
            w.apply(&result("c0", 0, true)),
            [Effect::Merge { issue: id.clone() }]
        );
        w.apply(&saved(&id, json!(null), 2));
        let pinned = w.merge_command(&id, &id.project).unwrap();
        assert_eq!(pinned.command, "make bell");
        assert_eq!(pinned.on.0, "quirm");
        assert_eq!(pinned.timeout_minutes, 3);
        assert!(ready(&mut w, &next).is_empty());
        let moved = Event::MainMovedBeforeMerge {
            issue: id.clone(),
            repo: id.project.clone(),
            main: "c1".into(),
        };
        assert_eq!(w.apply(&moved), [run(&id)]);
        assert_eq!(w.issues[&id].selection.merge_execution, 1);
        assert_eq!(
            w.merge_command(&id, &id.project).unwrap().command,
            "make bell"
        );
        assert!(w.apply(&result("c0", 0, true)).is_empty());
        assert_eq!(w.missing().start, [run(&id)]);
        assert!(w.apply(&moved).is_empty());
        assert_eq!(
            w.apply(&result("c1", 1, true)),
            [Effect::Merge { issue: id.clone() }]
        );
        assert!(w.apply(&moved).is_empty());
        for (person, round) in [(false, 1), (true, 2)] {
            let mut reopened = w.clone();
            if person {
                person_merges(&mut reopened);
            }
            reopened.apply(&head(&id, "feed"));
            assert_eq!(reopened.issues[&id].selection, w.issues[&id].selection);
            let out = reopened.apply(&head(&id, "cafe"));
            assert_eq!(out.contains(&run(&next)), !person);
            assert!(reopened.apply(&result("c1", 1, false)).is_empty());
            let item = &reopened.issues[&id];
            assert_eq!(item.stage, Stage::InReview { round });
            assert_eq!(item.selection.stages, std::slice::from_ref(&author));
            assert!(item.selection.merges.is_empty());
            assert!(reopened.notes_on(&id).is_empty());
            green(&mut reopened, &id);
            let item = &reopened.issues[&id];
            assert_eq!(item.stage, Stage::Merging);
            assert_eq!(item.selection.merge_execution, 2);
            assert_eq!(
                reopened.merge_command(&id, &id.project).unwrap().command,
                "make check"
            );
            assert!(!reopened.needs_merge_commit(&id, &id.project));
            assert_eq!(
                reopened.issue_flow(&id).merge_stage().unwrap().name,
                "merge"
            );
        }
        a_named_merge_keeps_its_start_only_while_its_target_stands();
        named_starts_reach_the_merge_from_each_wait();
        one_start_merges_each_repository_in_order();
    }

    fn a_named_merge_keeps_its_start_only_while_its_target_stands() {
        use crate::follow::tests::compare_start;
        use crate::ids::{AgentId, DecisionId};
        use crate::model::{Decision, DecisionKind};
        let (mut w, id) = waiting("land");
        let saved_policy = w.workflows[&id].clone();
        let merge = [Effect::Merge { issue: id.clone() }];
        let ruling = Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: id.clone(),
                by: AgentId::new("vetinari"),
                kind: DecisionKind::Ruling { approve: true },
                question: "Does the bell ring?".into(),
                options: vec!["merge".into(), "fix first".into()],
                chosen: 0,
                reason: "it rings".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        };
        w.apply(&ruling);
        let overturned = Event::DecisionOverturned {
            decision: DecisionId(1),
            by: "person".into(),
            to: 1,
            reason: "it is cracked".into(),
        };
        let closed = Event::PullClosed {
            issue: id.clone(),
            repo: id.project.clone(),
            number: id.key.clone(),
        };
        let pushed = head(&id, "cafe");
        for lost in [&overturned, &closed, &pushed] {
            let mut waits = w.clone();
            assert!(waits.apply(lost).is_empty(), "{lost:?}");
            waits.apply(&readiness(&id, "cafe"));
            let why = if lost == &closed { "missing pull" } else { "" };
            let land = crate::world::tests::named(&waits, &id, "land");
            assert!(waits.events(None, &land).unwrap_err().contains(why));
            if lost == &pushed {
                compare_start(&waits, &id, "land", "has not approved");
                let i = &waits.issues[&id];
                assert!(i.flow.as_ref().unwrap().completed.contains("implement"));
                assert!(!i.flow.as_ref().unwrap().completed.contains("review"));
                waits.apply(&policy(&id, &stages("land"), true, 3));
                assert_eq!(waits.issues[&id].active_review().unwrap().stage, "review");
            }
        }

        assert_eq!(start(&mut w, &id, "land"), [run(&id)]);
        compare_start(&w, &id, "land", "already pending");
        assert_eq!(w.apply(&ran(&id, "c0", 1, 0, true)), merge);
        let moved = Event::MainMovedBeforeMerge {
            issue: id.clone(),
            repo: id.project.clone(),
            main: "c1".into(),
        };
        assert_eq!(w.apply(&moved), [run(&id)]);
        assert!(w.apply(&moved).is_empty());
        assert!(w.apply(&ran(&id, "c0", 1, 0, true)).is_empty());
        for stage in ["implement", "land"] {
            let mut back = w.clone();
            let to = back.stage_move(&back.issues[&id], "implement").unwrap();
            let change = |change| Event::StageMoved {
                issue: id.clone(),
                change: Box::new(change),
            };
            back.apply(&change(to));
            assert!(back.issues[&id].selection.start.is_none());
            compare_start(&back, &id, "land", "missing pull request");
            if stage == "land" {
                back.issues.get_mut(&id).unwrap().stage = Stage::Working;
                submit(&mut back, &id);
                back.apply(&head(&id, "feed"));
                back.apply(&readiness(&id, "feed"));
                let to = back.stage_move(&back.issues[&id], "land").unwrap();
                back.apply(&change(to));
                compare_start(&back, &id, "land", "has not approved");
            }
            assert!(back.missing().start.is_empty());
        }
        let current = ran(&id, "c1", 1, 1, true);
        for lost in [&overturned, &closed, &pushed] {
            let mut gone = w.clone();
            assert!(gone.apply(lost).is_empty(), "{lost:?}");
            assert!(gone.issues[&id].selection.start.is_none());
            assert!(gone.apply(&current).is_empty());
            assert!(gone.missing().start.is_empty());
            assert!(!gone.can_merge(&gone.issues[&id]));
        }
        assert_eq!(w.apply(&current), merge);
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(w.missing().start, merge);
        assert!(w.can_merge(&w.issues[&id]));
        let mut held = w.clone();
        held.apply(&Event::Held);
        assert!(held.missing().start.is_empty() && !held.can_merge(&held.issues[&id]));
        assert!(held.apply(&current).is_empty());
        held.apply(&Event::Resumed);
        assert_eq!(held.missing().start, [run(&id)]);
        assert!(held.issues[&id].selection.start.is_some());
        let mut elsewhere = w.clone();
        elsewhere.claims = Some(crate::Claims {
            global: true,
            ..Default::default()
        });
        assert!(elsewhere.missing().start.is_empty());
        assert!(!elsewhere.can_merge(&elsewhere.issues[&id]));
        let mut manual = w.clone();
        person_merges(&mut manual);
        assert!(manual.missing().start.is_empty() && !manual.can_merge(&manual.issues[&id]));

        assert!(w.apply(&merged(&id, &id.project)).is_empty());
        assert_eq!(w.issues[&id].stage, Stage::Merging);
        assert!(w.issues[&id].selection.start.is_none());
        let mut w = World::from_loaded(w.objects(), w.catalog.clone());
        assert!(w.missing().start.is_empty() && w.after_merge_again().is_empty());
        assert_eq!(
            start(&mut w, &id, "ring"),
            [Effect::RunAfterMerge {
                project: id.project.clone()
            }]
        );
        assert_eq!(w.workflows[&id], saved_policy);
    }
}
