//! What an agent is told when it starts. Each role gets its task in full: what to
//! do, what done means, and the one command that reports it done. Agents use the
//! same `temet-work` commands a person does.

#[cfg(test)]
pub(crate) use temet_work_model::brief::issue_notes_part;
pub use temet_work_model::brief::{
    Analysing, Covered, Held, Investigating, MARKER, Pulled, RULING, Rules, STOP, Workplace,
    analyse, asks_answer, before_author_stop, called, fixes, fixes_hearing, investigate,
    investigation_nudge, moved, next_round, next_round_hearing, nudge, nudge_before_stop,
    request_verdict, resume_after_end, resume_message, resumed_by_person, review_hearing,
    revision_hearing, told, told_on, write, written,
};
#[cfg(test)]
use temet_work_model::brief::{
    INVESTIGATOR_READS, LEAVE_THE_CHECKOUT, LEAVE_THE_FOLDER, RULE_POINTER, hold_to_the_issue,
    how_to_judge, investigator_reads_here, marked, reading_thread, recording_notes,
    working_together,
};
pub(crate) use temet_work_model::brief::{
    MOST_POINTS, closed_issue, discussion, moved_prompt, numbered, reply_flags, stage,
};
use temet_work_model::brief::{checks, cut_pointer, fix_parts, revision_parts, round_parts};

#[cfg(test)]
use std::path::PathBuf;

use crate::fit::{self, Part};
#[cfg(test)]
use crate::ids::IssueId;
use crate::model::{Issue, Role};
#[cfg(test)]
use crate::placement::ReadersFolder;

/// The text of a brief before its [`STOP`] paragraph, for tests of how the task itself ends.
/// Panics when the brief has no such paragraph.
#[cfg(test)]
pub(crate) fn before_stop(task: &str) -> &str {
    task.split_once(&format!("\n\n{STOP}"))
        .map(|(before, _)| before)
        .unwrap_or_else(|| panic!("no stop paragraph in: {task}"))
}

impl crate::World {
    /// The stage message for a running or resumed agent.
    pub fn continuation(
        &self,
        agent: &crate::model::Agent,
        issue: &Issue,
        round: Option<u8>,
        points: &[String],
    ) -> crate::prompt::Prompt {
        let heard: Vec<_> = self.notes_since(&agent.id).into_iter().cloned().collect();
        let stage = agent.stage.as_deref();
        let mut parts = if let Some(n) = round {
            let pulls = self.pulled(issue);
            let review = issue.for_review(stage);
            revision_parts(&review, n, &pulls, &heard).unwrap_or_else(|| {
                let approved = if self.session_judged(agent, &issue.id) {
                    issue.approved_at(stage)
                } else {
                    Default::default()
                };
                round_parts(&review, n, &pulls, &approved, &heard, &self.reads_of(agent))
            })
        } else {
            fix_parts(issue, &self.repos_of(issue), points, &heard)
        };
        let at = parts.len().saturating_sub(1);
        let mut evidence = self.evidence(issue, agent.role, stage, &heard);
        if agent.role == Role::Author && issue.plan.is_some() {
            evidence.push(Part::Whole("The plan's checks:\n".into()));
            evidence.push(checks(issue, false, &cut_pointer(&issue.id)));
        }
        parts.splice(at..at, evidence);
        parts.insert(0, Part::Whole(format!("{MARKER} ")));
        self.with_heads(fit::layout(parts, self.prompt_limit(&issue.id)), issue)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId, ProjectId};
    use crate::model::{Check, Plan, Stage};
    use crate::world::World;

    #[test]
    fn a_refiner_is_told_the_effort_rule_the_persons_settings_the_plan_stage_text_and_to_read_the_default_branch()
     {
        the_refiners_brief_says_how_a_plan_sets_the_authors_effort();
        the_refiners_brief_names_the_settings_only_a_person_sets();
        a_refiner_is_told_the_projects_plan_stage_text();
        a_refiner_reads_the_default_branch_not_the_files_in_its_folder();
    }

    fn the_refiners_brief_says_how_a_plan_sets_the_authors_effort() {
        let id = IssueId::new("ankh", "1");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let brief = write(
            Role::Refiner,
            &world.issues[&id],
            None,
            &[],
            Workplace::default(),
            &[],
            &[],
        );
        let example = include_str!("../../../docs/commands.md")
            .split_once("## An issue's workflow")
            .unwrap()
            .1
            .split_once("```sh\n")
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0;
        assert!(brief.task.contains(example), "{}", brief.task);
        for line in [
            "A settings: map beside checks: sets the author's effort",
            "effort: low",
            "Each plan replaces all three lists.",
        ] {
            assert!(brief.task.contains(line), "{line} is not in {}", brief.task);
        }
        assert!(!brief.task.contains("model: opus"), "{}", brief.task);
    }

    fn the_refiners_brief_names_the_settings_only_a_person_sets() {
        let id = IssueId::new("ankh", "1");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let brief = write(
            Role::Refiner,
            &world.issues[&id],
            None,
            &[],
            Workplace::default(),
            &[],
            &[],
        );
        let (_, named) = brief
            .task
            .split_once("Only a person sets ")
            .expect("the sentence");
        let (named, _) = named.split_once(':').expect("its end");
        let named: Vec<&str> = named.split(", ").collect();
        for key in ["runtime", "runner", "ci"] {
            assert!(named.contains(&key), "{key} is not in {named:?}");
        }
        assert!(
            brief.task.contains(
                "A plain model is recorded for the runtime the issue's author runs, its group's \
                 agent's, as model.<that runtime>, when you write it, and is refused when that \
                 runtime does not take it; model.<runtime> names the runtime a model is for. An \
                 effort, such as effort: high, is the author's too, and is refused when its \
                 runtime takes no such effort."
            ),
            "{}",
            brief.task
        );
    }

    /// temet-work's own stage file, by path.
    fn own_stage_files() -> [(&'static str, &'static str); 1] {
        [(crate::flow::FILE, include_str!("../../../.temet/flow.toml"))]
    }

    /// A read of `project`'s own files that finds temet-work's own stage file.
    pub(crate) fn own_stages_read(project: &str) -> Event {
        Event::ProjectFileRead {
            project: ProjectId::new(project),
            commit: "5eed1e55b0a710".into(),
            text: None,
            briefs: own_stage_files()
                .iter()
                .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
                .collect(),
        }
    }

    /// A world where project watch's own files are temet-work's stage files.
    fn watch_world() -> World {
        let mut world = World::default();
        world.apply(&Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&own_stages_read("watch"));
        world
    }

    /// What project watch tells an agent of `role` on `issue`.
    fn watch_notes(role: Role, issue: &IssueId) -> Vec<(ProjectId, String)> {
        watch_world().brief_notes_on(issue, &[ProjectId::new("watch")], role)
    }

    /// The task of an agent of `role` on `issue` in project watch, whose own
    /// files are temet-work's stage files.
    fn ruled_task(role: Role, issue: &Issue) -> String {
        let place = Workplace {
            notes: watch_notes(role, &issue.id),
            ..Workplace::default()
        };
        write(
            role,
            issue,
            Some("ankh-morpork/watch"),
            &[],
            place,
            &[],
            &[],
        )
        .task
    }

    /// The heading a project's instructions for a stage come under in a brief.
    const WATCH_RULES: &str = "watch's own instructions:\n";

    #[test]
    fn each_role_hears_its_own_stage_text_and_a_reader_leaves_its_folder_or_shared_checkout_alone()
    {
        each_role_is_told_its_own_stages_text_from_the_projects_stage_file_and_no_other();
        a_reader_is_told_to_leave_its_folder_alone_held_or_not();
        a_reader_in_a_checkout_its_projects_readers_share_reads_the_files_there();
    }

    fn each_role_is_told_its_own_stages_text_from_the_projects_stage_file_and_no_other() {
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(vec!["the lamp is lit".into()]));
        let world = watch_world();
        let roles = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter];
        let text = |role| world.stage_text(&issue.id, &ProjectId::new("watch"), role);
        for role in roles {
            let own = text(role);
            let bare = lamp_task(role, &issue);
            let ruled = ruled_task(role, &issue);
            assert!(!bare.contains(WATCH_RULES), "{role:?}:\n{bare}");
            assert!(
                ruled.contains(&format!("{WATCH_RULES}{}\n\n", own.trim())),
                "{role:?}:\n{ruled}"
            );
            for other in roles.into_iter().filter(|r| *r != role) {
                let said = crate::flow::parse(own_stage_files()[0].1)
                    .unwrap()
                    .stage_of(match other {
                        Role::Refiner => crate::model::Step::Refine,
                        Role::Author => crate::model::Step::Author,
                        _ => crate::model::Step::Review,
                    })
                    .and_then(|s| s.brief.clone())
                    .unwrap_or_default();
                let step_of = |r| matches!(r, Role::Reviewer | Role::Arbiter);
                if !said.is_empty() && !(step_of(role) && step_of(other)) {
                    assert!(
                        !ruled.contains(said.trim()),
                        "{role:?} holds {other:?}'s text"
                    );
                }
            }
        }
    }

    fn a_reader_is_told_to_leave_its_folder_alone_held_or_not() {
        let issue = lamp_issue();
        let told = [
            "an author may be changing files in it or be given it while you work",
            "Do not switch its branch or change any file in it.",
            "Make no checkout or clone of any repository, build nothing and run no tests: CI runs \
             the checks on every pull request.",
            "temet-work show PROJECT PATH prints a file",
            "temet-work search PROJECT PATTERN prints each line that matches PATTERN",
            "Add --at ISSUE to read at the head of that issue's pull request",
        ];
        for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
            for shared in [false, true] {
                let place = Workplace {
                    shared,
                    ..Workplace::default()
                };
                let task = write(role, &issue, None, &[], place, &[], &[]).task;
                for line in told {
                    assert!(
                        task.contains(line),
                        "{role:?}, shared {shared}: missing {line:?} in:\n{task}"
                    );
                }
            }
        }
        let id = &issue.id;
        let reviewer = lamp_task(Role::Reviewer, &issue);
        for line in [
            format!("temet-work change {id} prints each open pull request whole"),
            format!("temet-work show PROJECT PATH --at {id}"),
            format!("temet-work ci {id} prints each check's state"),
            "judge the code and its tests by reading them, and do not run them again.".to_string(),
        ] {
            assert!(reviewer.contains(&line), "missing {line:?} in:\n{reviewer}");
        }
        let arbiter = lamp_task(Role::Arbiter, &issue);
        assert!(
            arbiter.contains(&format!("CI's results with temet-work ci {id}")),
            "{arbiter}"
        );
        let again = next_round(&issue, 2, &[], &[]);
        for line in told {
            assert!(again.contains(line), "missing {line:?} in:\n{again}");
        }
        assert!(
            again.contains(&format!(
                "temet-work change {id} prints the change as it is now"
            )),
            "{again}"
        );
        for text in [&reviewer, &arbiter, &again] {
            for gone in ["separate checkout", "Run the checks yourself", "git show"] {
                assert!(!text.contains(gone), "{gone:?} in:\n{text}");
            }
        }
    }

    #[test]
    fn a_reviewer_hears_the_checks_its_stage_text_the_last_rounds_points_and_what_changed_since_its_head()
     {
        gathered_round();
        a_reviewer_hears_the_plans_checks_and_its_projects_stage_text_on_every_round();
        a_reviewer_is_told_the_checks_and_the_points_of_the_round_before_by_number();
        a_reviewer_told_of_a_commit_pushed_in_review_judges_what_changed_since_its_head();
    }

    fn gathered_round() {
        use crate::prompt::{Change, Gather, Prompt};
        use crate::runs::tests::{rows, watch_12, world};
        use crate::settings::{Scope, Value};
        let mut w = world();
        let id = watch_12();
        let project = id.project.clone();
        for (at, mut e) in rows().into_iter().take_while(|(at, _)| *at < 6200) {
            if let Event::ReviewFinished { failed, .. } = &mut e {
                *failed = Some(vec![1])
            }
            if let Event::PlanWritten { plan, .. } = &mut e {
                plan.checks
                    .push(Check::new("The rota covers Sam", "Read the rota"));
            }
            w.apply_at(at, &e);
            if at == 4200 {
                w.issues
                    .get_mut(&id)
                    .unwrap()
                    .heads
                    .insert(project.clone(), "f00d".into());
                let receipt = w.receipt(
                    &id,
                    Some("review"),
                    &Prompt::default(),
                    None,
                    true,
                    &mut vec![],
                );
                w.apply(&Event::PromptRecorded {
                    issue: id.clone(),
                    agent: AgentId::new("angua"),
                    receipt: Box::new(receipt),
                });
            }
        }
        let i = w.issues.get_mut(&id).unwrap();
        i.heads.insert(project.clone(), "beef".into());
        let request = w.change_request(&w.issues[&id], "review", 2).unwrap();
        assert_eq!(request.previous_head(&project), Some("f00d"));
        let change = Change {
            files: Some(vec!["watch.rs".into()]),
            project: project.clone(),
            base: "cafe".into(),
            head: "beef".into(),
            commits: Ok(format!("{}beef Fix the rota", "old commit\n".repeat(3000))),
            patch: Ok("+Sam Vimes".into()),
            delta: Some(Ok("+Carrot".into())),
            functions: Ok("added watch.rs:1 fn rota() {}".into()),
        };
        w.gathered.insert(
            request.key(),
            Gather {
                request: request.clone(),
                changes: Some(std::sync::Arc::new(vec![change.clone()])),
            },
        );
        let budget = |n| Event::SettingSet {
            scope: Scope::Task(id.clone()),
            role: None,
            key: "context_budget".into(),
            value: Value::Number(n),
            by: "person".into(),
        };
        w.apply(&budget(3500));
        let launch = |w: &World, role| w.launch(&GroupId::new("watch"), role, &id, None).unwrap();
        let mut prior = w.snapshot_merge(
            &w.issues[&id],
            &project,
            "49",
            "",
            Some(vec!["watch.rs".into()]),
        );
        prior.issue = IssueId::new("watch", "9");
        prior.title = "Light the lamps".into();
        prior.labels = Some(vec!["lamps".into()]);
        prior.at_ms = 1;
        w.remember(prior.clone(), false);
        assert!(
            !launch(&w, Role::Refiner)
                .brief
                .task
                .contains("earlier merged issues")
        );
        w.apply(&budget(28000));
        let full = launch(&w, Role::Reviewer);
        assert!(
            full.brief
                .task
                .contains("watch#9 — Light the lamps (watch:watch.rs)")
        );
        w.apply(&budget(3500));
        let review = launch(&w, Role::Reviewer);
        let prompt = &review.prompts.fresh;
        let mut related = w.clone();
        related.issues.get_mut(&id).unwrap().labels = prior.labels.clone();
        assert!(
            launch(&related, Role::Refiner)
                .brief
                .task
                .contains("watch#9 — Light the lamps")
        );
        let mut other = prior.clone();
        other.repo = ProjectId::new("guild");
        let mut isolated = w.clone();
        isolated.history.clear();
        isolated.remember(other, false);
        assert!(
            !launch(&isolated, Role::Reviewer)
                .brief
                .task
                .contains("earlier merged issues")
        );
        for n in 10..=21 {
            let mut r = prior.clone();
            r.issue = IssueId::new("watch", n.to_string());
            r.at_ms = n;
            related.remember(r, false);
        }
        let lines = related.related(&related.issues[&id], Role::Refiner, &[]);
        assert_eq!(lines.len(), 10);
        assert!(lines[0].starts_with("watch#21 ") && lines[9].starts_with("watch#11 "));
        assert!(!lines.concat().contains("watch#12 "));
        let short = fit::layout(
            related.evidence(&related.issues[&id], Role::Refiner, None, &[]),
            350,
        )
        .text();
        assert!(
            short.contains("earlier merged issues: ") && short.contains("older entries omitted"),
            "{short}"
        );
        let task = &review.brief.task;
        assert_eq!(prompt.text(), *task);
        assert_eq!(prompt.tokens, task.len().div_ceil(4));
        assert!(prompt.tokens <= 3500 && task.len() <= fit::LIMIT);
        let mut last = 0;
        for text in [
            "round 1, verdict block, checks failed [1]",
            "commits watch#57 cafe..beef",
            "older entries omitted",
            "beef Fix the rota",
            "full patch watch#57 cafe..beef",
            "+Sam Vimes",
            "patch since round 1 watch#57 f00d..beef",
            "+Carrot",
            "added watch.rs:1 fn rota() {}",
        ] {
            last += task[last..]
                .find(text)
                .unwrap_or_else(|| panic!("missing {text}: {task}"));
        }
        for role in [Role::Refiner, Role::Author, Role::Arbiter] {
            let task = launch(&w, role).brief.task;
            assert!(task.contains("verdict block"), "{role:?}");
            assert_eq!(task.contains("+Carrot"), role == Role::Arbiter);
        }
        for (head, expected) in [("f00d", "(empty)"), ("beef", "unavailable: missing commit")] {
            w.issues
                .get_mut(&id)
                .unwrap()
                .heads
                .insert(project.clone(), head.into());
            let request = w.change_request(&w.issues[&id], "review", 2).unwrap();
            let c = Change {
                head: head.into(),
                delta: Some(Err("missing commit".into())),
                patch: Ok("夜".repeat(60000)),
                ..change.clone()
            };
            w.gathered.insert(
                request.key(),
                Gather {
                    request,
                    changes: Some(std::sync::Arc::new(vec![c])),
                },
            );
            let review = launch(&w, Role::Reviewer);
            let task = &review.brief.task;
            assert!(
                task.contains(expected)
                    && task.contains("cut from")
                    && task.contains("fn rota()")
                    && task.len() <= 14000,
                "{expected}"
            );
            assert!(crate::variants::spans_refused(task, &review.spans).is_ok());
        }
        w.apply(&budget(28000));
        an_approved_round(w.clone(), &change);
        w.apply(&budget(1));
        assert!(
            launch(&w, Role::Reviewer)
                .prompts
                .refusal
                .unwrap()
                .contains("context_budget")
        );
    }

    /// The message for round 1 again after angua approved f00d in it.
    fn an_approved_round(mut w: World, change: &crate::prompt::Change) {
        let (id, project) = (crate::runs::tests::watch_12(), change.project.clone());
        let issue = w.issues.get_mut(&id).unwrap();
        issue.heads.insert(project.clone(), "beef".into());
        issue.stage = Stage::InReview { round: 1 };
        issue.round = 1;
        let review = issue.reviews.last_mut().unwrap();
        review.approve = true;
        let mut older = review.clone();
        older.heads.clear();
        let mut stored = serde_json::to_value(&*review).unwrap();
        assert_eq!(stored["heads"]["watch"]["head"], "f00d");
        stored.as_object_mut().unwrap().remove("heads");
        assert_eq!(serde_json::to_value(&older).unwrap(), stored);
        older = serde_json::from_value(stored).unwrap();
        let since = "patch since the approved commit watch#57 f00d..beef:\n";
        let named = "You approved commit f00d, and the commit there now is beef.";
        for (case, shown) in [
            ("approved", Some("+Carrot")),
            ("unread", Some("[unavailable: copy missing]")),
            ("older record", None),
            ("replaced pull request", None),
        ] {
            let mut w = w.clone();
            let issue = w.issues.get_mut(&id).unwrap();
            match case {
                "older record" => *issue.reviews.last_mut().unwrap() = older.clone(),
                "replaced pull request" => {
                    issue.pulls.insert(project.clone(), "58".into());
                }
                _ => {}
            }
            let request = w.change_request(&w.issues[&id], "review", 1).unwrap();
            assert_eq!(request.wants_delta(&project), shown.is_some(), "{case}");
            let read = match case {
                "unread" => request.failed(&project, "copy missing"),
                _ => change.clone(),
            };
            let gather = crate::prompt::Gather {
                request: request.clone(),
                changes: Some(std::sync::Arc::new(vec![read])),
            };
            w.gathered.insert(request.key(), gather);
            let reviewer = &w.agents[&AgentId::new("angua")];
            let said = w
                .continuation(reviewer, &w.issues[&id], Some(1), &[])
                .text();
            assert_eq!(said.contains(named), shown.is_some(), "{case}: {said}");
            assert_eq!(
                said.contains("read only the commits since f00d"),
                shown.is_some(),
                "{case}"
            );
            match shown {
                Some(shown) => assert!(said.contains(&format!("{since}{shown}")), "{said}"),
                None => assert!(!said.contains("patch since"), "{case}: {said}"),
            }
        }
    }

    fn a_reviewer_hears_the_plans_checks_and_its_projects_stage_text_on_every_round() {
        let id = IssueId::new("watch", "7");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Ring the bell at midnight".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check {
                    done_when: "the bell rings at midnight".into(),
                    proven_by: "the midnight test".into(),
                    state: None,
                },
                Check {
                    done_when: "a bell that jams is rung again and then reported".into(),
                    proven_by: "the jammed bell test".into(),
                    state: None,
                },
            ],
            ..Plan::default()
        });
        let brief = ruled_task(Role::Reviewer, &issue);
        assert!(
            brief.contains("It is issue 7 of ankh-morpork/watch in its tracker."),
            "{brief}"
        );
        assert!(
            brief.contains("2. a bell that jams is rung again and then reported (shown by: "),
            "{brief}"
        );
        let notes = watch_notes(Role::Reviewer, &id);
        let said = &notes[0].1;
        assert!(
            said.contains("Judge the pull request against the issue's done-when and the plan."),
            "{said}"
        );
        let again = next_round(&issue, 2, &[], &notes);
        assert!(brief.contains(&format!("{WATCH_RULES}{said}")), "{brief}");
        assert!(
            !again.contains(WATCH_RULES),
            "a running reviewer has its stage's text in its brief: {again}"
        );
        let shared = hold_to_the_issue(&id);
        assert!(brief.contains(&shared), "{brief}");
        assert!(again.contains(&shared), "{again}");
        assert!(again.contains("review round 2"), "{again}");
        let bare = lamp_task(Role::Reviewer, &issue);
        for text in [&bare, &next_round(&issue, 2, &[], &[])] {
            assert!(!text.contains(WATCH_RULES), "{text}");
        }
        assert!(
            again.ends_with(
                "Then run: temet-work review watch#7 approve\n\
                 or: temet-work review watch#7 block \"<what is still wrong>\" [\"<what else>\" ...] \
                 [--failed N ...]\n\
                 On a block, give --failed N for each check that does not hold; a check you leave \
                 unnamed counts as passed. An approve passes every check and takes no --failed."
            ),
            "{again}"
        );
        issue.round = 2;
        issue.preparation.updates.insert(
            id.project.clone(),
            crate::stage_check::Update {
                merged: vec!["beef Mend the bell".into()],
                omitted: 2,
                ..Default::default()
            },
        );
        let text = next_round(&issue, 2, &[], &[]);
        assert!(
            text.contains("beef Mend the bell") && text.contains("2 more commits"),
            "{text}"
        );
    }

    fn a_reviewer_is_told_the_checks_and_the_points_of_the_round_before_by_number() {
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![
                Check::new("a lamp with no oil is refused", "the dry lamp test"),
                Check::new(
                    "a refused lamp is listed under Problems",
                    "the problems test",
                ),
            ],
            ..Plan::default()
        });
        issue.stage = crate::model::Stage::InReview { round: 2 };
        issue.round = 2;
        issue.reviews = vec![crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: vec!["the wick is untrimmed".into(), "the glass is sooty".into()],
            replies: vec!["trimmed it".into()],
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }];
        let numbered = "The plan's checks, numbered as --failed takes them:\n\
                        1. a lamp with no oil is refused (shown by: the dry lamp test)\n\
                        2. a refused lamp is listed under Problems (shown by: the problems test)\n\
                        Review round 1 blocked on these points, numbered as --open takes them:\n\
                        1. the wick is untrimmed\n   The author's reply: trimmed it\n\
                        2. the glass is sooty\n   The author's reply: none on record\n";
        let how = "or: temet-work review watch#31 block \"<what is still wrong>\" [\"<what else>\" ...] \
                   [--failed N ...] [--open N ...]\n\
                   On a block, give --failed N for each check that does not hold; a check you leave \
                   unnamed counts as passed. Give --open N for each point of review round 1 that is \
                   still not dealt with: it stays open and joins your block's points, so the author \
                   fixes it again and the next round judges it again. Every point you leave unnamed \
                   counts as resolved, and a block may consist of kept points alone. An approve passes \
                   every check and resolves every point, and takes neither --failed nor --open.";
        let again = next_round(&issue, 2, &[], &[]);
        assert!(again.contains(numbered), "{again}");
        assert!(again.ends_with(how), "{again}");
        let brief = lamp_task(Role::Reviewer, &issue);
        assert!(brief.contains(numbered), "{brief}");
        assert!(
            before_stop(&brief).ends_with(&how.replace("<what is still wrong>", "<what to fix>")),
            "{brief}"
        );
    }

    #[test]
    fn an_arbiter_hears_the_checks_and_the_rounds_that_fit_the_last_cut_between_characters() {
        an_arbiter_hears_the_plans_checks_the_issue_and_its_projects_stage_text();
        an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves();
        a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters();
    }

    fn an_arbiter_hears_the_plans_checks_the_issue_and_its_projects_stage_text() {
        let id = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Shut the gate at dusk".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check {
                    done_when: "the gate shuts at dusk".into(),
                    proven_by: "the dusk test".into(),
                    state: None,
                },
                Check {
                    done_when: "a gate that sticks is tried again and then reported".into(),
                    proven_by: "the stuck gate test".into(),
                    state: None,
                },
            ],
            ..Plan::default()
        });
        let task = |role| ruled_task(role, &issue);
        let brief = task(Role::Arbiter);
        for line in [
            "It is issue 12 of ankh-morpork/watch in its tracker.",
            "The plan's checks:\n\
             - the gate shuts at dusk (shown by: the dusk test)\n\
             - a gate that sticks is tried again and then reported (shown by: the stuck gate \
             test)\n",
            "run temet-work issue watch#12, which prints the issue's text from its tracker.",
            WATCH_RULES,
        ] {
            assert!(brief.contains(line), "missing {line:?} in:\n{brief}");
        }
        assert!(
            !lamp_task(Role::Arbiter, &issue).contains(WATCH_RULES),
            "the rules are the project's"
        );
        let again = next_round(&issue, 2, &[], &[]);
        assert!(
            again.contains("run temet-work issue watch#12, which prints"),
            "{again}"
        );
        let shared = hold_to_the_issue(&id);
        for text in [&task(Role::Reviewer), &again, &brief] {
            assert!(text.contains(&shared), "{text}");
        }
        assert!(
            before_stop(&brief).ends_with(
                "Then run, with one line per disputed point, in its order: temet-work rule \
                 watch#12 \"1 upheld: <why>\" \"2 rejected: <why>\" ...\n\
                 With no point upheld it merges; the author fixes the upheld points only, and the \
                 change merges once CI passes, with no review after it."
            ),
            "{brief}"
        );
    }

    /// A synced issue of ankh-morpork/watch. Its text stays there, so its title
    /// carries the point a plan could depart from.
    fn lamp_issue() -> Issue {
        let id = IssueId::new("watch", "31");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "A lamp with no oil: refuse it, or list it under Problems".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        world.issues[&id].clone()
    }

    fn lamp_task(role: Role, issue: &Issue) -> String {
        write(
            role,
            issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace::default(),
            &[],
            &[],
        )
        .task
    }

    #[test]
    fn every_brief_says_to_record_choices_stop_when_told_and_how_to_reach_the_issues_agents() {
        the_refiner_author_and_reviewer_are_told_to_record_choices_and_carry_on();
        every_brief_says_to_stop_when_a_person_says_so_before_the_kept_rules();
        each_role_of_an_issue_is_told_how_to_reach_the_others_of_that_issue_only();
        a_reminder_names_the_step_command_and_how_to_reach_the_issues_agents();
    }

    fn the_refiner_author_and_reviewer_are_told_to_record_choices_and_carry_on() {
        let issue = lamp_issue();
        let mut reviewed = issue.clone();
        reviewed.stage = Stage::InReview { round: 1 };
        let mut ruling = issue.clone();
        ruling.stage = Stage::Arbitration { round: 3 };
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let investigator = investigate(&looking, Workplace::default(), &[]).task;
        for (role, brief) in [
            ("refiner", lamp_task(Role::Refiner, &issue)),
            ("author", lamp_task(Role::Author, &issue)),
            ("reviewer", lamp_task(Role::Reviewer, &reviewed)),
        ] {
            for said in [
                "When you choose between options a person might weigh differently, such as an \
                 approach, a dependency or a scope cut, record the choice; not every step is one.",
                "temet-work choose watch#31 --question \"<what you decided>\" --option \
                 \"<one option>\" --option \"<another>\" --took \"<the option you took, as \
                 written>\" --why \"<why>\" --cost low|medium|high\n",
                "Recording it does not stop you: carry on with your work at once.",
            ] {
                assert!(brief.contains(said), "{role}: {said}\n{brief}");
            }
        }
        for (role, brief) in [
            ("arbiter", lamp_task(Role::Arbiter, &ruling)),
            ("investigator", investigator),
        ] {
            assert!(!brief.contains("temet-work choose"), "{role}: {brief}");
            assert!(!brief.contains("record the choice"), "{role}: {brief}");
        }
    }

    /// `watch#12` with its arbiter due after `reviews`.
    fn gate_in_arbitration(reviews: Vec<crate::model::Review>) -> World {
        let id = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Shut the gate at dusk".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let issue = world.issues.get_mut(&id).expect("synced");
        let round = reviews.last().map_or(0, |r| r.round);
        issue.stage = Stage::Arbitration { round };
        issue.round = round;
        issue.reviews = reviews;
        world
    }

    /// A block of `round` whose `points` have had no reply.
    fn block_of(round: u8, points: Vec<String>) -> crate::model::Review {
        crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round,
            reviewer: None,
            approve: false,
            states: vec![crate::model::PointState::Open; points.len()],
            points,
            replies: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }
    }

    /// The arbiter's brief on `watch#12` and what `temet-work issue` prints of it.
    fn arbiters_brief_and_view(world: &World) -> (String, String) {
        let id = IssueId::new("watch", "12");
        let brief = lamp_task(Role::Arbiter, &world.issues[&id]);
        let unread = Err("not read here".into());
        let view = crate::text::issue(world, &id, &unread).expect("known");
        (brief, view)
    }

    /// Asserts that `text` holds each of `parts`, each after the one before.
    fn in_order<'a>(text: &str, parts: impl IntoIterator<Item = &'a str>) {
        let mut at = 0;
        for part in parts {
            let found = text[at..]
                .find(part)
                .unwrap_or_else(|| panic!("missing, or out of order: {part:.40}"));
            at += found + part.len();
        }
    }

    /// `n` texts of 2 KB each, no two alike, each starting with `what` and its
    /// number.
    fn two_kb(what: &str, n: usize) -> Vec<String> {
        (1..=n)
            .map(|i| {
                let head = format!("{what} {i}: ");
                format!("{head}{}", "x".repeat(2048 - head.len()))
            })
            .collect()
    }

    /// Ten blocks of six points of 2 KB, each but the last with a 2 KB reply to
    /// each point.
    fn ten_rounds() -> Vec<crate::model::Review> {
        (1..=10)
            .map(|round| {
                let mut r = block_of(round, two_kb(&format!("point of round {round}"), 6));
                if round < 10 {
                    r.replies = two_kb(&format!("reply of round {round}"), 6);
                }
                r
            })
            .collect()
    }

    /// A plan with a check for each of `done`.
    fn plan_of(done: Vec<String>) -> Plan {
        Plan {
            checks: done
                .into_iter()
                .map(|d| Check::new(d, "the gate test"))
                .collect(),
            ..Plan::default()
        }
    }

    /// What a brief or message cuts short of `watch#n` points to.
    fn pointer(n: u8) -> String {
        format!(" (cut here; temet-work issue watch#{n} prints it whole)")
    }

    /// The review rounds an arbiter's brief lists, and how many it lists.
    fn rounds_listed(brief: &str) -> (&str, usize) {
        let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
        let (rounds, _) = rounds
            .split_once("  The points of round")
            .expect("their end");
        let listed = rounds.lines().filter(|l| l.starts_with("  Round ")).count();
        (rounds, listed)
    }

    fn an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves() {
        let id = IssueId::new("watch", "12");
        let reviews = ten_rounds();
        let world = gate_in_arbitration(reviews.clone());
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(plan_of(vec!["the gate shuts at dusk".into()]));
        let alone = lamp_task(Role::Arbiter, &issue);
        assert!(alone.len() <= fit::LIMIT, "{} bytes", alone.len());
        let (rounds, many) = rounds_listed(&alone);
        assert!(rounds.len() > 49_152, "{} bytes", rounds.len());
        assert!(many > 2, "{many} rounds");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n  Round {}: blocked\n",
                10 - many,
                11 - many
            )),
            "{rounds:.300}"
        );
        let cut = |text: &str| format!("{}{}", &text[..fit::ITEM_CHARS], pointer(12));
        for text in reviews[10 - many..]
            .iter()
            .flat_map(|r| r.points.iter().chain(&r.replies))
        {
            assert!(alone.contains(&cut(text)), "missing {text:.40}");
        }
        assert!(!alone.contains(&reviews[9 - many].points[0][..40]));

        issue.plan = Some(plan_of(two_kb("check", 40)));
        let rules = two_kb("rule", 40);
        let crowded = write(
            Role::Arbiter,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(crowded.len() <= fit::LIMIT, "{} bytes", crowded.len());
        let (rounds, few) = rounds_listed(&crowded);
        assert!(few < many, "{few} of {many}");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n",
                10 - few
            )),
            "{rounds:.300}"
        );
        assert!(rounds.contains("  Round 10: blocked\n"), "{rounds:.300}");
        assert!(!crowded.contains("rules are left out"), "{crowded}");

        let mut two = gate_in_arbitration(reviews[8..].to_vec()).issues[&id].clone();
        two.plan = issue.plan.clone();
        let brief = write(
            Role::Arbiter,
            &two,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(
            brief.contains("  1 earlier round is left out here; temet-work issue watch#12 "),
            "{brief}"
        );

        let (_, view) = arbiters_brief_and_view(&world);
        assert!(view.len() > 131_072, "{} bytes", view.len());
        assert!(!view.contains("left out"), "{view:.200}");
        for r in &reviews {
            assert!(view.contains(&format!("Round {}: blocked", r.round)));
            in_order(&view, r.points.iter().map(String::as_str));
            in_order(&view, r.replies.iter().map(String::as_str));
        }
    }

    fn a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters() {
        let mut sizes = Vec::new();
        for pad in ["", "a", "ab"] {
            let mut points: Vec<String> = (0..100)
                .map(|n| format!("{n:03} {}", "€".repeat(682)))
                .collect();
            points[0].insert_str(0, pad);
            let world = gate_in_arbitration(vec![
                block_of(1, vec!["the hinge squeaks".into()]),
                block_of(2, points.clone()),
            ]);
            let (brief, view) = arbiters_brief_and_view(&world);

            assert!(
                (fit::LIMIT - 3..=fit::LIMIT).contains(&brief.len()),
                "{} bytes",
                brief.len()
            );
            sizes.push(brief.len());
            let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
            let (rounds, rest) = rounds
                .split_once(
                    "\n  The rest of round 2 is left out here; temet-work issue watch#12 prints it \
                     whole.\n",
                )
                .expect("the cut");
            let (count, round) = rounds.split_once('\n').expect("the count");
            assert!(
                count.starts_with("  1 earlier round is left out"),
                "{count}"
            );
            assert!(round.starts_with("  Round 2: blocked\n"), "{round:.80}");
            assert!(brief.contains(&points[0]));
            assert!(
                rest.starts_with("  The points of round 2 are the dispute"),
                "{rest}"
            );
            in_order(&view, points.iter().map(String::as_str));
        }
        assert!(
            sizes.iter().any(|&s| s < fit::LIMIT),
            "no cut fell inside a character: {sizes:?}"
        );
    }

    #[test]
    fn a_line_break_makes_no_numbered_line_and_a_long_item_is_cut_between_characters() {
        a_line_break_in_a_point_or_reply_makes_no_numbered_line_for_a_reviewer();
        a_line_break_in_a_check_or_a_fix_point_makes_no_numbered_line();
        an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer();
    }

    fn a_line_break_in_a_point_or_reply_makes_no_numbered_line_for_a_reviewer() {
        let mut issue = lamp_issue();
        issue.stage = Stage::InReview { round: 2 };
        issue.round = 2;
        let mut before = block_of(1, vec!["the hinge squeaks\r\n3. the lock sticks".into()]);
        before.replies = vec!["oiled it\n2. the bar is bent".into()];
        issue.reviews = vec![before];
        let told = "numbered as --open takes them:\n\
                    1. the hinge squeaks\n     3. the lock sticks\n   \
                    The author's reply: oiled it\n     2. the bar is bent\n";
        for text in [
            lamp_task(Role::Reviewer, &issue),
            next_round(&issue, 2, &[], &[]),
        ] {
            assert!(text.contains(told), "{text}");
            assert!(
                !text
                    .lines()
                    .any(|l| l.starts_with("2.") || l.starts_with("3.")),
                "{text}"
            );
        }
    }

    #[test]
    fn an_author_is_told_how_to_read_the_issue_and_to_reply_to_each_point() {
        an_author_fixing_a_review_round_is_told_to_reply_to_each_point();
        an_author_is_told_how_to_read_the_issue();
    }

    fn an_author_fixing_a_review_round_is_told_to_reply_to_each_point() {
        let reply = "--reply \"<reply to point 1>\" --reply \"<reply to point 2>\"";
        let points = vec!["light it at dusk".to_string(), "trim the wick".into()];
        let mut issue = lamp_issue();
        issue.stage = crate::model::Stage::Fixing { round: 1 };
        issue.fix = points.clone();
        let watch = [ProjectId::new("watch")];
        issue.pulls.insert(watch[0].clone(), "57".into());
        issue.reviews = vec![crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: points.clone(),
            replies: Vec::new(),
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }];
        let told = fixes(&issue, &watch, &points);
        assert!(
            told.starts_with(
                "temet-work: Review round 1 blocked watch#31. Fix each of its points:\n\
                 1. light it at dusk\n\
                 2. trim the wick\n\
                 Then push and run this, with one reply for each point, in this order, saying \
                 what you did about it or why you did not:\n"
            ),
            "{told}"
        );
        assert!(
            told.ends_with(&format!(
                "temet-work ready watch#31 {reply}\nA ready without one reply for each point is refused."
            )),
            "{told}"
        );
        let brief = lamp_task(Role::Author, &issue);
        for line in [
            "Your ready answers review round 1, so it takes one reply for each of that round's \
             points, in this order, saying what you did about it or why you did not:\n\
             1. light it at dusk\n2. trim the wick\n",
            &format!("run: temet-work ready watch#31 <pull request number> {reply}"),
        ] {
            assert!(brief.contains(line), "missing {line:?} in:\n{brief}");
        }
        let ruling = ["the wick must be trimmed by hand".to_string()];
        let told = fixes(&issue, &watch, &ruling);
        assert!(
            told.contains(
                "Fix these, from the review or the checks:\n\
                 - the wick must be trimmed by hand\n\
                 Then push and run this, with one reply for each point of review round 1, in this \
                 order, saying what you did about it or why you did not:\n\
                 1. light it at dusk\n2. trim the wick\n"
            ),
            "{told}"
        );
        issue.reviews[0].replies = vec!["lit".into(), "trimmed".into()];
        issue.fix_keeps_round = true;
        let brief = lamp_task(Role::Author, &issue);
        assert!(!brief.contains("--reply"), "{brief}");
        let told = fixes(&issue, &watch, &["CI check lint failed".into()]);
        assert_eq!(
            told,
            "temet-work: Fix these, from the review or the checks:\n- CI check lint failed\n\
             Then push and run: temet-work ready watch#31"
        );
    }

    fn an_author_is_told_how_to_read_the_issue() {
        let brief = lamp_task(Role::Author, &lamp_issue());
        assert!(
            brief.contains(
                "Read the issue's own text: run temet-work issue watch#31, which prints the \
                 issue's text from its tracker."
            ),
            "{brief}"
        );
    }

    /// The author's task on an issue of `held` folders and `pulls` pull requests,
    /// with one check in its plan: an issue being fixed when it has pull requests,
    /// else one being worked on.
    fn author_task(held: &[(&str, &str)], pulls: &[(&str, &str, &str, bool)]) -> String {
        let stage = if pulls.is_empty() {
            Stage::Working
        } else {
            Stage::Fixing { round: 1 }
        };
        author_task_in(stage, held, pulls)
    }

    /// [`author_task`] on an issue in `stage`, with a point to fix when that is
    /// `Fixing`.
    fn author_task_in(
        stage: Stage,
        held: &[(&str, &str)],
        pulls: &[(&str, &str, &str, bool)],
    ) -> String {
        let pulls: Vec<Pulled> = pulls
            .iter()
            .map(|(project, repo, number, merged)| Pulled {
                project: ProjectId::new(*project),
                repo: (*repo).into(),
                number: (*number).into(),
                merged: *merged,
                branch: None,
                closed: false,
                several: pulls.len() > 1,
            })
            .collect();
        author_task_of(stage, held, &pulls)
    }

    /// [`author_task_in`] with the pull requests given whole, branch and all.
    fn author_task_of(stage: Stage, held: &[(&str, &str)], pulls: &[Pulled]) -> String {
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![Check::new("a dry lamp is refused", "the dry lamp test")],
            ..Plan::default()
        });
        issue.stage = stage;
        if matches!(issue.stage, Stage::Fixing { .. }) {
            issue.fix = vec!["CI check tests failed".into()];
            issue.fix_keeps_round = true;
        }
        let held = held
            .iter()
            .map(|(project, repo)| Held {
                project: ProjectId::new(*project),
                repo: (*repo).into(),
                path: format!("/srv/{project}"),
            })
            .collect();
        write(
            Role::Author,
            &issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace {
                held,
                ..Workplace::default()
            },
            pulls,
            &[],
        )
        .task
    }

    /// `task`, a brief on watch#31 for `role`, without the parts saying how to
    /// work with the issue's other agents and how to record notes, which it
    /// must hold.
    fn without_how_to_note(task: String, role: Role) -> String {
        let id = IssueId::new("watch", "31");
        let mut task = task;
        for part in [
            working_together(&id, role),
            reading_thread(&id, role),
            recording_notes(&id, role),
        ] {
            let Some(Part::Whole(how)) = part.into_iter().next() else {
                panic!("{role:?} works with the others and records notes");
            };
            assert!(task.contains(&how), "{task}");
            task = task.replacen(&how, "", 1);
        }
        task
    }

    const TWO_HELD: [(&str, &str); 2] = [
        ("watch", "ankh-morpork/watch"),
        ("clacks", "ankh-morpork/clacks"),
    ];

    #[test]
    fn an_author_opens_a_pull_request_only_where_the_issue_has_none_and_is_told_each_branch() {
        the_first_authors_brief_asks_for_a_new_pull_request();
        a_new_author_is_given_the_issues_pull_request_and_told_not_to_open_another();
        a_new_author_is_given_every_pull_request_and_pushes_to_those_not_merged();
        a_new_author_opens_a_pull_request_only_where_the_issue_has_none();
        the_pull_requests_not_the_stage_decide_what_an_author_is_told_to_open();
        an_author_is_told_its_pull_requests_branch_and_how_to_check_it_out();
    }

    fn the_first_authors_brief_asks_for_a_new_pull_request() {
        assert_eq!(
            before_stop(&without_how_to_note(
                author_task(&TWO_HELD[..1], &[]),
                Role::Author
            )),
            "temet-work: Work on watch#31: A lamp with no oil: refuse it, or list it under Problems. It is issue \
             31 of ankh-morpork/watch in its tracker.\n\
             Read the issue's own text: run temet-work issue watch#31, which prints the issue's text \
             from its tracker.\n\
             This folder is yours until the change merges. Make a branch, change the code and open a \
             pull request.\n\
             When you choose between options a person might weigh differently, such as an approach, \
             a dependency or a scope cut, record the choice; not every step is one. Run:\n\
             temet-work choose watch#31 --question \"<what you decided>\" --option \"<one option>\" \
             --option \"<another>\" --took \"<the option you took, as written>\" --why \"<why>\" \
             --cost low|medium|high\n\
             The cost is what overturning it would cost: low when nothing done is thrown away, medium \
             when some work is done again, high when the loop cannot take back what it led to. Its \
             point is the issue's merge, after which overturning it costs more. A person may \
             overturn it later. Recording it does not stop you: carry on with your work at once.\n\
             The plan's checks, each to hold before you finish:\n\
             - a dry lamp is refused (shown by: the dry lamp test)\n\
             When the pull request is open and every check holds, run: temet-work ready watch#31 \
             <pull request number>"
        );
        assert_eq!(
            before_stop(&without_how_to_note(
                author_task(&TWO_HELD, &[]),
                Role::Author
            )),
            "temet-work: Work on watch#31: A lamp with no oil: refuse it, or list it under Problems. It is issue \
             31 of ankh-morpork/watch in its tracker.\n\
             Read the issue's own text: run temet-work issue watch#31, which prints the issue's text \
             from its tracker.\n\
             This folder is yours until the change merges. Make a branch, change the code and open a \
             pull request.\n\
             This change spans several repositories. You hold a folder in each; you start in the \
             first:\n\
             - watch (ankh-morpork/watch): /srv/watch\n\
             - clacks (ankh-morpork/clacks): /srv/clacks\n\
             Make the branch and open the pull requests yourself: use the same branch name in every \
             repository and open one pull request in each.\n\
             When you choose between options a person might weigh differently, such as an approach, \
             a dependency or a scope cut, record the choice; not every step is one. Run:\n\
             temet-work choose watch#31 --question \"<what you decided>\" --option \"<one option>\" \
             --option \"<another>\" --took \"<the option you took, as written>\" --why \"<why>\" \
             --cost low|medium|high\n\
             The cost is what overturning it would cost: low when nothing done is thrown away, medium \
             when some work is done again, high when the loop cannot take back what it led to. Its \
             point is the issue's merge, after which overturning it costs more. A person may \
             overturn it later. Recording it does not stop you: carry on with your work at once.\n\
             The plan's checks, each to hold before you finish:\n\
             - a dry lamp is refused (shown by: the dry lamp test)\n\
             When the pull request is open and every check holds, run: temet-work ready watch#31 \
             watch=<pull request number> clacks=<pull request number>"
        );
    }

    fn a_new_author_is_given_the_issues_pull_request_and_told_not_to_open_another() {
        for held in [&TWO_HELD[..0], &TWO_HELD[..1]] {
            let task = author_task(held, &[("watch", "ankh-morpork/watch", "57", false)]);
            assert!(
                task.contains(
                    "The issue already has a pull request:\n\
                     - watch (ankh-morpork/watch): pull request 57\n\
                     Push your fixes to that pull request's branch. Do not open another pull request.\n\
                     Earlier work on it came back with these to fix first:\n\
                     - CI check tests failed\n"
                ),
                "{task}"
            );
            assert!(!task.contains("open a pull request"), "{task}");
            assert!(!task.contains("<pull request number>"), "{task}");
            assert!(
                before_stop(&task).ends_with(
                    "When your fixes are pushed and every check holds, run: temet-work ready watch#31"
                ),
                "{task}"
            );
        }
    }

    fn a_new_author_is_given_every_pull_request_and_pushes_to_those_not_merged() {
        let task = author_task(
            &TWO_HELD,
            &[
                ("watch", "ankh-morpork/watch", "57", true),
                ("clacks", "ankh-morpork/clacks", "12", false),
            ],
        );
        assert!(
            task.contains(
                "The issue already has pull requests:\n\
                 - watch (ankh-morpork/watch): pull request 57 (merged already)\n\
                 - clacks (ankh-morpork/clacks): pull request 12\n\
                 Push your fixes to the branch of each one not marked (merged already). Do not open \
                 another pull request.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open one pull request in each"), "{task}");
        assert!(!task.contains("open a pull request"), "{task}");
        assert!(!task.contains("<pull request number>"), "{task}");
        assert!(
            before_stop(&task).ends_with("run: temet-work ready watch#31"),
            "{task}"
        );

        let task = author_task(
            &TWO_HELD,
            &[
                ("watch", "ankh-morpork/watch", "57", false),
                ("clacks", "ankh-morpork/clacks", "12", false),
            ],
        );
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57\n\
                 - clacks (ankh-morpork/clacks): pull request 12\n\
                 Push your fixes to each pull request's branch. Do not open another pull request.\n"
            ),
            "{task}"
        );
    }

    fn a_new_author_opens_a_pull_request_only_where_the_issue_has_none() {
        let task = author_task(&TWO_HELD, &[("watch", "ankh-morpork/watch", "57", false)]);
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57\n\
                 Push your fixes to that pull request's branch. Do not open another pull request in a \
                 repository that has one, merged or not.\n\
                 Open a pull request only where the issue has none yet: clacks \
                 (ankh-morpork/clacks). Use the same branch name there as in the other \
                 repositories.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open one pull request in each"), "{task}");
        assert!(
            before_stop(&task)
                .ends_with("run: temet-work ready watch#31 clacks=<pull request number>"),
            "{task}"
        );

        let task = author_task(&TWO_HELD, &[("watch", "ankh-morpork/watch", "57", true)]);
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57 (merged already)\n\
                 Push your fixes to the branch of each one not marked (merged already). Do not open \
                 another pull request in a repository that has one, merged or not.\n"
            ),
            "{task}"
        );
    }

    fn the_pull_requests_not_the_stage_decide_what_an_author_is_told_to_open() {
        let pulls = [("watch", "ankh-morpork/watch", "57", false)];
        let task = author_task_in(Stage::Working, &TWO_HELD[..1], &pulls);
        assert!(
            task.contains(
                "The issue already has a pull request:\n\
                 - watch (ankh-morpork/watch): pull request 57\n\
                 Push your fixes to that pull request's branch. Do not open another pull request.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open a pull request"), "{task}");
        assert!(
            before_stop(&task).ends_with("run: temet-work ready watch#31"),
            "{task}"
        );

        for held in [&TWO_HELD[..1], &TWO_HELD[..]] {
            let first = author_task_in(Stage::Working, held, &[]);
            assert_eq!(
                author_task_in(Stage::Fixing { round: 1 }, held, &[]),
                first.replace(
                    "When you choose between options",
                    "Earlier work on it came back with these to fix first:\n\
                     - CI check tests failed\n\
                     When you choose between options"
                )
            );
        }
    }

    /// Pull request `number` in `project` of the `TWO_HELD` repositories, open,
    /// on `branch` when one is given.
    fn pulled(project: &str, number: &str, branch: Option<&str>) -> Pulled {
        Pulled {
            project: ProjectId::new(project),
            repo: format!("ankh-morpork/{project}"),
            number: number.into(),
            merged: false,
            branch: branch.map(Into::into),
            closed: false,
            several: false,
        }
    }

    fn an_author_is_told_its_pull_requests_branch_and_how_to_check_it_out() {
        let night = Some("watch-12-night-shift");
        let fixing = Stage::Fixing { round: 1 };
        for held in [&TWO_HELD[..0], &TWO_HELD[..1]] {
            let task = author_task_of(fixing, held, &[pulled("watch", "57", night)]);
            assert!(
                task.contains(
                    "The issue already has a pull request:\n\
                     - watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift\n\
                     Check out its branch first: git fetch, then git switch watch-12-night-shift. \
                     Push your fixes to that pull request's branch. Do not open another pull \
                     request.\n"
                ),
                "{task}"
            );
            let at = |s: &str| task.find(s).unwrap_or_else(|| panic!("no {s:?} in {task}"));
            assert!(at("git fetch") < at("git switch watch-12-night-shift"));
            assert!(at("git switch watch-12-night-shift") < at("Push your fixes"));
            assert!(
                before_stop(&task).ends_with("run: temet-work ready watch#31"),
                "{task}"
            );
        }

        let task = author_task_of(
            fixing,
            &TWO_HELD,
            &[
                pulled("watch", "57", night),
                pulled("clacks", "12", Some("watch-12-semaphore")),
            ],
        );
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift\n\
                 - clacks (ankh-morpork/clacks): pull request 12, branch watch-12-semaphore\n\
                 Check out each branch first: in the folder of watch, git fetch, then git switch \
                 watch-12-night-shift; in the folder of clacks, git fetch, then git switch \
                 watch-12-semaphore. Push your fixes to each pull request's branch."
            ),
            "{task}"
        );

        let closed = Pulled {
            closed: true,
            ..pulled("watch", "57", night)
        };
        let task = author_task_of(fixing, &TWO_HELD[..1], std::slice::from_ref(&closed));
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift (closed \
                 without merging)\n\
                 Pull request 57 was closed without merging: reopen it if its branch still exists, \
                 or open a new pull request. If its branch still exists, a new one can start from \
                 it: git fetch, then git switch watch-12-night-shift.\n"
            ),
            "{task}"
        );
        for not in [
            "Push your fixes",
            "Do not open another pull request",
            "Check out its",
        ] {
            assert!(!task.contains(not), "{not:?} in {task}");
        }
        assert!(
            before_stop(&task).ends_with(
                "When the pull request is open and every check holds, run: temet-work ready \
                 watch#31 <pull request number>"
            ),
            "{task}"
        );

        for pulls in [
            vec![pulled("watch", "57", None)],
            vec![Pulled {
                branch: None,
                ..closed
            }],
        ] {
            let task = author_task_of(fixing, &TWO_HELD[..1], &pulls);
            for not in [
                ", branch",
                "branch ,",
                "git switch",
                "branch,",
                "start from",
            ] {
                assert!(!task.contains(not), "{not:?} in {task}");
            }
            assert!(
                task.contains("- watch (ankh-morpork/watch): pull request 57"),
                "{task}"
            );
            let reopen = "Pull request 57 was closed without merging: reopen it if its branch \
                          still exists, or open a new pull request.\n";
            assert_eq!(task.contains(reopen), pulls[0].closed, "{task}");
        }
    }

    fn each_role_of_an_issue_is_told_how_to_reach_the_others_of_that_issue_only() {
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let task = write(
                role,
                &lamp_issue(),
                None,
                &[],
                Workplace::default(),
                &[],
                &[],
            )
            .task;
            for said in [
                format!("You are the {} of watch#31.", role.name()),
                "Agents of other issues and the project's other sessions are not part of it."
                    .to_string(),
                "temet-work tell watch#31 ".to_string(),
                "temet-work ask watch#31 ROLE -".to_string(),
                "temet-work answer watch#31 N -".to_string(),
            ] {
                assert!(task.contains(&said), "{role:?} is told {said:?}:\n{task}");
            }
            assert!(
                !task.contains(&format!("{}|", role.name()))
                    && !task.contains(&format!("|{} ", role.name())),
                "{role:?} is not offered itself"
            );
        }
    }

    /// watch#31 in review round 1, its pull request 57 at `head`.
    fn lamp_in_review(head: &str) -> Issue {
        let mut issue = lamp_issue();
        issue.stage = Stage::InReview { round: 1 };
        issue.round = 1;
        issue.pulls.insert(ProjectId::new("watch"), "57".into());
        issue.heads.insert(ProjectId::new("watch"), head.into());
        issue
    }

    /// The text that tells an author in review how it answers a point.
    const PUSH_NOW: &str = "When a reviewer's point shows the work must change, change it now: \
        commit and push to the pull request, then tell the reviewer what changed, by point \
        (temet-work tell watch#31 reviewer -). Do not run temet-work ready: the issue is already \
        in review, and its reviewer judges the commit once you push it.";

    #[test]
    fn an_author_working_while_its_issue_is_in_review_pushes_and_runs_no_ready() {
        an_author_told_or_resumed_while_its_issue_is_in_review_pushes_and_runs_no_ready();
        an_author_fixing_ci_on_a_commit_pushed_in_review_pushes_again_and_runs_no_ready();
    }

    fn an_author_told_or_resumed_while_its_issue_is_in_review_pushes_and_runs_no_ready() {
        let issue = lamp_in_review("c0ffee");
        let point = crate::model::Message {
            n: 1,
            issue: issue.id.clone(),
            from: crate::ids::AgentId::new("reviewer-1"),
            from_role: Role::Reviewer,
            to: Role::Author,
            text: "The rota skips Sam Vimes on Hogswatch night; take him from the list".into(),
            at: 0,
            heard_by: None,
            change: None,
            not_heard: None,
            peer: None,
        };
        let resumed = called(Role::Author, &issue, &[&point]);
        assert!(resumed.contains(PUSH_NOW), "{resumed}");
        assert!(resumed.contains(&told(&point)), "{resumed}");
        assert!(!resumed.contains("needs nothing more of you"), "{resumed}");
        let typed = told_on(&issue, &point);
        assert!(
            typed.starts_with(&marked(told(&point))) && typed.contains(PUSH_NOW),
            "{typed}"
        );
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        assert!(!told_on(&fixing, &point).contains(PUSH_NOW));
        assert!(!called(Role::Author, &fixing, &[&point]).contains(PUSH_NOW));
        let to_reviewer = crate::model::Message {
            to: Role::Reviewer,
            from_role: Role::Author,
            ..point
        };
        assert_eq!(told_on(&issue, &to_reviewer), marked(told(&to_reviewer)));
    }

    fn an_author_fixing_ci_on_a_commit_pushed_in_review_pushes_again_and_runs_no_ready() {
        let mut issue = lamp_in_review("deadbeef");
        issue.checks_ok = Some(false);
        issue.fix = vec!["CI check rust failed".into()];
        let repos = [ProjectId::new("watch")];
        let text = fixes(&issue, &repos, &issue.fix);
        for said in [
            "CI failed on the commit pushed to watch#31 during its review. Fix these now, in \
             this review:\n",
            "- CI check rust failed",
            "Then commit and push to the pull request, and tell the reviewer what changed: \
             temet-work tell watch#31 reviewer -",
            "Do not run temet-work ready: watch#31 is already in review",
        ] {
            assert!(text.contains(said), "{said:?} in:\n{text}");
        }
        assert!(!text.contains("run: temet-work ready"), "{text}");
        let task = write(
            Role::Author,
            &issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace::default(),
            &[],
            &[],
        )
        .task;
        assert!(
            task.contains("CI failed on the commit pushed to it during the review")
                && task.contains("Do not run temet-work ready: watch#31 is already in review")
                && !task.contains("run: temet-work ready"),
            "{task}"
        );
        issue.stage = Stage::Fixing { round: 1 };
        let text = fixes(&issue, &repos, &issue.fix);
        assert!(
            text.contains("Then push and run: temet-work ready watch#31"),
            "{text}"
        );
    }

    fn a_reviewer_told_of_a_commit_pushed_in_review_judges_what_changed_since_its_head() {
        let mut issue = lamp_in_review("feedface0123456789abcdef");
        issue
            .revised_from
            .insert(ProjectId::new("watch"), "c0ffee0123456789abcdef".into());
        let text = review_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty);
        assert!(
            text.starts_with(
                "temet-work: The author pushed feedface0123 during this review: judge what \
                 changed since c0ffee012345, then give your verdict. watch#31 is still in \
                 review round 1.\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("temet-work review watch#31 approve"),
            "{text}"
        );
        assert!(!text.contains("this is review round"), "{text}");
        let running = "The checks may still be running: read the change against the plan and its \
            done-when lines now and do not wait for them. The merge waits for them, and \
            temet-work ci watch#31 shows their state.\n";
        for heard in [
            &text,
            &next_round(&issue, 1, &[], &[]),
            &lamp_task(Role::Reviewer, &issue),
        ] {
            assert_eq!(heard.matches(running).count(), 1, "{heard}");
            assert!(!heard.contains("checks passed"), "{heard}");
        }
        issue.revised_from.clear();
        assert_eq!(
            review_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty),
            next_round_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty)
        );
    }

    fn a_reminder_names_the_step_command_and_how_to_reach_the_issues_agents() {
        let id = lamp_issue().id;
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let text = nudge(role, &id);
            assert!(
                text.starts_with("temet-work: watch#31 is still waiting on you"),
                "{text}"
            );
            assert!(
                text.contains("First answer any message another agent of this issue sent you. ")
                    && text.contains("temet-work ask watch#31 ROLE -")
                    && text.ends_with("For a message, use temet-work tell watch#31 ROLE -."),
                "{text}"
            );
            assert_eq!(
                text.contains("temet-work arbitrate watch#31 -"),
                role != Role::Arbiter,
                "{text}"
            );
        }
        let mut issue = lamp_issue();
        issue.stage = Stage::Working;
        issue.questions.push(crate::model::Question {
            n: 2,
            from: AgentId::new("author-4"),
            from_role: Role::Author,
            text: "May schema/ join my folders?".into(),
            options: vec!["widen to schema/".into()],
            stall: false,
            moved: 0,
            ruled: None,
        });
        let brief = lamp_task(Role::Arbiter, &issue);
        for line in [
            "Question 2 from the author author-4, which asked:\nMay schema/ join my folders?\n  option 1: widen to schema/",
            "temet-work rule watch#31 --question N - <<'RULING'",
        ] {
            assert!(brief.contains(line), "{line} is not in {brief}");
        }
        assert!(!brief.contains("is disputed"), "{brief}");
        issue.questions[0].ruled = Some(crate::ids::DecisionId(9));
        assert!(!lamp_task(Role::Arbiter, &issue).contains("Question 2"));
    }

    fn a_refiner_is_told_the_projects_plan_stage_text() {
        let brief = ruled_task(Role::Refiner, &lamp_issue());
        assert!(
            brief.contains(
                "A lamp with no oil: refuse it, or list it under Problems. It is issue 31 of \
                 ankh-morpork/watch in its tracker."
            ),
            "{brief}"
        );
        assert!(
            brief.contains(&format!(
                "{WATCH_RULES}Split a plan whose change would pass about 800 lines"
            )),
            "{brief}"
        );
        assert!(!lamp_task(Role::Refiner, &lamp_issue()).contains(WATCH_RULES));
    }

    /// The sentences of `text` that tell its reader to read something.
    fn reading(text: &str) -> Vec<&str> {
        text.split('\n')
            .flat_map(|line| line.split_inclusive(". "))
            .map(str::trim)
            .filter(|s| {
                s.split(|c: char| !c.is_alphabetic())
                    .any(|word| word.eq_ignore_ascii_case("read"))
            })
            .collect()
    }

    fn a_refiner_reads_the_default_branch_not_the_files_in_its_folder() {
        let code = "Read the code it touches at the head of the repository's default branch with \
                    temet-work show and temet-work search, not as the files in this folder stand.";
        let each = " Do this for each of the area's repositories the change may touch, naming it \
                    as PROJECT.";
        let area = [ProjectId::new("ui"), ProjectId::new("docs")];
        for repos in [&area[..0], &area[..]] {
            for shared in [false, true] {
                let place = Workplace {
                    shared,
                    ..Workplace::default()
                };
                let task = write(Role::Refiner, &lamp_issue(), None, repos, place, &[], &[]).task;
                let project = format!(" PROJECT is {}.", lamp_issue().id.project);
                let each = if repos.is_empty() {
                    project.as_str()
                } else {
                    each
                };
                let told = format!("Read the issue. {code}{each} Change no file here.\n");
                assert!(task.contains(&told), "shared {shared}:\n{task}");
                let task_without_notes = without_how_to_note(task.clone(), Role::Refiner);
                let mut rest = reading(&task_without_notes);
                rest.retain(|s| !told.contains(s) && !LEAVE_THE_FOLDER.contains(s));
                assert_eq!(rest, Vec::<&str>::new(), "{task}");
                assert!(!task.contains("touches in this folder"), "{task}");
            }
        }
    }

    fn a_reader_in_a_checkout_its_projects_readers_share_reads_the_files_there() {
        let here = ReadersFolder::Checkout(lamp_issue().id.project.clone());
        let place = |reads: &ReadersFolder| Workplace {
            reads: reads.clone(),
            ..Workplace::default()
        };
        let code = format!(
            "Read the issue. Read the code it touches in this folder, which holds a recent head of \
             {}'s default branch.",
            lamp_issue().id.project
        );
        let each = " Read the area's other repositories it may touch with temet-work show and \
                    temet-work search, naming each as PROJECT.";
        let area = [ProjectId::new("ui"), ProjectId::new("docs")];
        for repos in [&area[..0], &area[..]] {
            let task = write(
                Role::Refiner,
                &lamp_issue(),
                None,
                repos,
                place(&here),
                &[],
                &[],
            )
            .task;
            let each = if repos.is_empty() { "" } else { each };
            assert!(
                task.contains(&format!("{code}{each} Change no file here.\n")),
                "{task}"
            );
            assert!(
                !task.contains("not as the files in this folder stand"),
                "{task}"
            );
        }
        let next =
            |reads: &ReadersFolder| next_round_hearing(&lamp_issue(), 2, &[], &[], &[], reads);
        for (reads, told, not) in [
            (&here, LEAVE_THE_CHECKOUT, LEAVE_THE_FOLDER),
            (&ReadersFolder::Empty, LEAVE_THE_FOLDER, LEAVE_THE_CHECKOUT),
        ] {
            for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
                let task = write(role, &lamp_issue(), None, &[], place(reads), &[], &[]).task;
                assert!(task.contains(told), "{role:?}: {task}");
                assert!(!task.contains(not), "{role:?}: {task}");
            }
            assert!(next(reads).contains(told));
            assert!(!next(reads).contains(not));
        }
        assert!(
            LEAVE_THE_CHECKOUT.starts_with(
                "This folder is a checkout of a recent head of the project's default branch, \
                 shared with the project's other readers."
            ) && LEAVE_THE_CHECKOUT.contains("Build nothing and run no tests")
                && LEAVE_THE_CHECKOUT.contains("at the latest head of the default branch")
                && !LEAVE_THE_CHECKOUT.contains("git fetch")
        );
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let ankh = ReadersFolder::Checkout(ProjectId::new("ankh"));
        for shared in [false, true] {
            let task = investigate(
                &looking,
                Workplace {
                    shared,
                    ..place(&ankh)
                },
                &[],
            )
            .task;
            assert!(task.contains(&investigator_reads_here(&ProjectId::new("ankh"))));
            assert!(
                task.contains(
                    "This folder is a checkout of a recent head of ankh's default branch"
                ),
                "{task}"
            );
            assert!(!task.contains(INVESTIGATOR_READS), "{task}");
            assert!(!task.contains("Another issue's author"), "{task}");
        }
        let task = investigate(&looking, place(&ReadersFolder::Empty), &[]).task;
        assert!(task.contains(INVESTIGATOR_READS), "{task}");
    }

    #[test]
    fn an_investigator_reads_through_temet_work_its_projects_and_milestone_and_no_merged_pull_requests()
     {
        an_investigator_reads_through_temet_work_not_a_checkout();
        the_investigator_brief_names_projects_and_milestone();
        an_investigator_reads_no_merged_pull_requests_for_defects();
    }

    fn an_investigator_reads_through_temet_work_not_a_checkout() {
        let docs_and_code = "Read each repository's docs and code at the head of its default \
                             branch with temet-work show and temet-work search, not as the files \
                             in a checkout stand: temet-work show PROJECT PATH prints a file, or a \
                             folder's entries, and temet-work search PROJECT PATTERN prints each \
                             line that matches PATTERN (a regular expression, as grep -E takes it) \
                             as path:line:text. There PROJECT is a project above or one of an \
                             area's repositories. Make no checkout or clone of any repository, \
                             build nothing and run no tests.";
        for held in [false, true] {
            let mut world = investigating();
            world.apply(&crate::flow::tests::format_file(
                "ankh",
                "issue_sections=['Why','Check']",
            ));
            world.apply(&Event::FolderAdded {
                folder: FolderId::new("f2"),
                project: ProjectId::new("ui"),
                machine: MachineId::new("morpork"),
                path: "/srv/ui/1".into(),
                kind: Default::default(),
            });
            if held {
                let issue = IssueId::new("ankh", "1");
                world.apply(&Event::IssueSynced {
                    labels: None,
                    issue: issue.clone(),
                    title: "Mend the clock".into(),
                    milestone: Some(MilestoneId::new("First")),
                    depends_on: vec![],
                    order: 1,
                    from_outside: false,
                    closed: false,
                });
                world.apply(&Event::PlanWritten {
                    issue,
                    plan: Plan::default(),
                });
            }
            let folder = &world.folders[&FolderId::new("f1")];
            assert_eq!(folder.holder.is_some(), held);
            world.readers = Some(PathBuf::from("/var/lib/temet-work/readers"));
            let launch = world
                .launch_investigator(&GroupId::new("watch"))
                .expect("launch");
            assert_eq!(
                launch.brief.folder,
                Some(PathBuf::from("/var/lib/temet-work/readers/ankh"))
            );
            let task = launch.brief.task;
            for line in [
                "For ankh, include these headings in the issue body: ## Why, ## Check.",
                "- ankh: city/ankh in its tracker\n",
                "- guild: GLD in its tracker, for the area's repositories ui\n",
            ] {
                assert!(
                    task.contains(line),
                    "held {held}: missing {line:?} in:\n{task}"
                );
            }
            for gone in [
                "/srv/",
                "checkout to fetch in",
                "separate checkout",
                "git show",
                "fetch,",
            ] {
                assert!(!task.contains(gone), "held {held}: {gone:?} in:\n{task}");
            }
            assert!(
                task.contains(&format!(
                    "{docs_and_code}\nRead, in this order:\n1. Each project's docs at that head, "
                )),
                "held {held}:\n{task}"
            );
            let mut rest = reading(&task);
            rest.retain(|s| !docs_and_code.contains(s));
            assert_eq!(rest, ["Read, in this order:"], "held {held}:\n{task}");
        }
    }

    /// A world where the group watch, over ankh and the area guild (whose tracker
    /// holds its repositories' issues), investigates.
    fn investigating() -> World {
        let mut events = vec![
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::ProjectAdded {
                project: ProjectId::new("ui"),
                tracker: String::new(),
                name: String::new(),
                code_host: Some("fake".into()),
                repo: Some("guild/ui".into()),
            },
            Event::AreaDefined {
                area: ProjectId::new("guild"),
                name: "Thieves' Guild".into(),
                projects: vec![ProjectId::new("ui")],
                tracker: "fake".into(),
                tracker_name: "GLD".into(),
            },
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new("morpork"),
                path: "/srv/ankh/1".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![ProjectId::new("guild")],
                milestones: vec![MilestoneId::new("First"), MilestoneId::new("Second")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
        ];
        events.push(Event::InvestigationStarted {
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            at_ms: 1_795_784_700_000,
        });
        World::replay(&events).0
    }

    fn task(w: &World) -> String {
        w.launch_investigator(&GroupId::new("watch"))
            .expect("launch")
            .brief
            .task
    }

    fn the_investigator_brief_names_projects_and_milestone() {
        let t = task(&investigating());
        for line in [
            "Investigate for group Night watch (watch): its work queue is short.",
            "It takes issues from:\n\
             - ankh: city/ankh in its tracker\n\
             - guild: GLD in its tracker, for the area's repositories ui\n",
            "Each issue you file goes in milestone Second, the last the group takes; to file one \
             in another the group takes, add --milestone M. The group takes, first to last: First, \
             Second.",
            "1. Each project's docs at that head, for work they plan that is not built yet.",
            "2. The open issues of each project, so you know what is covered already.",
            "Then file one issue for each planned item no open issue covers:\ntemet-work file \
             PROJECT \"<title>\" - <<'BODY'\n",
            "file the waiting one with --depends-on and the id the reply named",
            "Never file an issue an open one already covers. Change no file.",
        ] {
            assert!(t.contains(line), "missing {line:?} in:\n{t}");
        }
        assert!(
            before_stop(&t).ends_with(
                "When you have filed every issue you found, run: temet-work investigated watch"
            ),
            "{t}"
        );
        let defects = "File no issue for a defect in merged work: review fixes what it finds in \
                       the pull request itself.";
        assert!(!t.contains(defects), "{t}");
        let mut w = investigating();
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "5eed1e55b0a710".into(),
            text: Some("[briefs]\ninvestigator = \".temet-work/briefs/investigator.md\"\n".into()),
            briefs: [(
                ".temet-work/briefs/investigator.md".to_string(),
                format!("{defects}\n"),
            )]
            .into(),
        });
        let t = task(&w);
        assert!(
            t.contains(&format!("ankh's own instructions:\n{defects}\n\n")),
            "{t}"
        );
        assert!(
            before_stop(&t).ends_with(
                "When you have filed every issue you found, run: temet-work investigated watch"
            ),
            "{t}"
        );
    }

    fn an_investigator_reads_no_merged_pull_requests_for_defects() {
        let t = task(&investigating());
        assert!(!t.contains("3. "), "{t}");
        assert!(!t.contains("pull requests merged"), "{t}");
        assert!(!t.contains("one for each defect"), "{t}");
    }

    /// What `temet-work status` names on the line counting the rules a brief
    /// leaves out.
    const RULES_LEFT_OUT: &str = "earlier rules are left out here; temet-work status lists every \
                                  kept rule whole, under Rules.\n";

    #[test]
    fn no_brief_is_over_the_limit_and_long_parts_keep_their_numbers_and_the_plans_checks() {
        no_brief_is_over_the_limit_whatever_the_size_of_its_parts();
        a_block_of_80_long_points_keeps_all_80_numbers_in_four_texts_under_the_limit();
        ten_rounds_forty_checks_and_forty_rules_keep_three_briefs_under_128_kib();
        a_projects_rules_near_the_limit_are_cut_and_the_plans_checks_stay_whole();
        every_text_temet_work_types_or_passes_as_a_task_starts_with_the_marker();
    }

    fn every_text_temet_work_types_or_passes_as_a_task_starts_with_the_marker() {
        let issue = lamp_issue();
        let id = issue.id.clone();
        let from = crate::ids::AgentId::new("reviewer-1");
        let message = |to, text: &str| crate::model::Message {
            n: 1,
            issue: id.clone(),
            from: from.clone(),
            from_role: Role::Reviewer,
            to,
            text: text.into(),
            at: 0,
            heard_by: None,
            change: None,
            not_heard: None,
            peer: None,
        };
        let mut in_review = issue.clone();
        in_review.stage = Stage::InReview { round: 1 };
        let point = message(Role::Author, "The rota skips Sam Vimes");
        let mut texts = vec![
            moved(
                "A person moved you.",
                Role::Reviewer,
                &issue,
                None,
                &[],
                &ReadersFolder::Empty,
                &[],
                &Rules {
                    own: &[],
                    kept: &[],
                    heard: &[],
                },
            ),
            investigation_nudge(&GroupId::new("watch")),
            called(Role::Author, &in_review, &[&point]),
            called(Role::Reviewer, &issue, &[&point]),
            told_on(&in_review, &point),
            told_on(&issue, &message(Role::Reviewer, "done")),
            task(&investigating()),
            fixes(&issue, &[ProjectId::new("watch")], &["light it".into()]),
            next_round(&in_review, 2, &[], &[]),
            review_hearing(&in_review, 2, &[], &[], &[], &ReadersFolder::Empty),
        ];
        let mut revised = lamp_in_review("feedface0123456789abcdef");
        revised
            .revised_from
            .insert(ProjectId::new("watch"), "c0ffee0123456789abcdef".into());
        texts.push(review_hearing(
            &revised,
            1,
            &[],
            &[],
            &[],
            &ReadersFolder::Empty,
        ));
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        fixing.reviews = vec![block_of(1, vec!["light it".into()])];
        texts.push(fixes(
            &fixing,
            &[ProjectId::new("watch")],
            &["light it".into()],
        ));
        let from_agent = crate::ids::AgentId::new("author-1");
        for role in [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
            Role::Analyst,
        ] {
            texts.push(write(role, &issue, None, &[], Workplace::default(), &[], &[]).task);
            texts.push(nudge(role, &id));
            texts.push(nudge_before_stop(role, &id, true));
            texts.push(nudge_before_stop(role, &id, false));
            texts.push(resume_message(role, &id, &from_agent));
            texts.push(resume_after_end(role, &id, &from_agent));
        }
        for text in texts {
            assert!(text.starts_with("temet-work: "), "{text}");
            assert_eq!(text.matches(MARKER).count(), 1, "{text}");
            assert!(text.len() <= fit::LIMIT, "{} bytes", text.len());
        }
    }

    fn no_brief_is_over_the_limit_whatever_the_size_of_its_parts() {
        let long = |what: &str| -> Vec<String> {
            (1..=200)
                .map(|i| format!("{what} {i}: {}", "x".repeat(fit::ITEM_CHARS)))
                .collect()
        };
        let rules = long("rule");
        let points = long("point");
        let mut answered = block_of(1, points.clone());
        answered.replies = long("reply");
        let pulls: Vec<Pulled> = (1..=20)
            .map(|n| Pulled {
                branch: Some(format!("watch-31-lamp-{n}")),
                ..pulled(&format!("watch-{n}"), &n.to_string(), None)
            })
            .collect();
        let held: Vec<Held> = pulls
            .iter()
            .map(|p| Held {
                project: p.project.clone(),
                repo: p.repo.clone(),
                path: format!("/srv/{}", p.project),
            })
            .collect();
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(long("check")));
        let brief = |role, issue: &Issue| {
            let place = Workplace {
                held: held.clone(),
                ..Workplace::default()
            };
            write(role, issue, None, &[], place, &pulls, &rules).task
        };
        let mut new = issue.clone();
        new.plan = None;
        let refiner = brief(Role::Refiner, &new);
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        fixing.reviews = vec![block_of(1, points.clone())];
        fixing.fix.clone_from(&points);
        let author = brief(Role::Author, &fixing);
        let mut reviewed = issue.clone();
        reviewed.stage = Stage::InReview { round: 2 };
        reviewed.reviews = vec![answered.clone()];
        let reviewer = brief(Role::Reviewer, &reviewed);
        issue.stage = Stage::Arbitration { round: 2 };
        issue.reviews = vec![answered, block_of(2, points)];
        let arbiter = brief(Role::Arbiter, &issue);
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let investigator = investigate(&looking, Workplace::default(), &rules).task;

        for (role, text, command) in [
            (
                "refiner",
                &refiner,
                "\ntemet-work plan watch#31 - <<'PLAN'\n".to_string(),
            ),
            (
                "author",
                &author,
                format!("run: temet-work ready watch#31 {}", reply_flags(200)),
            ),
            (
                "reviewer",
                &reviewer,
                how_to_judge(&reviewed, 2, "<what to fix>", false),
            ),
            (
                "arbiter",
                &arbiter,
                "Then run, with one line per disputed point, in its order: temet-work rule \
                 watch#31 \"1 upheld: <why>\" \"2 rejected: <why>\" ..."
                    .into(),
            ),
            (
                "investigator",
                &investigator,
                "run: temet-work investigated watch".into(),
            ),
        ] {
            assert!(text.len() <= fit::LIMIT, "{role}: {} bytes", text.len());
            assert!(text.contains(&command), "{role}: no {command:.80}");
            assert!(text.contains(RULES_LEFT_OUT), "{role}");
        }
        for text in [&refiner, &investigator] {
            assert!(text.contains(&rules[199][..40]));
            assert!(!text.contains(&rules[100][..40]));
        }
        for (role, text) in [
            ("author", &author),
            ("reviewer", &reviewer),
            ("arbiter", &arbiter),
        ] {
            assert!(
                text.contains("left out here; temet-work issue watch#31 lists every"),
                "{role}"
            );
        }

        for count in [3_000, 4_500] {
            let short: Vec<String> = (1..=count).map(|n| format!("p{n}")).collect();
            let mut issue = lamp_issue();
            issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
            issue.stage = Stage::Fixing { round: 1 };
            issue.reviews = vec![block_of(1, short.clone())];
            issue.fix.clone_from(&short);
            let form = format!(
                "--reply \"<reply to point 1>\" ... --reply \"<reply to point {count}>\" (one \
                 --reply for each of the {count} points, in their order)"
            );
            let author = lamp_task(Role::Author, &issue);
            let fixed = fixes(&issue, &[ProjectId::new("watch")], &short);
            for (name, text) in [("author", &author), ("fixes", &fixed)] {
                assert!(
                    text.len() <= fit::LIMIT,
                    "{count} {name}: {} bytes",
                    text.len()
                );
                assert!(text.contains(&form), "{count} {name}");
            }
        }
        assert_eq!(
            reply_flags(MOST_POINTS).matches("--reply").count(),
            MOST_POINTS
        );
    }

    fn an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer() {
        let long = |what: &str| {
            let mut text = format!("{what}: ");
            while text.len() < 2048 {
                text.push_str("Ankh-Morpork ✓");
            }
            text
        };
        let first = |text: &str| -> String { text.chars().take(fit::ITEM_CHARS).collect() };
        let cut = |text: &str| format!("{}{}", first(text), pointer(31));
        let (point, reply, fix, rule) = (long("point"), long("reply"), long("fix"), long("rule"));
        let check = format!("{} (shown by: the lamp test)", long("check"));
        let exact_done = "✓".repeat(fit::ITEM_CHARS - " (shown by: the lamp test)".len());
        let exact = format!("{exact_done} (shown by: the lamp test)");
        assert_eq!(exact.chars().count(), fit::ITEM_CHARS);
        let rules = vec![rule.clone()];
        let ruled = format!("- {}{RULE_POINTER}\n", first(&rule));

        let id = IssueId::new("watch", "31");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check::new(long("check"), "the lamp test"),
                Check::new(exact_done, "the lamp test"),
            ],
            ..Plan::default()
        });
        let mut answered = block_of(1, vec![point.clone()]);
        answered.replies = vec![reply.clone()];
        let brief = |role, issue: &Issue| {
            write(role, issue, None, &[], Workplace::default(), &[], &rules).task
        };

        issue.stage = Stage::Fixing { round: 2 };
        issue.reviews = vec![answered.clone(), block_of(2, vec![point.clone()])];
        issue.fix = vec![fix.clone()];
        let author = brief(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &issue.fix);
        for (text, held) in [
            (
                &author,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                    format!("- {}\n", cut(&check)),
                    format!("- {exact}\n"),
                    ruled.clone(),
                ],
            ),
            (
                &fixed,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                ],
            ),
        ] {
            for item in held {
                assert!(text.contains(&item), "no {item:.60} in:\n{text:.300}");
            }
        }

        issue.reviews = vec![answered];
        issue.stage = Stage::InReview { round: 2 };
        let judged = [
            format!("1. {}\n", cut(&check)),
            format!("2. {exact}\n"),
            format!(
                "1. {}\n   The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
        ];
        let reviewer = brief(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        for text in [&reviewer, &again] {
            for item in &judged {
                assert!(text.contains(item), "no {item:.60} in:\n{text:.300}");
            }
        }
        assert!(reviewer.contains(&ruled), "{reviewer}");
        issue.stage = Stage::Arbitration { round: 1 };
        let arbiter = brief(Role::Arbiter, &issue);
        for item in [
            format!("- {}\n", cut(&check)),
            format!("- {exact}\n"),
            format!(
                "    1. {}\n       The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
            ruled.clone(),
        ] {
            assert!(arbiter.contains(&item), "no {item:.60} in:\n{arbiter:.300}");
        }
        let looking = investigating();
        let what = Investigating {
            formats: Vec::new(),
            group: &looking.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        for text in [
            brief(Role::Refiner, &issue),
            investigate(&what, Workplace::default(), &rules).task,
        ] {
            assert!(text.ends_with(&ruled), "{text}");
        }

        issue.fix = vec![fix.clone()];
        world.issues.insert(id.clone(), issue);
        world.rules.insert(
            crate::ids::RuleId(1),
            crate::model::Rule {
                id: crate::ids::RuleId(1),
                text: rule.clone(),
                decision: crate::ids::DecisionId(1),
                issue: id.clone(),
                decided_by: AgentId::new("refiner-1"),
                overturned_by: "person".into(),
                state: crate::model::RuleState::Kept,
                trial: None,
            },
        );
        let view = crate::text::issue(&world, &id, &Err("not read here".into())).expect("known");
        for item in [
            format!("  - {check}\n"),
            format!("  - {fix}\n"),
            format!("    1. {point}\n       The author's reply: {reply}\n"),
        ] {
            assert!(view.contains(&item), "no {item:.60} in:\n{view:.300}");
        }
        assert!(!view.contains("cut here"), "{view}");
        let status = crate::text::text(&world, &std::collections::BTreeMap::new());
        assert!(
            status.contains(&format!(" kept: {rule} (from decision 1")),
            "{status}"
        );
    }

    fn a_block_of_80_long_points_keeps_all_80_numbers_in_four_texts_under_the_limit() {
        let points = two_kb("point", 80);
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
        issue.stage = Stage::Fixing { round: 1 };
        issue.reviews = vec![block_of(1, points.clone())];
        issue.fix.clone_from(&points);
        let author = lamp_task(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &points);
        issue.stage = Stage::InReview { round: 2 };
        issue.reviews[0].replies = two_kb("reply", 80);
        let reviewer = lamp_task(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        for (name, text) in [
            ("author", &author),
            ("fixes", &fixed),
            ("reviewer", &reviewer),
            ("next round", &again),
        ] {
            assert!(text.len() <= fit::LIMIT, "{name}: {} bytes", text.len());
            assert!(text.contains(&pointer(31)), "{name}");
            for n in 1..=80 {
                let start = format!("{n}. point {n}: ");
                assert!(
                    text.lines().any(|l| l.starts_with(&start)),
                    "{name}: no {start:?}"
                );
            }
        }
        for text in [&author, &reviewer, &again] {
            let line = text
                .lines()
                .find(|l| l.starts_with("80. point 80: "))
                .expect("point 80");
            assert!(line.ends_with(&pointer(31)), "{line}");
            assert!(line.len() < fit::ITEM_CHARS, "{} bytes", line.len());
        }
        assert!(author.contains(&reply_flags(80)), "{author}");
        assert!(fixed.contains(&reply_flags(80)), "{fixed}");
    }

    fn ten_rounds_forty_checks_and_forty_rules_keep_three_briefs_under_128_kib() {
        let id = IssueId::new("watch", "12");
        let rules = two_kb("rule", 40);
        let mut reviews = ten_rounds();
        let mut issue = gate_in_arbitration(reviews.clone()).issues[&id].clone();
        issue.plan = Some(plan_of(two_kb("check", 40)));
        let brief = |role, issue: &Issue| {
            write(role, issue, None, &[], Workplace::default(), &[], &rules).task
        };
        let arbiter = brief(Role::Arbiter, &issue);
        issue.stage = Stage::Fixing { round: 10 };
        issue.fix.clone_from(&reviews[9].points);
        let author = brief(Role::Author, &issue);
        reviews[9].replies = two_kb("reply of round 10", 6);
        issue.reviews = reviews;
        issue.stage = Stage::InReview { round: 11 };
        issue.fix.clear();
        let reviewer = brief(Role::Reviewer, &issue);
        for (role, text) in [
            ("arbiter", &arbiter),
            ("reviewer", &reviewer),
            ("author", &author),
        ] {
            assert!(text.len() < 131_072, "{role}: {} bytes", text.len());
            assert!(text.len() <= fit::LIMIT, "{role}: {} bytes", text.len());
            assert!(text.contains(&pointer(12)), "{role}");
        }
    }

    fn a_line_break_in_a_check_or_a_fix_point_makes_no_numbered_line() {
        let broken = "\n2. dry lamp refused";
        let point = format!("trim the wick{broken}");
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![Check::new(
                format!("the lamp is lit{broken}"),
                format!("the lamp test{broken}"),
            )],
            ..Plan::default()
        });
        issue.stage = Stage::Fixing { round: 1 };
        issue.reviews = vec![block_of(1, vec![point.clone()])];
        issue.fix = vec![point];
        let author = lamp_task(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &issue.fix);
        issue.reviews[0].replies = vec!["trimmed it".into()];
        issue.stage = Stage::InReview { round: 2 };
        let reviewer = lamp_task(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        issue.stage = Stage::Arbitration { round: 1 };
        let arbiter = lamp_task(Role::Arbiter, &issue);
        for (name, text) in [
            ("reviewer", &reviewer),
            ("next round", &again),
            ("arbiter", &arbiter),
            ("author", &author),
            ("fixes", &fixed),
        ] {
            assert!(
                !text.lines().any(|l| l.starts_with("2.")),
                "{name}:\n{text}"
            );
            assert!(
                text.lines()
                    .any(|l| l.starts_with("  ") && l.trim_start() == "2. dry lamp refused"),
                "{name}:\n{text}"
            );
        }
        for told in [
            "- trim the wick\n  2. dry lamp refused\n",
            "1. trim the wick\n   2. dry lamp refused\n",
            "- the lamp is lit\n  2. dry lamp refused (shown by: the lamp test\n  2. dry lamp \
             refused)\n",
        ] {
            assert!(author.contains(told), "no {told:?} in:\n{author}");
        }
        assert!(
            reviewer.contains(
                "1. the lamp is lit\n   2. dry lamp refused (shown by: the lamp test\n   2. dry \
                 lamp refused)\n"
            ),
            "{reviewer}"
        );
        let rules = ["Which oil? Prefer: whale.\n- Why: it burns clean".to_string()];
        let task = write(
            Role::Refiner,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(
            task.ends_with("- Which oil? Prefer: whale.\n  - Why: it burns clean\n"),
            "{task}"
        );
    }
    fn every_brief_says_to_stop_when_a_person_says_so_before_the_kept_rules() {
        let issue = lamp_issue();
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let task = lamp_task(role, &issue);
            assert!(task.ends_with(&format!("\n\n{STOP}")), "{role:?}: {task}");
        }
        let rules = ["Which oil? Prefer: whale.".to_string()];
        let task = write(
            Role::Author,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        let stop = task.find(STOP).expect("the stop paragraph");
        let kept = task
            .find("Rules from overturned decisions")
            .expect("the kept rules");
        assert!(stop < kept, "{task}");
    }

    /// The lamp issue with a plan of one check and the person's checks
    /// `persons`, at `stage`.
    fn lamp_held_to(base: &Issue, persons: &[(&str, &str)], stage: Stage) -> Issue {
        let mut issue = base.clone();
        issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
        issue.person_checks = persons.iter().map(|(d, p)| Check::new(*d, *p)).collect();
        issue.stage = stage;
        issue
    }

    const PERSONS: [(&str, &str); 2] = [
        ("a lamp is filled before dusk", "the dusk test"),
        ("Sam Vimes signs the oil log", ""),
    ];

    const LISTED: &str = "- a lamp is filled before dusk (shown by: the dusk test)\n\
                          - Sam Vimes signs the oil log\n";

    #[test]
    fn each_role_lists_the_persons_checks_cut_and_counted_as_the_plans_are_and_none_without_them() {
        let issue = lamp_issue();
        a_refiners_brief_lists_the_persons_checks_as_points_its_plan_must_hold(&issue);
        an_authors_brief_lists_the_persons_checks_beside_the_plans(&issue);
        a_reviewers_brief_lists_the_persons_checks(&issue);
        an_arbiters_brief_lists_the_persons_checks(&issue);
        a_brief_for_an_issue_with_no_persons_checks_has_no_such_part(&issue);
        the_persons_checks_too_long_for_the_room_are_cut_and_counted_as_the_plans_are(&issue);
    }

    fn a_refiners_brief_lists_the_persons_checks_as_points_its_plan_must_hold(issue: &Issue) {
        let task = lamp_task(
            Role::Refiner,
            &lamp_held_to(issue, &PERSONS, Stage::Refining),
        );
        assert!(
            task.contains(&format!(
                "The person's checks, each a point your plan must hold:\n{LISTED}"
            )),
            "{task}"
        );
        assert!(
            task.contains(
                "The plan yours replaces had these checks:\n\
                 - a dry lamp is refused (shown by: the gate test)\n"
            ),
            "{task}"
        );
    }

    fn an_authors_brief_lists_the_persons_checks_beside_the_plans(issue: &Issue) {
        let task = lamp_task(Role::Author, &lamp_held_to(issue, &PERSONS, Stage::Working));
        assert!(
            task.contains(&format!(
                "- a dry lamp is refused (shown by: the gate test)\n\
                 The person's checks, each to hold too:\n{LISTED}"
            )),
            "{task}"
        );
    }

    fn a_reviewers_brief_lists_the_persons_checks(issue: &Issue) {
        let task = lamp_task(
            Role::Reviewer,
            &lamp_held_to(issue, &PERSONS, Stage::InReview { round: 1 }),
        );
        assert!(
            task.contains(&format!("The person's checks:\n{LISTED}")),
            "{task}"
        );
    }

    fn an_arbiters_brief_lists_the_persons_checks(issue: &Issue) {
        let task = lamp_task(
            Role::Arbiter,
            &lamp_held_to(issue, &PERSONS, Stage::Arbitration { round: 3 }),
        );
        assert!(
            task.contains(&format!(
                "- a dry lamp is refused (shown by: the gate test)\n\
                 The person's checks:\n{LISTED}"
            )),
            "{task}"
        );
    }

    fn a_brief_for_an_issue_with_no_persons_checks_has_no_such_part(issue: &Issue) {
        for (role, stage) in [
            (Role::Refiner, Stage::Refining),
            (Role::Author, Stage::Working),
            (Role::Reviewer, Stage::InReview { round: 1 }),
            (Role::Arbiter, Stage::Arbitration { round: 3 }),
        ] {
            let task = lamp_task(role, &lamp_held_to(issue, &[], stage));
            assert!(!task.contains("person's check"), "{role:?}: {task}");
        }
    }

    fn the_persons_checks_too_long_for_the_room_are_cut_and_counted_as_the_plans_are(
        issue: &Issue,
    ) {
        let long: Vec<String> = (1..=600)
            .map(|i| format!("person's check {i}: {}", "x".repeat(fit::ITEM_CHARS)))
            .collect();
        let persons: Vec<(&str, &str)> = long.iter().map(|c| (c.as_str(), "")).collect();
        for (role, stage) in [
            (Role::Refiner, Stage::Refining),
            (Role::Author, Stage::Working),
            (Role::Reviewer, Stage::InReview { round: 1 }),
            (Role::Arbiter, Stage::Arbitration { round: 3 }),
        ] {
            let few = lamp_task(role, &lamp_held_to(issue, &persons[..3], stage));
            for check in &long[..3] {
                let cut = format!("- {}{}\n", &check[..fit::ITEM_CHARS], pointer(31));
                assert!(few.contains(&cut), "{role:?}: {few:.3000}");
            }
            let task = lamp_task(role, &lamp_held_to(issue, &persons, stage));
            assert!(task.len() <= fit::LIMIT, "{role:?}: {} bytes", task.len());
            assert!(
                task.contains("- person's check 1: xxx") && task.contains(&pointer(31)),
                "{role:?}"
            );
            assert!(
                task.contains(
                    "more person's checks are left out here; temet-work issue watch#31 lists \
                     every one whole.\n"
                ),
                "{role:?}"
            );
            assert!(task.ends_with(&format!("\n\n{STOP}")), "{role:?}");
        }
    }

    fn a_projects_rules_near_the_limit_are_cut_and_the_plans_checks_stay_whole() {
        let mut issue = lamp_issue();
        let checks: Vec<String> = (1..=40)
            .map(|n| format!("check {n}: the clock at the Mended Drum strikes {n} times"))
            .collect();
        issue.plan = Some(crate::model::Plan {
            checks: checks
                .iter()
                .map(|c| crate::model::Check::new(c.as_str(), "the bell test"))
                .collect(),
            ..crate::model::Plan::default()
        });
        let rules = "Ring the bell before the hour. ".repeat(4_000);
        assert!(
            rules.len() > fit::LIMIT,
            "the project's text alone is over the limit"
        );
        for role in [Role::Author, Role::Reviewer] {
            let brief = write(
                role,
                &issue,
                None,
                &[],
                Workplace {
                    notes: vec![(ProjectId::new("ankh"), rules.clone())],
                    ..Workplace::default()
                },
                &[],
                &[],
            )
            .task;
            assert!(brief.len() <= fit::LIMIT, "{role:?}: {}", brief.len());
            for c in &checks {
                assert!(brief.contains(c.as_str()), "{role:?} keeps {c}");
            }
            assert!(
                brief.contains("ankh's own instructions:")
                    && brief.contains("[The rest of ankh's instructions is left out"),
                "{role:?}"
            );
        }
    }
}
