//! Commands before merge, serialized by project and stage with a persisted step.

use crate::flow::{Flow, Kind, Run};
use crate::ids::IssueId;
use crate::model::{FlowState, Issue, Role, Stage, Step, StepResult, StepStart};
use crate::{Effect, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub stage: String,
    pub run: Run,
    pub pre: bool,
    pub step: Option<u32>,
    pub head: Option<String>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub commit: String,
    pub exit: i32,
    pub check: bool,
    pub tail: String,
}

impl Flow {
    pub(crate) fn before_merge(&self, name: &str) -> bool {
        self.merge_stage()
            .is_none_or(|m| !self.ancestors(name).contains(m.name.as_str()))
    }

    pub(crate) fn has_commands(&self) -> bool {
        self.stages
            .iter()
            .any(|s| s.kind == Kind::Run && self.before_merge(&s.name))
    }

    pub(crate) fn queue_command(&self, state: &mut FlowState, stage: &crate::flow::Stage) {
        if state.command.is_some() || !self.before_merge(&stage.name) {
            return;
        }
        let Some(run) = stage.run.clone() else { return };
        if state.stage != stage.name {
            state.enter(&stage.name);
        }
        state.command = Some(Pending {
            stage: stage.name.clone(),
            run,
            pre: self.stage_of(Step::Author).is_none() || self.is_pre_worktree(&stage.name),
            step: None,
            head: None,
            problem: None,
        });
    }
}

impl Issue {
    pub fn pending_command(&self) -> Option<&Pending> {
        self.flow.as_ref()?.command.as_ref()
    }
    pub(crate) fn command_effect(&self) -> Option<Effect> {
        let job = self.pending_command()?;
        if job.problem.is_some() {
            return None;
        }
        Some(Effect::RunStage {
            issue: self.id.clone(),
            step: job.step?,
        })
    }
    pub(crate) fn command_matches(
        &self,
        target: &crate::selection::CommandStart,
        stage: &str,
    ) -> bool {
        use crate::selection::CommandInput;
        let pre = match &target.input {
            CommandInput::Merged(_) => return self.after_merge.contains(&target.project),
            CommandInput::Head(head) if self.command_head() != Some(head) => return false,
            CommandInput::Head(_) => false,
            CommandInput::DefaultBranch => true,
        };
        self.merged.is_empty()
            && (self.stage == Stage::New
                || self.pending_command().is_some_and(|job| {
                    job.stage == stage
                        && job.run == target.run
                        && job.pre == pre
                        && job.step.is_none()
                }))
    }

    pub(crate) fn command_head(&self) -> Option<&String> {
        self.heads
            .get(&self.id.project)
            .or_else(|| self.heads.values().next())
    }
}

impl World {
    pub(crate) fn initial_command(
        &mut self,
        id: &IssueId,
        pass: &mut crate::workflow::Pass,
    ) -> bool {
        if self.issues.get(id).is_none_or(|i| i.flow.is_some()) {
            return false;
        }
        let def = pass.definition(self, id);
        let Some(first) = def.stages.first().filter(|s| s.kind == Kind::Run) else {
            return false;
        };
        let i = self.issues.get_mut(id).expect("issue");
        let state = i.flow.get_or_insert_with(Default::default);
        def.queue_command(state, first);
        state.command.is_some()
    }

    pub(crate) fn command_blocks(&self, e: &Effect) -> bool {
        match e {
            Effect::StartAgent { issue, role, .. } => self.issues.get(issue).is_some_and(|i| {
                i.pending_command().is_some()
                    && match role {
                        Role::Author => !i.fixing_in_review(),
                        Role::Reviewer => i.active_review().is_none(),
                        _ => true,
                    }
            }),
            Effect::RequestFix { issue, .. } => self.issues.get(issue).is_some_and(|i| {
                i.pending_command().is_some()
                    && i.active_review().is_none()
                    && !i.fixing_in_review()
            }),
            Effect::StartReview { issue, .. } | Effect::Merge { issue } => self
                .issues
                .get(issue)
                .is_some_and(|i| i.pending_command().is_some() && i.active_review().is_none()),
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn run_commands(&mut self, at: u64, out: &mut Vec<Effect>) {
        self.run_commands_in(at, out, &mut crate::workflow::Pass::default());
    }

    pub(crate) fn run_commands_in(
        &mut self,
        at: u64,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let mut busy = BTreeSet::new();
        let mut waiting = Vec::new();
        let mut skip = Vec::new();
        let mut abandoned = Vec::new();
        for i in self.issues.values() {
            let Some(job) = i.pending_command() else {
                continue;
            };
            if matches!(
                i.stage,
                Stage::New | Stage::Done | Stage::Fixing { .. } | Stage::Working | Stage::Merging
            ) {
                abandoned.push(i.id.clone());
                continue;
            }
            if job.problem.is_some() {
                continue;
            }
            let key = (i.id.project.clone(), job.stage.clone());
            if job.step.is_some() {
                busy.insert(key);
                continue;
            }
            if pass
                .flow(self, &i.id)
                .is_some_and(|def| !def.control.allows(&job.stage))
                || i.selection.start.as_ref().is_some_and(|r| {
                    r.command.as_ref().is_some_and(|c| {
                        !i.command_matches(c, &r.stage) || !self.command_dependencies_met(i)
                    })
                })
                || self.move_blocked(i)
                || i.preparation.pending()
                || self.paused(i)
                || self.stopped_issues.contains_key(&i.id)
            {
                continue;
            }
            let head = if job.pre {
                None
            } else {
                let Some(head) = i.command_head() else {
                    continue;
                };
                if i.flow
                    .as_ref()
                    .and_then(|f| f.passed_commands.get(&job.stage))
                    == Some(head)
                {
                    skip.push((i.id.clone(), job.stage.clone()));
                    continue;
                }
                Some(head.clone())
            };
            let rank = i
                .group
                .as_ref()
                .and_then(|g| self.groups.get(g))
                .map(|g| self.rank(g, i));
            waiting.push((rank, i.id.clone(), key, head));
        }
        for id in abandoned {
            self.cancel_command(&id, at)
        }
        let advanced = !skip.is_empty();
        for (id, stage) in skip {
            self.issues
                .get_mut(&id)
                .unwrap()
                .flow
                .as_mut()
                .unwrap()
                .command = None;
            self.advance_stage(&id, &stage, out, pass.definition(self, &id));
            self.select_executions(&id, false, pass);
        }
        if advanced {
            self.settle_merge_checks_in(out, pass);
        }
        waiting.sort_unstable();
        for (_, id, key, head) in waiting {
            if !busy.insert(key) {
                continue;
            }
            let n = self.next_step_number(&id);
            let Some(i) = self.issues.get_mut(&id) else {
                continue;
            };
            let Some(job) = i.flow.as_mut().and_then(|f| f.command.as_mut()) else {
                continue;
            };
            job.head = head;
            job.step = Some(n);
            if i.selection
                .start
                .as_ref()
                .is_some_and(|r| r.command.is_some())
            {
                i.selection.start = None;
                pass.reopened(&id);
            }
            let stage = job.stage.clone();
            let on = job.run.on.clone();
            let phase = i.stage;
            self.select_executions(&id, false, pass);
            self.open_loop(&id, None, phase, StepStart::Unknown, at, pass);
            let record = self.steps.get_mut(&(id.clone(), n)).expect("command step");
            record.stage = stage;
            record.machine = on;
            out.push(Effect::RunStage { issue: id, step: n });
        }
        if advanced {
            self.run_commands_in(at, out, pass);
        }
    }

    pub(crate) fn cancel_command(&mut self, id: &IssueId, at: u64) {
        if let Some(job) = self
            .issues
            .get_mut(id)
            .and_then(|i| i.flow.as_mut())
            .and_then(|f| f.command.take())
            && let Some(n) = job.step
            && let Some(step) = self.steps.get_mut(&(id.clone(), n))
        {
            step.finish_loop(at, Some(StepResult::Stopped(())));
        }
    }

    pub(crate) fn finish_command(
        &mut self,
        id: &IssueId,
        n: u32,
        report: &Report,
        at: u64,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        let Some(job) = i.pending_command() else {
            return;
        };
        if job.step != Some(n)
            || job.problem.is_some()
            || (!job.pre
                && (i.command_head() != job.head.as_ref()
                    || job.head.as_ref() != Some(&report.commit)))
        {
            return;
        }
        let Some(record) = self.steps.get(&(id.clone(), n)) else {
            return;
        };
        if !record.is_open() || record.stage != job.stage {
            return;
        }
        let name = job.stage.clone();
        let pre = job.pre;
        let round = i
            .flow
            .as_ref()
            .and_then(|f| f.stage_rounds.get(&name))
            .copied()
            .unwrap_or(1);
        let which = if report.check { "check" } else { "run" };
        let tail = crate::tests_changed::tail_lines(
            &report.tail,
            crate::tests_changed::RUN_TAIL_LINES,
            crate::tests_changed::RUN_TAIL_BYTES,
        );
        let text = format!(
            "{name} {which} at {}\nExit: {}\n{tail}",
            report.commit, report.exit
        );
        let key = self.command_result(
            id,
            &id.project,
            &report.commit,
            &format!("run-{name}-{n}"),
            text.clone(),
        );
        if let Some(note) = self.notes.get_mut(&key) {
            note.stage = Some(name.clone());
            note.round = Some(round);
            note.step = Some(n);
            note.at_ms = at;
        }
        let step = self.steps.get_mut(&(id.clone(), n)).expect("step");
        if let Some(details) = &mut step.by_loop {
            details.note = Some(key.clone());
        }
        let failure =
            (report.exit != 0).then(|| StepResult::Failed(format!("exit {}", report.exit)));
        step.finish_loop(at, failure);
        let def = pass.definition(self, id);
        let i = self.issues.get_mut(id).expect("issue");
        let f = i.flow.as_mut().expect("flow");
        if report.exit == 0 {
            f.command = None;
            if !pre {
                f.passed_commands
                    .insert(name.clone(), report.commit.clone());
            }
            f.stage_results.insert(
                name.clone(),
                crate::model::StageResult {
                    note_id: key,
                    generation: f.generation,
                    round,
                },
            );
            self.advance_stage(id, &name, out, def);
        } else {
            f.passed_commands.remove(&name);
            if def.revise_target(&name).is_none() {
                f.command.as_mut().expect("command").problem = Some(text);
                return;
            }
            f.command = None;
            let round = i.round.max(1);
            let sent = i.send_backs;
            let step = self.failed_again(id, round, "run stage", false);
            self.rewind_to_target(id, &name, round, vec![text], false, out, pass);
            let i = self.issues.get_mut(id).expect("issue");
            if i.send_backs == sent {
                Self::step_up(i, step, out);
            }
        }
    }

    pub fn stage_run_problems(&self) -> std::collections::BTreeMap<String, String> {
        self.issues
            .values()
            .filter_map(|i| {
                let job = i.pending_command()?;
                Some((
                    format!("run stage {} of {}", job.stage, i.id),
                    job.problem.clone()?,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use crate::model::{NoteKind, StepKind};
    use crate::stage_check::tests::watch;

    const RUN: &str = "[[stage]]\nname='integration'\nrun='make'\ncheck='make test'\n";

    fn ready(w: &mut World, id: &IssueId, head: &str) -> Vec<Effect> {
        w.apply_at(
            10,
            &Event::PullRequestReady {
                issue: id.clone(),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: vec![],
                tests: Some(crate::tests_changed::ReadyTests {
                    paths: Default::default(),
                    head: head.into(),
                    base: "base".into(),
                    preparation: vec![],
                    size: vec![],
                    changes: vec![],
                }),
            },
        )
    }
    fn started(out: &[Effect]) -> u32 {
        let steps = out
            .iter()
            .filter_map(|e| match e {
                Effect::RunStage { step, .. } => Some(*step),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(steps.len(), 1, "{out:?}");
        steps[0]
    }
    fn done(id: &IssueId, step: u32, commit: &str, exit: i32) -> Event {
        Event::StageRunFinished {
            issue: id.clone(),
            step,
            result: Report {
                commit: commit.into(),
                exit,
                check: exit != 0,
                tail: (1..=44).map(|i| format!("lamp {i}\n")).collect(),
            },
        }
    }
    fn checks(id: &IssueId) -> Event {
        Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        }
    }
    fn moved(id: &IssueId, head: &str) -> Event {
        Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: head.into(),
        }
    }
    fn workflow_manual_admission_settles_a_run_without_starting_the_next_one() {
        let (mut w, id) = watch(RUN, "", false);
        w.apply(&Event::IssueFlowsEnabled);
        let change = |runs, at| {
            let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
                &id,
                serde_json::json!([
                    {"name":"plan"},
                    {"name":"implement","checkout":"worktree"},
                    {"name":"integration","run":"check the lamp","on":"morpork"},
                    {"name":"publish","run":"publish report","on":"morpork"},
                    {"name":"land","merge":true}
                ]),
                at,
            ) else {
                unreachable!()
            };
            workflow.runs = runs;
            Event::WorkflowSet { workflow }
        };
        w.apply(&change(false, 1));
        let before = w.steps.len();
        let blocked = ready(&mut w, &id, "cafe");
        assert!(blocked.is_empty(), "{blocked:?}");
        let assert_still = |w: &World, name: &str| {
            assert!(w.issues[&id].pending_command().is_none());
            assert!(
                w.held_slots()
                    .all(|s| s.owner != crate::Stream::Issue(id.clone()))
            );
            assert!(w.missing().start.is_empty(), "{:?}", w.missing().start);
            let view = crate::view::View::new(w, &Default::default());
            assert!(
                view.issues[0]
                    .waits
                    .iter()
                    .any(|wait| wait.words == format!("waits for a person to start {name}")),
                "{:?}",
                view.issues[0].waits
            );
        };
        assert_still(&w, "integration");
        assert_eq!(w.steps.len(), before);
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let mut manual = w.clone();
        let policy = manual.workflows.get_mut(&id).unwrap();
        policy.until = Some("implement".into());
        let policy = policy.clone();
        compare_start(&manual, &id, "publish", "not due");
        let mut missing = manual.clone();
        missing.issues.get_mut(&id).unwrap().heads.clear();
        compare_start(&missing, &id, "integration", "head");
        let mut missing = manual.clone();
        missing.folders.clear();
        compare_start(&missing, &id, "integration", "unavailable");
        let machine = crate::ids::MachineId::new("morpork");
        manual.slots.insert(
            machine.clone(),
            crate::machine::Limits {
                commands: Some(0),
                ..Default::default()
            },
        );
        compare_start(&manual, &id, "integration", "command slot");
        manual.slots.clear();
        compare_start(&manual, &id, "integration", "");
        let request = manual
            .events(None, &named(&manual, &id, "integration"))
            .unwrap()
            .remove(0);
        let mut busy = manual.clone();
        let step = started(&manual.apply(&request));
        let job = manual.issues[&id].pending_command().unwrap();
        assert_eq!(job.head.as_deref(), Some("cafe"));
        assert_eq!(job.run.on, machine);
        assert!(manual.issues[&id].selection.start.is_none());
        compare_start(&manual, &id, "integration", "running");
        let peer = IssueId::new("watch", "13");
        let mut other = manual.issues[&id].clone();
        other.id = peer.clone();
        busy.issues.insert(peer.clone(), other);
        assert!(busy.apply(&request).is_empty());
        assert!(busy.issues[&id].selection.start.is_some());
        let integration = format!("{RUN}on='morpork'\n");
        let (mut inherited, _) = watch(&integration, "", false);
        inherited.apply(&Event::IssueFlowsEnabled);
        let mut waiting = change(false, 1);
        if let Event::WorkflowSet { workflow } = &mut waiting {
            workflow.stages = None;
        }
        inherited.apply(&waiting);
        assert!(ready(&mut inherited, &id, "cafe").is_empty());
        inherited
            .issues
            .insert(peer.clone(), busy.issues[&peer].clone());
        let start = |w: &mut World, name: &str| {
            compare_start(w, &id, name, "");
            let events = w.events(None, &named(w, &id, name)).unwrap();
            w.apply(&events[0])
        };
        assert!(start(&mut inherited, "integration").is_empty());
        assert!(inherited.issues[&id].selection.start.is_some());
        let text = format!(
            "[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n[[stage]]\nname='build'\nrun='make build'\non='morpork'\n{integration}\n[[stage]]\nname='review'\nreviewers=['vimes']\n"
        );
        assert!(
            inherited
                .apply(&Event::ProjectFileRead {
                    project: id.project.clone(),
                    commit: "fade".into(),
                    text: None,
                    briefs: [(crate::flow::FILE.into(), text)].into(),
                })
                .is_empty()
        );
        assert!(inherited.issues[&id].selection.start.is_none());
        inherited.issues.remove(&peer);
        assert!(inherited.apply(&Event::Resumed).is_empty());
        compare_start(&inherited, &id, "integration", "not due");
        let person_moves = |w: &World, stage: &str| {
            let command = crate::Command::Move {
                issue: id.clone(),
                stage: stage.into(),
                guard: crate::version::Guard::FORCE,
            };
            w.check(None, &command).unwrap().unwrap()
        };
        let request = inherited.events(None, &named(&inherited, &id, "build"));
        let mut rewound = inherited.clone();
        rewound.apply(&Event::Held);
        rewound.apply(&request.unwrap()[0]);
        assert!(rewound.issues[&id].selection.start.is_some());
        rewound.apply(&person_moves(&rewound, "plan"));
        assert_eq!(rewound.issues[&id].stage, Stage::New);
        assert!(rewound.issues[&id].selection.start.is_none());
        rewound.apply(&person_moves(&rewound, "integration"));
        assert!(rewound.apply(&Event::Resumed).is_empty());
        compare_start(&rewound, &id, "integration", "head is missing");
        let mut ahead = inherited.clone();
        assert!(ahead.apply(&person_moves(&ahead, "integration")).is_empty());
        compare_start(&ahead, &id, "build", "not due");
        started(&start(&mut ahead, "integration"));
        let build = started(&start(&mut inherited, "build"));
        assert_eq!(
            inherited.issues[&id].pending_command().unwrap().stage,
            "build"
        );
        assert!(inherited.apply(&done(&id, build, "cafe", 0)).is_empty());
        started(&start(&mut inherited, "integration"));
        assert!(!inherited.workflows[&id].runs);
        let mut edited = busy.clone();
        let mut edit = change(false, 4);
        if let Event::WorkflowSet { workflow } = &mut edit {
            workflow.stages = None;
        }
        edited.apply(&edit);
        assert!(edited.issues[&id].selection.start.is_none());
        busy.apply(&moved(&id, "fade"));
        busy.issues.remove(&peer);
        assert!(busy.issues[&id].selection.start.is_none());
        assert!(busy.apply(&Event::Resumed).is_empty());
        compare_start(&busy, &id, "integration", "");
        for (exit, check) in [(9, false), (7, true), (124, false)] {
            let mut failed = manual.clone();
            let mut event = done(&id, step, "cafe", exit);
            if let Event::StageRunFinished { result, .. } = &mut event {
                result.check = check;
            }
            assert!(failed.apply(&event).is_empty(), "{exit}");
            assert!(failed.apply(&event).is_empty());
            let notes: Vec<_> = failed
                .notes
                .values()
                .filter(|n| n.kind == NoteKind::Result)
                .collect();
            assert_eq!(notes.len(), 1);
            assert!(notes[0].text.contains(&format!("Exit: {exit}")));
            assert!(notes[0].text.contains("lamp 44") && !notes[0].text.contains("lamp 1\n"));
            assert!(
                !failed.stage_run_problems().is_empty()
                    || failed.issues[&id].selection.deferred.is_some()
            );
        }
        assert!(manual.apply(&done(&id, step, "cafe", 0)).is_empty());
        assert_eq!(manual.workflows[&id], policy);
        assert!(manual.issues[&id].pending_command().is_none());
        compare_start(&manual, &id, "publish", "");
        let mut w = World::from_loaded(w.objects(), Default::default());
        let release = crate::Command::ApplyWorkflow {
            edit: crate::workflow::Edit {
                issue: id.clone(),
                runs: true,
                chain: false,
                stop: Default::default(),
            },
            members: vec![crate::workflow::Member {
                issue: id.clone(),
                expect: Some(1),
            }],
            force: false,
        };
        let events = w.versioned_events(None, &release).unwrap();
        assert_eq!(events.len(), 1);
        let first = started(&w.apply(&events[0]));
        assert!(w.apply(&change(false, 3)).is_empty());
        assert_eq!(started(&w.missing().start), first);
        let finish = done(&id, first, "cafe", 0);
        assert!(w.apply(&finish).is_empty());
        assert_still(&w, "publish");
        let mut w = World::from_loaded(w.objects(), Default::default());
        let second = started(&w.apply(&change(true, 4)));
        assert_ne!(first, second);
        assert!(w.apply(&finish).is_empty());
        assert_eq!(w.issues[&id].pending_command().unwrap().stage, "publish");
        assert!(w.apply(&change(false, 5)).is_empty());
        w.apply(&done(&id, second, "cafe", 0));
        assert_still(&w, "land");
        let mut red = w.clone();
        let mut failed = checks(&id);
        if let Event::ChecksFinished { passed, .. } = &mut failed {
            *passed = false;
        }
        assert!(red.apply(&failed).is_empty());
        assert_still(&red, "implement");
        assert!(matches!(
            red.apply(&change(true, 6)).as_slice(),
            [Effect::RequestFix { .. }]
        ));
        assert!(w.apply(&checks(&id)).is_empty());
        assert!(
            !w.apply(&change(true, 6))
                .iter()
                .any(|e| matches!(e, Effect::RunStage { .. }))
        );
        assert_eq!(w.issues[&id].stage, Stage::Merging);
    }

    fn an_edit_changes_a_waiting_command_and_leaves_a_dispatched_command_alone() {
        use crate::flow::tests::saved;
        use serde_json::json;
        let (mut w, id) = watch(RUN, "", false);
        w.apply(&Event::IssueFlowsEnabled);
        let definition = |run, at| {
            saved(
                &id,
                json!([
                    {"name":"plan"},
                    {"name":"implement","checkout":"worktree"},
                    {"name":"integration","run":run,"on":"morpork"},
                    {"name":"land","merge":true}
                ]),
                at,
            )
        };
        w.apply(&definition("make old", 1));
        w.apply(&Event::Held);
        assert!(
            !ready(&mut w, &id, "cafe")
                .iter()
                .any(|e| matches!(e, Effect::RunStage { .. }))
        );
        w.apply(&definition("make bell", 2));
        let step = started(&w.apply(&Event::Resumed));
        w.apply(&saved(&id, json!(null), 3));
        let mut restored = World::from_loaded(w.objects(), Default::default());
        let job = restored.issues[&id].pending_command().unwrap();
        assert_eq!(job.run.command, "make bell");
        assert_eq!(job.step, Some(step));
        assert_eq!(started(&restored.missing().start), step);
        let finished = done(&id, step, "cafe", 0);
        restored.apply(&finished);
        assert!(restored.apply(&finished).is_empty());
        assert_eq!(
            restored.issues[&id].active_review().unwrap().seats,
            ["vimes"]
        );
    }

    #[test]
    fn pre_merge_run_stage_runs_once_per_head_routes_failures_and_supports_any_position() {
        workflow_manual_admission_settles_a_run_without_starting_the_next_one();
        an_edit_changes_a_waiting_command_and_leaves_a_dispatched_command_alone();
        let (mut w, id) = watch(RUN, "", false);
        let n = started(&ready(&mut w, &id, "cafe"));
        {
            let mut limited = w.clone();
            let first = Effect::RunStage {
                issue: id.clone(),
                step: n,
            };
            let slot = limited.slot_for(&first).unwrap();
            let machine = slot.machine.clone();
            limited.slots.insert(
                machine.clone(),
                crate::machine::Limits {
                    commands: Some(1),
                    sessions: Some(1),
                    ..Default::default()
                },
            );
            let second = IssueId::new("guild", "14");
            let mut other = limited.issues[&id].clone();
            other.id = second.clone();
            limited.issues.insert(second.clone(), other);
            let next = Effect::RunStage {
                issue: second.clone(),
                step: n,
            };
            assert!(!limited.waits_for_slot(&next));
            limited.active_slots.insert(slot.clone());
            assert!(limited.waits_for_slot(&next));
            assert!(limited.slot_free(&machine));
            assert!(!limited.missing().start.contains(&next));
            assert!(
                limited
                    .capacity_waits(&limited.issues[&second])
                    .iter()
                    .any(|why| why.contains(&id.to_string()) && why.contains("command"))
            );
            limited.active_slots.remove(&slot);
            assert!(limited.missing().start.contains(&next));
        }
        let step = &w.steps[&(id.clone(), n)];
        assert!(step.is_open() && step.by_loop.is_some());
        assert_eq!(step.stage, "integration");
        assert_eq!(step.kind, StepKind::Command);
        let here = w.place(&w.issues[&id]).unwrap();
        assert_eq!(here.kind, Kind::Run);
        assert!(!here.waiting);
        assert_eq!(started(&w.missing().start), n);
        let mut restored = World::from_loaded(w.objects(), Default::default());
        assert_eq!(started(&restored.missing().start), n);
        let second_id = IssueId::new("watch", "13");
        let group = crate::ids::GroupId::new("watch");
        restored.apply(&Event::GroupCreated {
            group: group.clone(),
            name: "Night watch".into(),
            projects: vec![id.project.clone()],
            areas: vec![],
            milestones: vec![],
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        let last = IssueId::new("watch", "11");
        for (waiting, order) in [(&last, 2), (&second_id, 1)] {
            let mut other = restored.issues[&id].clone();
            other.id = waiting.clone();
            other.group = Some(group.clone());
            other.order = order;
            other.flow.as_mut().unwrap().command.as_mut().unwrap().step = None;
            restored.issues.insert(waiting.clone(), other);
        }
        let mut later = Vec::new();
        restored.run_commands(10, &mut later);
        assert!(later.is_empty());
        assert!(
            restored
                .place(&restored.issues[&second_id])
                .unwrap()
                .waiting
        );
        let next = restored.apply_at(11, &done(&id, n, "cafe", 0));
        let next_step = started(&next);
        assert!(next.contains(&Effect::RunStage {
            issue: second_id.clone(),
            step: next_step
        }));
        assert!(restored.apply_at(12, &done(&id, n, "cafe", 0)).is_empty());
        let closed = Event::PullClosed {
            issue: second_id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
        };
        let freed = restored.apply_at(13, &closed);
        let promoted = started(&freed);
        assert!(freed.contains(&Effect::RunStage {
            issue: last,
            step: promoted
        }));
        assert!(restored.issues[&second_id].pending_command().is_none());
        assert!(!restored.steps[&(second_id, next_step)].is_open());
        assert!(
            w.apply(&checks(&id))
                .iter()
                .all(|e| !matches!(e, Effect::StartReview { .. } | Effect::Merge { .. }))
        );
        assert!(w.issues[&id].active_review().is_none());
        let mut ci = w.clone();
        ci.apply(&Event::ChecksFinished {
            issue: id.clone(),
            passed: false,
            failing: vec!["lamps".into()],
            on_main: vec![],
        });
        assert!(ci.issues[&id].pending_command().is_none());
        assert!(ci.issues[&id].fix[0].contains("lamps"));
        let old = done(&id, n, "cafe", 0);
        let second = started(&w.apply_at(11, &moved(&id, "babe")));
        assert!(second > n && !w.steps[&(id.clone(), n)].is_open());
        w.apply(&old);
        assert!(w.notes.is_empty());
        let pass = done(&id, second, "babe", 0);
        w.apply_at(12, &pass);
        assert_eq!(w.issues[&id].active_review().unwrap().stage, "review");
        assert_eq!(w.notes.len(), 1);
        assert!(w.apply(&pass).is_empty());
        assert!(
            !w.apply(&moved(&id, "babe"))
                .iter()
                .any(|e| matches!(e, Effect::RunStage { .. }))
        );
        pushed_head_ci_failure(w.clone(), &id);
        let mut revisit = w.clone();
        revisit.issues.get_mut(&id).unwrap().stage = Stage::Fixing { round: 1 };
        assert!(
            !ready(&mut revisit, &id, "babe")
                .iter()
                .any(|e| matches!(e, Effect::RunStage { .. }))
        );
        assert_eq!(revisit.issues[&id].active_review().unwrap().stage, "review");
        let third = started(&w.apply_at(15, &moved(&id, "fade")));
        assert!(w.issues[&id].active_review().is_none());
        w.apply_at(20, &done(&id, third, "fade", 7));
        let i = &w.issues[&id];
        assert!(matches!(i.stage, Stage::Fixing { .. }), "{:?}", i.stage);
        assert_eq!(w.place(i).unwrap().stage, "implement");
        let note = w.notes.values().find(|n| n.step == Some(third)).unwrap();
        assert_eq!(note.kind, NoteKind::Result);
        assert_eq!(note.at_ms, 20);
        assert!(
            note.text.contains("Exit: 7\nlamp 5\n") && note.text.ends_with("lamp 44"),
            "{}",
            note.text
        );
        assert!(i.fix.contains(&note.text));
        assert_eq!(i.send_backs, 1);
        let failed = &w.steps[&(id.clone(), third)];
        assert_eq!(failed.result, Some(StepResult::Failed("exit 7".into())));
        assert_eq!(
            failed.by_loop.as_ref().unwrap().note.as_ref(),
            Some(&note.id)
        );
        started(&ready(&mut w, &id, "fade"));
        after_submission_checks();
        before_worktree_and_after_review();
    }

    fn pushed_head_ci_failure(mut w: World, id: &IssueId) {
        let mut author = crate::tell::tests::started("author-1", Role::Author);
        if let Event::AgentStarted { group, folder, .. } = &mut author {
            let i = w.issues.get_mut(id).unwrap();
            i.group = Some(group.clone());
            folder.clone_from(&i.folder);
            w.folders
                .get_mut(folder.as_ref().unwrap())
                .unwrap()
                .prepared = Some(id.clone());
        }
        w.apply(&author);
        w.apply(&checks(id));
        let review = w.issues[id].active_review().unwrap();
        w.apply(&Event::StageTold {
            issue: id.clone(),
            stage: review.stage.clone(),
            generation: review.generation,
            seat: Some(review.seats[0].clone()),
            upto: w.applied,
        });
        let step = started(&w.apply(&moved(id, "fade")));
        let failure = w.apply(&Event::ChecksFinished {
            issue: id.clone(),
            passed: false,
            failing: vec!["lamps".into()],
            on_main: vec![],
        });
        let request = Effect::RequestFix {
            issue: id.clone(),
            points: vec!["CI check lamps failed".into()],
        };
        let gated = |effects: &[Effect], requests: usize| {
            assert_eq!(
                effects
                    .iter()
                    .filter(|e| matches!(e, Effect::RequestFix { .. }))
                    .count(),
                requests,
                "{effects:?}"
            );
            assert_eq!(effects.contains(&request), requests == 1, "{effects:?}");
            assert!(
                !effects.iter().any(|e| matches!(
                    e,
                    Effect::StartReview { .. }
                        | Effect::StartAgent {
                            role: Role::Reviewer,
                            ..
                        }
                        | Effect::Merge { .. }
                )),
                "{effects:?}"
            );
        };
        gated(&failure, 1);
        assert!(w.issues[id].fixing_in_review());
        let pending = w.missing().start;
        assert_eq!(started(&pending), step);
        gated(&pending, 1);
        let flow = w.issues[id].flow.as_ref().unwrap();
        let ack = Event::StageTold {
            issue: id.clone(),
            stage: flow.stage.clone(),
            generation: flow.generation,
            seat: None,
            upto: w.applied,
        };
        let pass = done(id, step, "fade", 0);
        for early in [true, false] {
            let mut case = w.clone();
            if early {
                case.apply(&ack);
                gated(&case.missing().start, 0);
            }
            gated(&case.apply(&pass), 0);
            let i = &case.issues[id];
            assert!(i.fixing_in_review() && !i.review_ok && i.pending_command().is_none());
            assert_eq!(i.fix, ["CI check lamps failed"]);
            if !early {
                gated(&case.missing().start, 1);
                case.apply(&ack);
            }
            gated(&case.missing().start, 0);
            assert!(case.issues[id].told);
            let next = started(&case.apply(&moved(id, "beef")));
            assert!(case.issues[id].fix.is_empty());
            case.apply(&checks(id));
            case.apply(&done(id, next, "beef", 0));
            assert_eq!(case.issues[id].active_review().unwrap().stage, "review");
        }
    }

    fn after_submission_checks() {
        use crate::stage_check::{
            ResultOf, Update,
            tests::{check, finish, submit},
        };
        let (mut w, id) = watch(
            &format!("check='make build'\n{RUN}"),
            "check='make lint'",
            true,
        );
        let preparation = |out: &[Effect]| {
            assert!(
                out.iter()
                    .any(|e| matches!(e, Effect::PrepareReview { .. })),
                "{out:?}"
            );
            assert!(!out.iter().any(|e| matches!(e, Effect::RunStage { .. })));
        };
        preparation(&submit(&mut w, &id));
        preparation(&finish(&mut w, &id, check("cafe", true)));
        preparation(&w.missing().start);
        w.apply(&checks(&id));
        assert_eq!(w.issues[&id].checks_ok, None);
        preparation(&finish(
            &mut w,
            &id,
            ResultOf::Updated(Update {
                head: "feed".into(),
                previous: "cafe".into(),
                base: "beef".into(),
                ..Default::default()
            }),
        ));
        let mut failed = w.clone();
        finish(&mut failed, &id, check("feed", false));
        assert!(failed.issues[&id].pending_command().is_none());
        let step = started(&finish(&mut w, &id, check("feed", true)));
        assert_eq!(
            w.issues[&id].pending_command().unwrap().head.as_deref(),
            Some("feed")
        );
        w.apply(&moved(&id, "cafe"));
        assert_eq!(started(&w.missing().start), step);
        w.apply(&moved(&id, "feed"));
        preparation(&w.apply(&moved(&id, "fade")));
        let new = started(&finish(&mut w, &id, check("fade", true)));
        assert!(new > step);
        assert!(!w.steps[&(id, step)].is_open());
    }

    fn before_worktree_and_after_review() {
        let (mut w, id) = watch(
            "",
            &format!(
                "{RUN}[[stage]]\nname='merge'\nmerge=true\n[[stage]]\nname='deploy'\nrun='make deploy'"
            ),
            false,
        );
        ready(&mut w, &id, "cafe");
        w.apply(&checks(&id));
        let mut later = w.clone();
        let change = later.stage_move(&later.issues[&id], "deploy").unwrap();
        later.apply(&Event::StageMoved {
            issue: id.clone(),
            change: Box::new(change),
        });
        let refused = later.may_move(&later.issues[&id], "deploy");
        assert!(refused.unwrap_err().contains("already at deploy"));
        for target in ["merge", "integration"] {
            let mut jumped = w.clone();
            let event = jumped
                .check(
                    None,
                    &crate::Command::Move {
                        guard: crate::version::Guard::FORCE,
                        issue: id.clone(),
                        stage: target.into(),
                    },
                )
                .unwrap()
                .unwrap();
            let mut effects = jumped.apply(&event);
            if target == "integration" {
                let step = started(&effects);
                assert!(jumped.may_move(&jumped.issues[&id], target).is_err());
                effects.extend(jumped.apply(&done(&id, step, "cafe", 0)));
            }
            let loaded = World::from_loaded(jumped.objects(), jumped.catalog.clone());
            for world in [&jumped, &loaded] {
                let item = &world.issues[&id];
                assert_eq!(item.checks_ok, Some(true), "{target}");
                assert!(!item.review_ok, "{target}");
                assert_eq!(
                    item.move_wait(),
                    Some("waiting for review approval"),
                    "{target}"
                );
                assert!(world.merge_action(item).is_none(), "{target}");
                effects.extend(world.missing().start);
            }
            assert_eq!(
                effects
                    .iter()
                    .filter(|e| matches!(e, Effect::Merge { .. } | Effect::RunMergeCheck { .. }))
                    .count(),
                0,
                "{target}: {effects:?}"
            );
        }
        let review = w.issues[&id].active_review().unwrap();
        let out = w.apply_at(
            20,
            &Event::SeatReviewRecorded {
                issue: id.clone(),
                stage: review.stage.clone(),
                generation: review.generation,
                round: review.round,
                seat: review.seats[0].clone(),
                agent: None,
                verdict: crate::event::Verdict::Approve,
                failed: vec![],
                open: vec![],
                dispute: false,
                report: None,
            },
        );
        let n = started(&out);
        assert!(!out.iter().any(|e| matches!(e, Effect::Merge { .. })));
        let mut failed = w.clone();
        let mut failure = done(&id, n, "cafe", 2);
        if let Event::StageRunFinished { result, .. } = &mut failure {
            result.check = false;
        }
        failed.apply(&failure);
        assert_eq!(
            failed.place(&failed.issues[&id]).unwrap().stage,
            "implement"
        );
        assert!(failed.issues[&id].fix[0].contains("integration run at cafe"));
        assert_eq!(failed.issues[&id].send_backs, 1);
        assert!(
            w.apply_at(30, &done(&id, n, "cafe", 0))
                .contains(&Effect::Merge { issue: id.clone() })
        );
        assert_eq!(w.issues[&id].stage, Stage::Merging);
        assert_eq!(w.project_flow(&id.project).after_merge().len(), 1);
        let changed = w.apply(&moved(&id, "feed"));
        assert!(!changed.iter().any(|e| matches!(e, Effect::Merge { .. })));
        assert_eq!(w.issues[&id].active_review().unwrap().stage, "review");

        let (mut revised, id) = watch(&format!("{RUN}on_revise='plan'"), "", false);
        let n = started(&ready(&mut revised, &id, "bead"));
        revised.apply(&done(&id, n, "bead", 1));
        assert_eq!(revised.issues[&id].stage, Stage::Refining);
        assert_eq!(revised.issues[&id].send_backs, 1);
        assert_eq!(revised.place(&revised.issues[&id]).unwrap().stage, "plan");
        let (mut w, id) = watch("", "", false);
        let file = format!("{RUN}[[stage]]\nname='implement'\ncheckout='worktree'\n");
        w.apply(&Event::ProjectFileRead {
            project: id.project.clone(),
            commit: "fade".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), file)].into(),
        });
        let i = w.issues.get_mut(&id).unwrap();
        i.stage = Stage::Refining;
        i.flow = None;
        i.depends_on = vec![IssueId::new("watch", "13")];
        assert!(w.initial_command(&id, &mut Default::default()));
        let mut manual = w.clone();
        manual.issues.get_mut(&id).unwrap().depends_on.clear();
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&id, serde_json::Value::Null, 1)
        else {
            unreachable!()
        };
        workflow.runs = false;
        manual.workflows.insert(id.clone(), workflow);
        manual.apply(&Event::FolderAdded {
            folder: crate::ids::FolderId::new("watch-local"),
            project: id.project.clone(),
            machine: crate::ids::MachineId::new(crate::world::LOCAL),
            path: "/watch".into(),
            kind: crate::model::FolderKind::Main,
        });
        let request = manual.events(
            None,
            &crate::world::tests::named(&manual, &id, "integration"),
        );
        assert!(manual.issues[&id].pending_command().unwrap().step.is_none());
        started(&manual.apply(&request.unwrap()[0]));
        assert!(manual.issues[&id].pending_command().unwrap().head.is_none());
        let mut out = vec![];
        w.run_commands(1, &mut out);
        let n = started(&out);
        assert!(w.issues[&id].pending_command().unwrap().head.is_none());
        let mut blocked = w.clone();
        blocked.apply(&done(&id, n, "babe", 1));
        assert_eq!(blocked.stage_run_problems().len(), 1);
        assert!(
            !blocked
                .missing()
                .start
                .iter()
                .any(|e| matches!(e, Effect::RunStage { .. }))
        );
        w.apply(&done(&id, n, "babe", 0));
        assert_eq!(w.issues[&id].stage, Stage::Ready);
        assert_eq!(w.place(&w.issues[&id]).unwrap().stage, "implement");
    }
}
