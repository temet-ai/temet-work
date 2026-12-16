//! Check a reviewed head in a detached worktree based on the current default branch.

use crate::{Called, PREPARE_AGAIN_MS, RunnerError, Runners, remember_failure};
use std::time::Duration;
use temet_work_world::ids::{IssueId, ProjectId};
use temet_work_world::model::Role;
use temet_work_world::settings::Scope;
use temet_work_world::tests_changed::tail;
use temet_work_world::{Event, Outcome, Work, World};

const SCRIPT: &str = r#"checkout=$1
path=$2
commit=$3
command=$4
limit=$5
issue=$6
case "$commit" in ''|*[!0-9a-f]*) fail 'the pull request head is unknown' ;; esac
exclude_worktrees "$checkout" "$(dirname "$path")"
run 'fetch the default branch and pull request branches' git -C "$checkout" fetch --quiet origin \
    '+HEAD:refs/temet-work/merge-check' '+refs/heads/*:refs/remotes/origin/*'
main=$(git -C "$checkout" rev-parse --verify refs/temet-work/merge-check) || fail 'cannot read the default branch'
if ! git -C "$checkout" cat-file -e "$commit^{commit}" 2>/dev/null; then
    run 'fetch the pull request head' git -C "$checkout" fetch --quiet origin "$commit"
fi
[ "$(git -C "$checkout" rev-parse --verify "$commit^{commit}")" = "$commit" ] || fail 'cannot verify the pull request head'
[ ! -L "$path" ] && [ ! -d "$path/.git" ] || fail 'the merge-check path must be a linked worktree'
if ! worktree_of "$checkout" "$path"; then
    [ ! -e "$path" ] || fail 'the merge-check path is not a worktree of this checkout'
    run 'make the merge-check worktree' git -C "$checkout" worktree add --quiet --detach "$path" "$main"
fi
cd "$path" || fail 'cannot enter the merge-check worktree'
if git symbolic-ref -q HEAD >/dev/null; then fail 'the merge-check worktree is on a branch'; fi
gitdir=$(git rev-parse --absolute-git-dir) || fail 'cannot find the worktree metadata'
key=$(printf '%s\n' "$issue" "$commit" "$main" "$command" "$limit" "$7" | git hash-object --stdin) || fail 'cannot identify the merge check'
printf '@@merge-check-main %s\n' "$main"
begin_command merge-check "$key"
run 'check out the default branch' git checkout --quiet --force --detach "$main"
run 'clean the merge-check worktree' git clean -fdq
if ! git -c user.name=temet-work -c user.email=temet-work@example.invalid merge --ff --no-edit --no-gpg-sign --no-verify "$commit" >"$log" 2>&1; then
    [ -n "$(git ls-files -u)" ] || fail 'cannot merge the pull request head' "$(tail -n 20 "$log")"
    code=1
    save_result
    exit 0
fi
run_command "$main"
"#;

pub(crate) type CheckKey = (IssueId, ProjectId, String, u32, u32);

impl Runners {
    pub(crate) fn run_merge_check(
        &mut self,
        world: &World,
        issue: &IssueId,
        repo: &ProjectId,
        now_ms: u64,
    ) -> Outcome {
        let Some(check) = world
            .projects
            .get(repo)
            .and_then(|p| p.merge_check.as_ref())
            .filter(|c| c.issue == *issue && c.main.is_none())
        else {
            return Outcome::done();
        };
        if !world.decides(&temet_work_world::Stream::Issue(issue.clone()))
            || self.merge_checks.contains(repo)
        {
            return Outcome::done();
        }
        let key = (
            issue.clone(),
            repo.clone(),
            check.head.clone(),
            check.execution,
            check.attempt,
        );
        if let Some(f) = self.merge_check_failures.get(&key)
            && now_ms < f.next(PREPARE_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let Some(run) = world.merge_command(issue, repo) else {
            return Outcome::done();
        };
        if check.head.is_empty() {
            return Outcome::Failed(format!("no pull request head for {issue} in {repo}"));
        }
        let Some(checkout) = world.checkout_on(repo, &run.on) else {
            return Outcome::Failed(format!("no checkout for {repo} on {}", run.on));
        };
        let runner = match self.pick(world, &Scope::Project(repo.clone()), Role::Author) {
            Ok(runner) => runner,
            Err(why) => return Outcome::Failed(why),
        };
        let path = format!("{}/merge-check", world.worktrees_root(repo, &checkout.path));
        let seconds = run.timeout_minutes.saturating_mul(60);
        let program = crate::prepare::script(
            &format!("{}{SCRIPT}", crate::after_merge::COMMAND),
            &[
                &checkout.path,
                &path,
                &check.head,
                &run.command,
                &seconds.to_string(),
                &issue.to_string(),
                &format!("{}:{}", check.execution, run.on),
            ],
            true,
        );
        let machine = match self.reach.host(&run.on) {
            Ok(machine) => machine,
            Err(why) => return Outcome::Failed(why),
        };
        let limit = Duration::from_secs(seconds.saturating_add(600));
        let held = std::sync::Arc::clone(&self.adapters[runner].runner);
        self.merge_checks.insert(repo.clone());
        let lost = key.clone();
        Outcome::later(Work::blocking_or(
            move || Called::MergeCheck {
                key,
                result: held.exec_within(machine.as_deref(), &program, limit),
            },
            move |why| Called::MergeCheck {
                key: lost,
                result: Err(crate::panicked(why)),
            },
        ))
    }

    pub(crate) fn merge_check_ran(
        &mut self,
        world: &World,
        key: CheckKey,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        let (issue, repo, head, execution, attempt) = &key;
        self.merge_checks.remove(repo);
        if !world.decides(&temet_work_world::Stream::Issue(issue.clone()))
            || !world
                .projects
                .get(repo)
                .and_then(|p| p.merge_check.as_ref())
                .is_some_and(|c| {
                    c.issue == *issue
                        && c.head == *head
                        && c.main.is_none()
                        && c.execution == *execution
                        && c.attempt == *attempt
                })
        {
            self.merge_check_failures.remove(&key);
            return Outcome::done();
        }
        let text = result.unwrap_or_else(|e| e.to_string());
        if let Some((main, output)) = text
            .strip_prefix("@@merge-check-main ")
            .and_then(|s| s.split_once('\n'))
            && let Some((output, code)) = output.rsplit_once("\n@@merge-check-exit ")
            && let Ok(code) = code.trim().parse::<i32>()
        {
            self.merge_check_failures.remove(&key);
            return Outcome::Done {
                events: vec![Event::MergeCheckRan {
                    execution: *execution,
                    attempt: *attempt,
                    issue: issue.clone(),
                    repo: repo.clone(),
                    head: head.clone(),
                    main: main.into(),
                    passed: code == 0,
                    tail: tail(output),
                }],
                effects: Vec::new(),
            };
        }
        let why = format!(
            "cannot prepare the merge check for {issue} in {repo}: {}",
            tail(&text)
        );
        remember_failure(&mut self.merge_check_failures, key, now_ms, &why);
        Outcome::Failed(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Call, FakeRunner};
    use temet_work_core::ids::{FolderId, MachineId};
    use temet_work_core::model::{FolderKind, Stage};
    use temet_work_core::{Effect, Part};

    #[test]
    fn merge_check_execs_once_until_main_moves_and_backs_off_on_setup_failure() {
        let issue = IssueId::new("watch", "12");
        let repo = issue.project.clone();
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: repo.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Ring the bell".into(),
            milestone: None,
            order: 1,
            depends_on: vec![],
            from_outside: false,
            closed: false,
        });
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("watch"),
            project: repo.clone(),
            machine: MachineId::new("morpork"),
            path: "/srv/watch".into(),
            kind: FolderKind::Main,
        });
        w.apply(&Event::IssueFlowsEnabled);
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = Stage::Merging;
        i.pulls.insert(repo.clone(), "57".into());
        i.heads.insert(repo.clone(), "feed".into());
        let edit = |stages, at_ms| Event::WorkflowSet {
            workflow: temet_work_core::model::IssueWorkflow {
                issue: issue.clone(),
                stages,
                at_ms,
                planned: false,
                runs: true,
                until: None,
                agents: Default::default(),
                agents_commit: None,
            },
        };
        let stages = serde_json::from_value(serde_json::json!([
            {"name":"land","merge":true,"check":"make check","on":"morpork","timeout_minutes":7}
        ]))
        .unwrap();
        let effects = w.apply(&edit(stages, 1));
        let effect = Effect::RunMergeCheck {
            issue: issue.clone(),
            repo: repo.clone(),
        };
        assert!(effects.contains(&effect));
        let fake = FakeRunner::default().prints(
            "-c",
            "@@merge-check-main c0\npassed\n@@merge-check-exit 0\n",
        );
        let calls = fake.calls();
        let runner = || {
            let mut part = Runners::default();
            part.add(Box::new(fake.clone()));
            part
        };
        let mut part = runner();
        w.claims = Some(Default::default());
        assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
        assert!(calls.lock().unwrap().is_empty());
        w.claims = None;
        let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
            panic!("missing check")
        };
        assert_eq!(part.carry_out(&effect, &w, 1), Outcome::done());
        w.apply(&edit(None, 2));
        let result = work.wait();
        assert_eq!(part.carry_out(&effect, &w, 2), Outcome::done());
        {
            let calls = calls.lock().unwrap();
            let [Call::Exec { machine, program }] = calls.as_slice() else {
                panic!("expected one exec")
            };
            assert_eq!(machine.as_deref(), Some("morpork"));
            assert_eq!(
                program.argv[5..],
                [
                    "/srv/watch/.claude/worktrees/merge-check",
                    "feed",
                    "make check",
                    "420",
                    "watch#12",
                    "1:morpork"
                ]
            );
            assert!(program.argv[2].contains("nice -n 19"));
            assert!(program.argv[2].contains("ionice -c 3"));
        }
        let Outcome::Done { events, .. } = part.settled(result, &w, 3) else {
            panic!("missing result")
        };
        assert!(
            matches!(&events[..], [Event::MergeCheckRan { passed: true, main, tail, .. }] if main == "c0" && tail == "passed")
        );
        w.apply(&events[0]);
        let mut part = runner();
        assert_eq!(part.carry_out(&effect, &w, 4), Outcome::done());
        assert_eq!(calls.lock().unwrap().len(), 1);
        w.apply(&Event::MainMovedBeforeMerge {
            issue,
            repo,
            main: "c1".into(),
        });
        assert!(w.apply(&events[0]).is_empty());
        let _ = fake.clone().prints("-c", "failed fetch");
        let call =
            |part: &mut Runners, now| temet_work_core::host::carry_out_here(part, &effect, &w, now);
        assert!(matches!(call(&mut part, 5), Outcome::Failed(why) if why.contains("failed fetch")));
        let due = part.due(&w, 6);
        assert!(due.next_ms.is_some_and(|at| at <= 5 + PREPARE_AGAIN_MS));
        assert!(matches!(call(&mut part, 6), Outcome::Failed(_)));
        assert_eq!(calls.lock().unwrap().len(), 2);
        let _ = fake.clone().prints(
            "-c",
            "@@merge-check-main c1\nlast line\n@@merge-check-exit 42\n",
        );
        assert!(
            matches!(call(&mut part, 5 + PREPARE_AGAIN_MS), Outcome::Done { events, .. }
            if matches!(&events[..], [Event::MergeCheckRan { passed: false, main, tail, .. }] if main == "c1" && tail == "last line"))
        );
        assert_eq!(calls.lock().unwrap().len(), 3);
    }
}
