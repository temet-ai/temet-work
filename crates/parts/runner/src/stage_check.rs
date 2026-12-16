//! Run one queued worktree operation and retry setup failures with backoff.

use crate::{Called, PREPARE_AGAIN_MS, RunnerError, Runners, remember_failure};
use std::time::Duration;
use temet_work_world::ids::{IssueId, ProjectId};
use temet_work_world::model::{FolderKind, Role};
use temet_work_world::settings::Scope;
use temet_work_world::stage_check::{Action, ResultOf};
use temet_work_world::tests_changed::tail;
use temet_work_world::{Event, Outcome, World};

const SCRIPT: &str = r#"cd "$1" || fail 'cannot enter the issue worktree'
command=$2
limit=$3
expected=$4
commit=$(git rev-parse --verify HEAD) || fail 'cannot read the issue commit'
gitdir=$(git rev-parse --absolute-git-dir) || fail 'cannot find the worktree metadata'
key=$(printf '%s\n' "$commit" "$command" | git hash-object --stdin) || fail 'cannot identify the stage check'
printf '@@stage-head %s\n' "$commit"
if [ -n "$expected" ] && [ "$commit" != "$expected" ]; then
    printf '@@dirty HEAD differs from the submitted commit %s. Reconcile and push the issue branch.\n' "$expected"
    exit 0
fi
if ! git diff --quiet HEAD --; then
    printf '@@dirty Commit your tracked changes and push before running the stage check.\n'
    exit 0
fi
begin_command stage-check "$key"
run_command
"#;

pub fn program(
    path: &str,
    command: &str,
    seconds: u64,
    expected: &str,
) -> temet_work_world::launch::Program {
    crate::prepare::script(
        &format!("{}{SCRIPT}", crate::after_merge::COMMAND),
        &[path, command, &seconds.to_string(), expected],
        true,
    )
}

fn read(output: &str) -> Option<ResultOf> {
    let (head, text) = output.strip_prefix("@@stage-head ")?.split_once('\n')?;
    if let Some(reason) = text
        .strip_prefix("@@dirty ")
        .filter(|s| s.trim_end().lines().count() == 1)
    {
        return Some(ResultOf::Dirty {
            reason: reason.trim_end().into(),
        });
    }
    let (log, code) = text.rsplit_once("\n@@stage-check-exit ")?;
    let passed = code.trim().parse::<i32>().ok()? == 0;
    Some(ResultOf::Checked {
        commit: head.into(),
        passed,
        tail: if passed { String::new() } else { tail(log) },
    })
}

pub(crate) type Key = (IssueId, ProjectId, u64);

fn action<'a>(world: &'a World, key: &Key) -> Option<&'a temet_work_world::stage_check::Job> {
    let i = world.issues.get(&key.0)?;
    let job = i.preparing()?;
    (i.preparation.sequence == key.2 && job.repo == key.1).then_some(job)
}

impl Runners {
    pub(crate) fn prepare_review(&mut self, world: &World, key: Key, now_ms: u64) -> Outcome {
        let Some(job) = action(world, &key) else {
            return Outcome::done();
        };
        if self.stage_work.contains(&key) {
            return Outcome::done();
        }
        if let Some(f) = self.stage_failures.get(&key)
            && now_ms < f.next(PREPARE_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let (issue, repo, _) = &key;
        let i = &world.issues[issue];
        let Some(folder) = world.stage_folder(i, repo) else {
            return Outcome::Failed(format!("no issue worktree for {issue} in {repo}"));
        };
        let runner = match self.pick(world, &Scope::Task(issue.clone()), Role::Author) {
            Ok(index) => index,
            Err(why) => return Outcome::Failed(why),
        };
        let checkout = match &folder.kind {
            FolderKind::Worktree { checkout } => checkout.as_str(),
            _ => folder.work_path(),
        };
        let expected = &job.head;
        let (program, limit) = match &job.action {
            Action::Rebase { branch } => (
                crate::rebase::program(folder.work_path(), branch, expected),
                crate::prepare::WITHIN,
            ),
            Action::Check { run, .. } => {
                let seconds = run.timeout_minutes.saturating_mul(60);
                (
                    program(folder.work_path(), &run.command, seconds, expected),
                    Duration::from_secs(seconds.saturating_add(60)),
                )
            }
        };
        self.stage_work.insert(key.clone());
        let lost = key.clone();
        Outcome::later(self.git_work(
            runner,
            &folder.machine,
            Some(checkout),
            move |runner, machine| Called::StageWork {
                key,
                result: runner.exec_within(machine, &program, limit),
            },
            move |e| Called::StageWork {
                key: lost,
                result: Err(e),
            },
        ))
    }

    pub(crate) fn stage_work_ran(
        &mut self,
        world: &World,
        key: Key,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        self.stage_work.remove(&key);
        let Some(job) = action(world, &key) else {
            self.stage_failures.remove(&key);
            return Outcome::done();
        };
        let parsed = result.as_ref().ok().and_then(|text| match &job.action {
            Action::Rebase { .. } => crate::rebase::read(text),
            Action::Check { .. } => read(text),
        });
        if let Some(result) = parsed {
            self.stage_failures.remove(&key);
            let (issue, repo, sequence) = key;
            return Outcome::Done {
                events: vec![Event::ReviewWorkFinished {
                    issue,
                    repo,
                    sequence,
                    result: Box::new(result),
                }],
                effects: Vec::new(),
            };
        }
        let text = result.unwrap_or_else(|e| e.to_string());
        let why = format!(
            "cannot prepare {} for review in {}: {}",
            key.0,
            key.1,
            tail(&text)
        );
        remember_failure(&mut self.stage_failures, key, now_ms, &why);
        Outcome::Failed(why)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use temet_work_core::Commands as _;

    use super::*;
    use crate::fake::{Call, FakeRunner};
    use temet_work_core::ids::{AgentId, FolderId, GroupId, MachineId};
    use temet_work_core::model::Stage;
    use temet_work_core::{Command, Effect, Part};

    pub(crate) fn ready(project: &str, stages: &str) -> (World, IssueId, Vec<Effect>) {
        let id = IssueId::new("watch", "12");
        let repo = id.project.clone();
        let folder = FolderId::new("f1");
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: repo.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        let file = format!(
            "[project]\n{project}\n[[stage]]\nname='implement'\ncheckout='worktree'\n{stages}\n[[stage]]\nname='review'\nreviewers=['vimes']"
        );
        w.apply(&Event::ProjectFileRead {
            project: repo.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.into(), file)].into(),
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Repair the clock".into(),
            milestone: None,
            order: 1,
            depends_on: vec![],
            from_outside: false,
            closed: false,
        });
        w.apply(&Event::FolderAdded {
            folder: folder.clone(),
            project: repo,
            machine: MachineId::new("morpork"),
            path: "/work/watch".into(),
            kind: FolderKind::Worktree {
                checkout: "/watch".into(),
            },
        });
        let i = w.issues.get_mut(&id).unwrap();
        i.folder = Some(folder.clone());
        i.stage = Stage::Working;
        let author = AgentId::new("author-1");
        w.apply(&Event::AgentStarted {
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(id.clone()),
            machine: MachineId::new("morpork"),
            folder: Some(folder),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        let events = w
            .events(
                Some(&author),
                &Command::Ready {
                    issue: id.clone(),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: vec![],
                },
            )
            .unwrap();
        let out = events.iter().flat_map(|e| w.apply(e)).collect();
        (w, id, out)
    }

    pub(crate) fn once(w: &mut World, out: &[Effect], stdout: &str) -> (Vec<Effect>, Vec<String>) {
        let fake = FakeRunner::default().prints("-c", stdout);
        let calls = fake.calls();
        let mut runners = Runners::default();
        runners.add(Box::new(fake));
        let job = out
            .iter()
            .find(|e| matches!(e, Effect::PrepareReview { .. }))
            .expect("one job");
        let Outcome::Later { work, .. } = runners.carry_out(job, w, 0) else {
            panic!("missing job")
        };
        assert_eq!(runners.carry_out(job, w, 1), Outcome::done());
        let Outcome::Done { events, .. } = runners.settled(work.wait(), w, 2) else {
            panic!("invalid job result")
        };
        let effects = events.iter().flat_map(|e| w.apply(e)).collect();
        assert_eq!(runners.carry_out(job, w, 3), Outcome::done());
        let calls = calls.lock().unwrap();
        let [Call::Exec { machine, program }] = calls.as_slice() else {
            panic!("expected one exec")
        };
        assert_eq!(machine.as_deref(), Some("morpork"));
        (effects, program.argv.clone())
    }

    #[test]
    fn stage_check_exec_runs_once_per_commit_and_reports_tail() {
        let (mut w, id, out) = ready(
            "rebase_before_review=false",
            "check='make test'\ntimeout_minutes=7",
        );
        let mut fail = w.clone();
        let (_, argv) = once(
            &mut w,
            &out,
            "@@stage-head cafe\nall good\n@@stage-check-exit 0\n",
        );
        assert_eq!(argv[4..], ["/work/watch", "make test", "420", ""]);
        assert_eq!(w.issues[&id].stage, Stage::InReview { round: 1 });
        assert!(!w.issues[&id].preparation.pending());
        let log = format!(
            "@@stage-head cafe\nold\n{}bell failed\n@@stage-check-exit 1\n",
            "...\n".repeat(50)
        );
        once(&mut fail, &out, &log);
        let point = &fail.issues[&id].fix[0];
        assert!(
            point.contains("bell failed") && !point.contains("old"),
            "{point}"
        );
        let (w, _, jobs) = ready("rebase_before_review=false", "check='make test'");
        let fake = FakeRunner::default().exec_fails(RunnerError::Other("offline".into()));
        let calls = fake.calls();
        let mut runners = Runners::default();
        runners.add(Box::new(fake));
        let job = jobs
            .iter()
            .find(|e| matches!(e, Effect::PrepareReview { .. }))
            .unwrap();
        for now in [0, 1, PREPARE_AGAIN_MS - 1] {
            assert!(matches!(
                temet_work_core::host::carry_out_here(&mut runners, job, &w, now),
                Outcome::Failed(_)
            ));
        }
        assert_eq!(calls.lock().unwrap().len(), 1);
    }
}
