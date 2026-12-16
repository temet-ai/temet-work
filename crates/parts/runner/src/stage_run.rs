//! Run a command in a detached worktree shared by visits to one flow stage.

use crate::{Called, RunnerError, Runners, START_AGAIN_MS, remember_failure};
use temet_work_world::corpus::hash_of;
use temet_work_world::ids::IssueId;
use temet_work_world::model::Role;
use temet_work_world::settings::Scope;
use temet_work_world::stage_run::{Pending, Report};
use temet_work_world::tests_changed::{RUN_TAIL_BYTES, RUN_TAIL_LINES, tail, tail_lines};
use temet_work_world::{Event, Outcome, World};

pub(crate) type Key = (IssueId, u32);
pub(crate) fn pending<'a>(w: &'a World, key: &Key) -> Option<&'a Pending> {
    w.issues
        .get(&key.0)?
        .pending_command()
        .filter(|c| c.step == Some(key.1) && c.problem.is_none())
}

fn name(stage: &str) -> String {
    let safe = stage
        .chars()
        .take(72)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    if safe == stage {
        return safe;
    }
    let token = hash_of(stage.as_bytes());
    format!("{safe}-{}", &token[..12])
}

fn program(checkout: &str, path: &str, key: &Key, job: &Pending) -> crate::Program {
    let fingerprint = hash_of(format!("{key:?}:{job:?}").as_bytes());
    let mut p = crate::prepare::script(
        &format!(
            "{}{}",
            crate::after_merge::COMMAND,
            include_str!("stage_run.sh")
        ),
        &[
            checkout,
            path,
            job.head.as_deref().unwrap_or_default(),
            &job.run.command,
            &job.run.timeout_minutes.saturating_mul(60).to_string(),
            job.run.check.as_deref().unwrap_or_default(),
            &fingerprint,
        ],
        true,
    );
    p.env.extend([
        ("TEMET_WORK_PROJECT".to_string(), key.0.project.to_string()),
        ("TEMET_WORK_ISSUE".to_string(), key.0.to_string()),
        ("TEMET_WORK_STAGE".to_string(), job.stage.clone()),
    ]);
    p
}

fn report(text: &str, job: &Pending) -> Option<Report> {
    let (body, status) = text.trim_end().rsplit_once("\n@@stage-run-exit ")?;
    let exit = status.parse::<i32>().ok()?;
    let (output, commit, check) =
        if let Some((body, step)) = body.rsplit_once("\n@@stage-run-step ") {
            let (output, head) = body.rsplit_once("\n@@stage-run-head ")?;
            if job.head.as_deref().is_some_and(|expected| expected != head) || head.is_empty() {
                return None;
            }
            (
                output,
                head,
                match step {
                    "check" => true,
                    "run" => false,
                    _ => return None,
                },
            )
        } else if exit != 0 && body.trim() == "command interrupted before its result was recorded" {
            (body, job.head.as_deref().unwrap_or("default branch"), false)
        } else {
            return None;
        };
    Some(Report {
        exit,
        commit: commit.into(),
        check,
        tail: tail_lines(output, RUN_TAIL_LINES, RUN_TAIL_BYTES),
    })
}

impl Runners {
    pub(crate) fn run_stage(&mut self, w: &World, key: Key, now_ms: u64) -> Outcome {
        let Some(job) = pending(w, &key) else {
            return Outcome::done();
        };
        if self.stage_runs.contains(&key) {
            return Outcome::done();
        }
        if let Some(f) = self.run_failures.get(&key)
            && now_ms < f.next(START_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let project = &key.0.project;
        let machine = &job.run.on;
        let Some(checkout) = w.checkout_on(project, machine) else {
            let why = format!("no checkout for {project} on {machine}");
            remember_failure(&mut self.run_failures, key, now_ms, &why);
            return Outcome::Failed(why);
        };
        let runner = match self.pick(w, &Scope::Task(key.0.clone()), Role::Author) {
            Ok(index) => index,
            Err(why) => {
                remember_failure(&mut self.run_failures, key, now_ms, &why);
                return Outcome::Failed(why);
            }
        };
        let path = format!(
            "{}/run-{}",
            w.worktrees_root(project, &checkout.path),
            name(&job.stage)
        );
        let p = program(&checkout.path, &path, &key, job);
        let limit = crate::after_merge::limit(&job.run);
        self.stage_runs.insert(key.clone());
        let lost = key.clone();
        Outcome::later(self.git_work(
            runner,
            machine,
            Some(&path),
            move |runner, on| Called::StageRun {
                key,
                result: runner.exec_within(on, &p, limit),
            },
            move |e| Called::StageRun {
                key: lost,
                result: Err(e),
            },
        ))
    }

    pub(crate) fn stage_ran(
        &mut self,
        w: &World,
        key: Key,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        self.stage_runs.remove(&key);
        let Some(job) = pending(w, &key) else {
            self.run_failures.remove(&key);
            return Outcome::done();
        };
        if let Some(result) = result.as_ref().ok().and_then(|s| report(s, job)) {
            self.run_failures.remove(&key);
            return Outcome::Done {
                events: vec![Event::StageRunFinished {
                    issue: key.0,
                    step: key.1,
                    result,
                }],
                effects: Vec::new(),
            };
        }
        let why = format!(
            "cannot run {} of {}: {}",
            job.stage,
            key.0,
            tail(&result.unwrap_or_else(|e| e.to_string()))
        );
        remember_failure(&mut self.run_failures, key, now_ms, &why);
        Outcome::Failed(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Call, FakeRunner};
    use temet_work_core::host::carry_out_here;
    use temet_work_core::ids::{FolderId, MachineId};
    use temet_work_core::model::FolderKind;
    use temet_work_core::{Effect, Part};

    #[test]
    fn stage_run_defaults_to_daemon_machine_runs_once_per_head_and_chains_check() {
        for (on, expected) in [("", None), ("on='morpork'", Some("morpork"))] {
            let stages = format!(
                "[[stage]]\nname='integration'\nrun='make'\ncheck='make verify'\ntimeout_minutes=7\n{on}"
            );
            let (mut w, id, submitted) =
                crate::stage_check::tests::ready("rebase_before_review=false", &stages);
            assert!(
                !submitted
                    .iter()
                    .any(|e| matches!(e, Effect::RunStage { .. }))
            );
            w.apply(&Event::FolderAdded {
                folder: FolderId::new("watch-local"),
                project: id.project.clone(),
                machine: MachineId::new(temet_work_core::world::LOCAL),
                path: "/watch".into(),
                kind: FolderKind::Main,
            });
            let fake = FakeRunner::default();
            let calls = fake.calls();
            let mut part = Runners::default();
            part.add(Box::new(fake.clone()));
            assert_eq!(
                part.carry_out(
                    &Effect::RunStage {
                        issue: id.clone(),
                        step: 0
                    },
                    &w,
                    0
                ),
                Outcome::done()
            );
            assert!(calls.lock().unwrap().is_empty());
            for (index, head) in ["cafe", "feed"].into_iter().enumerate() {
                let effects = w.apply(&Event::PullHead {
                    issue: id.clone(),
                    repo: id.project.clone(),
                    number: "57".into(),
                    head: head.into(),
                });
                let job = effects
                    .iter()
                    .find(|e| matches!(e, Effect::RunStage { .. }))
                    .expect("run");
                let machine = w.start_machine(job).unwrap();
                w.slots.insert(
                    machine.clone(),
                    temet_work_core::machine::Limits {
                        commands: Some(1),
                        sessions: Some(w.slots_in_use(&machine) + 1),
                        ..Default::default()
                    },
                );
                let mut other = temet_work_core::capacity::Slot {
                    machine: machine.clone(),
                    owner: temet_work_core::Stream::Global,
                    command: true,
                    job: "guild check".into(),
                };
                w.active_slots.insert(other.clone());
                assert_eq!(part.carry_out(job, &w, 0), Outcome::done());
                assert_eq!(calls.lock().unwrap().len(), index);
                assert!(w.slot_free(&machine));
                w.active_slots.clear();
                other.command = false;
                w.active_slots.insert(other);
                assert!(!w.slot_free(&machine));
                for (code, which) in [(9, "run"), (7, "check"), (124, "run")] {
                    let text = format!(
                        "lamp failed\n@@stage-run-head {head}\n@@stage-run-step {which}\n@@stage-run-exit {code}\n"
                    );
                    let report = report(&text, w.issues[&id].pending_command().unwrap()).unwrap();
                    assert_eq!(
                        (report.exit, report.check, report.tail.as_str()),
                        (code, which == "check", "lamp failed")
                    );
                }
                let output = format!(
                    "checked\n@@stage-run-head {head}\n@@stage-run-step check\n@@stage-run-exit 0\n"
                );
                let _ = fake.clone().prints("-c", &output);
                let Outcome::Later { work, .. } = part.carry_out(job, &w, 0) else {
                    panic!("run")
                };
                assert_eq!(part.carry_out(job, &w, 1), Outcome::done());
                let recovered = World::from_loaded(w.objects(), Default::default());
                assert_eq!(part.carry_out(job, &recovered, 1), Outcome::done());
                let result = work.wait();
                assert_eq!(part.carry_out(job, &w, 2), Outcome::done());
                let Outcome::Done { events, .. } = part.settled(result, &w, 3) else {
                    panic!("result")
                };
                assert!(
                    matches!(events.as_slice(), [Event::StageRunFinished { result, .. }] if result.check && result.commit == head)
                );
                if index == 0 {
                    let mut retry = Runners::default();
                    let offline =
                        FakeRunner::default().exec_fails(RunnerError::Other("offline".into()));
                    retry.add(Box::new(offline.clone()));
                    for now in [0, 1, START_AGAIN_MS - 1] {
                        assert!(matches!(
                            carry_out_here(&mut retry, job, &w, now),
                            Outcome::Failed(_)
                        ));
                    }
                    assert_eq!(offline.calls().lock().unwrap().len(), 1);
                    assert!(retry.retry_problems().any(|s| s.contains("offline")));
                    let _ = offline.clone().exec_works().prints("-c", &output);
                    assert!(
                        matches!(carry_out_here(&mut retry, job, &w, START_AGAIN_MS), Outcome::Done { events, .. } if events.len() == 1)
                    );
                    assert_eq!(offline.calls().lock().unwrap().len(), 2);
                    assert!(retry.run_failures.is_empty());
                }
                w.active_slots.clear();
                w.apply(&events[0]);
                assert_eq!(part.carry_out(job, &w, 4), Outcome::done());
                let calls = calls.lock().unwrap();
                assert_eq!(calls.len(), index + 1);
                let Call::Exec { machine, program } = &calls[index] else {
                    panic!("exec")
                };
                assert_eq!(machine.as_deref(), expected);
                assert_eq!(program.argv[6..10], [head, "make", "420", "make verify"]);
                assert!(program.argv[2].contains("nice -n 19"));
                assert!(program.argv[2].contains("ionice -c 3"));
                assert_eq!(fake.limits()[index].as_secs(), 1440);
            }
        }
    }
}
