//! Execution of project commands in dedicated worktrees at merged commits.

use crate::{Called, Program, RunnerError, Runners};
use std::time::Duration;
use temet_work_core::ids::ProjectId;
use temet_work_core::model::Role;
use temet_work_core::settings::Scope;
use temet_work_core::{Event, Outcome, World};

pub(crate) const COMMAND: &str = r#"check=
matches_result() {
    [ "$1" = "$key" ] || { [ "$kind" = after-merge ] && [ "$TEMET_WORK_LEGACY" = 1 ] && [ "$1" = "$commit" ]; }
}
begin_command() {
    kind=$1
    key=$2
    result=$gitdir/$kind-result
    if [ "$kind" = merge-check ] || [ "$kind" = stage-check ]; then result=$result-$key; fi
    if [ -f "$result" ] && matches_result "$(head -n 1 "$result")"; then
        tail -n +2 "$result"
        exit 0
    fi
    lock=$gitdir/$kind-running
    if ! mkdir "$lock" 2>/dev/null; then
        holder=$(cat "$lock/pid" 2>/dev/null || true)
        [ -n "$holder" ] || fail "an earlier $kind command may still be running"
        kill -0 "$holder" 2>/dev/null && fail "an earlier $kind command is still running"
        previous=$(cat "$lock/commit" 2>/dev/null || true)
        printf '%s\ncommand interrupted before its result was recorded\n@@%s-exit 1\n' "$previous" "$kind" >"$result.tmp" &&
            mv "$result.tmp" "$result" || fail 'cannot save the interrupted command result'
        rm -rf "$lock"
        if matches_result "$previous"; then tail -n +2 "$result"; exit 0; fi
        mkdir "$lock" 2>/dev/null || fail "another $kind command took the worktree"
    fi
    echo $$ >"$lock/pid"
    printf '%s\n' "$key" >"$lock/commit"
    trap 'rm -rf "$lock"' EXIT
    trap 'exit 1' HUP INT TERM
    log=$gitdir/$kind-output
}
save_result() {
    if [ "$kind" = stage-check ] && { [ "$(git rev-parse HEAD)" != "$commit" ] || ! git diff --quiet HEAD --; }; then
        printf '@@dirty The worktree changed during the check. Commit and push the intended changes.\n'
        return
    fi
    {
        printf '%s\n' "$key"
        if [ "$kind" = stage-run ]; then
            tail -n 40 "$log" | tail -c 16384
            printf '\n@@stage-run-head %s\n@@stage-run-step %s' "$commit" "$step"
        else
            tail -n 30 "$log" | tail -c 4096
        fi
        printf '\n@@%s-exit %s\n' "$kind" "$code"
    } >"$result.tmp"
    mv "$result.tmp" "$result" || fail 'cannot save the command result'
    tail -n +2 "$result"
}
run_one() {
    late=$gitdir/$kind-timeout
    rm -f "$late" "$lock/done" "$lock/sleep"
    if command -v ionice >/dev/null 2>&1; then
        nice -n 19 ionice -c 3 sh -c "$command" sh "$commit" "$@" >>"$log" 2>&1 </dev/null &
    else
        nice -n 19 sh -c "$command" sh "$commit" "$@" >>"$log" 2>&1 </dev/null &
    fi
    pid=$!
    (
        sleep "$limit" &
        echo $! >"$lock/sleep"
        wait $!
        if [ -d "$lock" ] && [ ! -f "$lock/done" ]; then
            : >"$late"
            pkill -KILL -P "$pid" 2>/dev/null || true
            kill -KILL "$pid" 2>/dev/null || true
        fi
    ) >/dev/null 2>&1 &
    watch=$!
    wait "$pid"
    code=$?
    : >"$lock/done"
    sleeper=$(cat "$lock/sleep" 2>/dev/null || true)
    [ -z "$sleeper" ] || kill "$sleeper" 2>/dev/null || true
    kill "$watch" 2>/dev/null || true
    wait "$watch" 2>/dev/null || true
    if [ -f "$late" ]; then
        printf '\ncommand timed out after %s seconds\n' "$limit" >>"$log"
        code=124
    fi
}
run_command() {
    step=run
    : >"$log" || fail 'cannot write the command output'
    run_one "$@"
    if [ "$code" = 0 ] && [ -n "$check" ]; then
        step=check
        command=$check
        run_one "$@"
    fi
    save_result
}
"#;

const SCRIPT: &str = r#"checkout=$1
path=$2
commit=$3
command=$4
limit=$5
check=$6
[ -n "$commit" ] || fail 'the merge commit is unknown'
exclude_worktrees "$checkout" "$(dirname "$path")"
run 'fetch the merged commit' git -C "$checkout" fetch --quiet origin
if ! worktree_of "$checkout" "$path"; then
    [ ! -e "$path" ] || fail 'the after-merge path is not a worktree of this checkout'
    run 'make the after-merge worktree' git -C "$checkout" worktree add --quiet --detach "$path" "$commit"
fi
cd "$path" || fail 'cannot enter the after-merge worktree'
gitdir=$(git rev-parse --absolute-git-dir) || fail 'cannot find the worktree metadata'
begin_command after-merge "$TEMET_WORK_RUN"
run 'checkout the merged commit' git checkout --quiet --force --detach "$commit"
run 'clean the after-merge worktree' git clean -fdq
run_command
"#;

fn program(
    project: &str,
    checkout: &str,
    path: &str,
    commit: &str,
    key: &str,
    run: &temet_work_core::flow::Run,
) -> Program {
    let mut program = crate::prepare::script(
        &format!("{COMMAND}{SCRIPT}"),
        &[
            checkout,
            path,
            commit,
            &run.command,
            &run.timeout_minutes.saturating_mul(60).to_string(),
            run.check.as_deref().unwrap_or_default(),
        ],
        true,
    );
    program.env.extend([
        ("TEMET_WORK_PROJECT".to_string(), project.to_string()),
        ("TEMET_WORK_RUN".to_string(), key.to_string()),
        ("TEMET_WORK_COMMIT".to_string(), commit.to_string()),
    ]);
    program
}

pub(crate) fn result(result: Result<String, RunnerError>) -> (bool, String) {
    match result {
        Ok(text) => match text.rsplit_once("\n@@after-merge-exit ") {
            Some((tail, code)) if code.trim() == "0" => {
                (true, temet_work_core::tests_changed::tail(tail))
            }
            Some((tail, code)) => (
                false,
                temet_work_core::tests_changed::tail(&format!("{tail}\nExit: {}", code.trim())),
            ),
            None => (false, temet_work_core::tests_changed::tail(&text)),
        },
        Err(error) => (
            false,
            temet_work_core::tests_changed::tail(&error.to_string()),
        ),
    }
}

pub(crate) fn limit(run: &temet_work_core::flow::Run) -> Duration {
    Duration::from_secs(
        run.timeout_minutes
            .saturating_mul(if run.check.is_some() { 120 } else { 60 })
            .saturating_add(600),
    )
}

impl Runners {
    pub(crate) fn run_after_merge(&mut self, world: &World, project: &ProjectId) -> Outcome {
        let Some(q) = world.projects.get(project).map(|p| &p.after_merge) else {
            return Outcome::done();
        };
        if !world.decides(&temet_work_core::Stream::Project(project.clone()))
            || self.after_merges.iter().any(|(p, _)| p == project)
        {
            return Outcome::done();
        }
        let Some(run) = q.running.as_ref() else {
            return Outcome::done();
        };
        let key = q.execution_key(project).expect("running command");
        let commit = run.commit.clone();
        let failed = |why: String| Outcome::Done {
            events: vec![Event::AfterMergeRan {
                key: Some(key.clone()),
                project: project.clone(),
                commit: commit.clone(),
                passed: false,
                tail: temet_work_core::tests_changed::tail(&why),
            }],
            effects: Vec::new(),
        };
        let runner = match self.pick(world, &Scope::Project(project.clone()), Role::Author) {
            Ok(runner) => runner,
            Err(why) => return failed(why),
        };
        let n = q.slot();
        let Some(command) = run.commands.get(n) else {
            return failed(format!("no after-merge command at position {n}"));
        };
        let Some(checkout) = world.checkout_on(project, &command.on) else {
            return failed(format!("no checkout for {project} on {}", command.on));
        };
        let path = format!(
            "{}/after-merge-{n}",
            world.worktrees_root(project, &checkout.path)
        );
        let legacy = q.active_stage().is_none();
        let result_key = if legacy { run.key() } else { key.clone() };
        let mut program = program(
            &project.to_string(),
            &checkout.path,
            &path,
            &commit,
            &result_key,
            command,
        );
        program
            .env
            .push(("TEMET_WORK_LEGACY".into(), u8::from(legacy).to_string()));
        let machine = command.on.clone();
        let timeout = limit(command);
        self.after_merges.insert((project.clone(), key.clone()));
        let held = std::sync::Arc::clone(&self.adapters[runner].runner);
        let project = project.clone();
        let lost = (project.clone(), commit.clone(), key.clone());
        Outcome::later(temet_work_core::Work::blocking_or(
            move || Called::AfterMerge {
                key,
                project,
                commit,
                result: held.exec_within(
                    (machine.0 != temet_work_core::world::LOCAL).then_some(machine.0.as_str()),
                    &program,
                    timeout,
                ),
            },
            move |why| Called::AfterMerge {
                key: lost.2,
                project: lost.0,
                commit: lost.1,
                result: Err(crate::panicked(why)),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Call, FakeRunner};
    use std::collections::BTreeSet;
    use temet_work_core::ids::{FolderId, MachineId};
    use temet_work_core::model::FolderKind;
    use temet_work_core::{Effect, Part, Work};

    fn world() -> (World, ProjectId) {
        let mut w = World::default();
        let p = ProjectId::new("watch");
        w.apply(&Event::ProjectAdded {
            project: p.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("watch"),
            project: p.clone(),
            machine: MachineId::new("morpork"),
            path: "/srv/watch".into(),
            kind: FolderKind::Main,
        });
        w.projects.get_mut(&p).expect("project").after_merge.running =
            Some(temet_work_core::after_merge::Run {
                commit: "c0ffee".into(),
                issues: BTreeSet::new(),
                commands: vec![temet_work_core::flow::Run {
                    command: "make deploy".into(),
                    on: MachineId::new("morpork"),
                    timeout_minutes: 1,
                    check: None,
                }],
            });
        (w, p)
    }

    fn work(out: Outcome) -> Work {
        match out {
            Outcome::Later { work, .. } => work,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn after_merge_exec_is_deduplicated_until_the_result_and_failures_are_reported() {
        let (mut w, p) = world();
        let fake = FakeRunner::default().prints("-c", "deployed\n@@after-merge-exit 0\n");
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let effect = Effect::RunAfterMerge { project: p.clone() };
        let mut waiting = w.clone();
        waiting.projects.get_mut(&p).unwrap().after_merge.running = None;
        assert_eq!(part.carry_out(&effect, &waiting, 0), Outcome::done());
        w.claims = Some(Default::default());
        assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
        assert!(calls.lock().unwrap().is_empty());
        w.claims = None;
        let first = work(part.carry_out(&effect, &w, 0));
        for _ in 0..5 {
            assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
        }
        let result = first.wait();
        for _ in 0..5 {
            assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
        }
        {
            let calls = calls.lock().expect("calls");
            assert_eq!(calls.len(), 1);
            let Call::Exec { machine, program } = &calls[0] else {
                panic!("exec")
            };
            assert_eq!(machine.as_deref(), Some("morpork"));
            assert!(program.argv.iter().any(|a| a == "c0ffee"));
            assert!(
                program
                    .argv
                    .iter()
                    .any(|a| a == "/srv/watch/.claude/worktrees/after-merge-0")
            );
            assert!(program.argv[2].contains("nice -n 19"));
            assert!(program.argv[2].contains("ionice -c 3"));
            assert!(program.argv[2].contains("sh -c \"$command\" sh \"$commit\""));
        }
        let Outcome::Done { events, .. } = part.settled(result, &w, 0) else {
            panic!("missing result")
        };
        assert!(matches!(
            events.as_slice(),
            [Event::AfterMergeRan {
                passed: true,
                key: Some(_),
                ..
            }]
        ));
        let mut done = World::from_loaded(w.objects(), Default::default());
        done.apply(&events[0]);
        assert!(done.apply(&events[0]).is_empty());
        assert_eq!(part.carry_out(&effect, &done, 1), Outcome::done());
        assert_eq!(calls.lock().unwrap().len(), 1);
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("watch-local"),
            project: p.clone(),
            machine: MachineId::new(temet_work_core::world::LOCAL),
            path: "/watch".into(),
            kind: FolderKind::Main,
        });
        let flow = temet_work_core::flow::parse(
            "[[stage]]\nname='merge'\nmerge=true\n[[stage]]\nname='deploy'\nrun='make deploy'\ncheck='make verify'\ntimeout_minutes=1",
        ).unwrap();
        let run = w
            .projects
            .get_mut(&p)
            .unwrap()
            .after_merge
            .running
            .as_mut()
            .unwrap();
        let remote = run.commands[0].clone();
        run.commands = flow.after_merge();
        run.commands.push(remote);
        assert!(w.apply(&events[0]).is_empty());
        let next = work(part.carry_out(&effect, &w, 0)).wait();
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 2);
            let Call::Exec { machine, program } = &calls[1] else {
                panic!("exec")
            };
            assert_eq!(machine, &None);
            assert_eq!(
                program.argv[6..10],
                ["c0ffee", "make deploy", "60", "make verify"]
            );
            assert_eq!(fake.limits()[1].as_secs(), 720);
        }
        let Outcome::Done { events, .. } = part.settled(next, &w, 0) else {
            panic!("first command")
        };
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(w.apply(&events[0]), std::slice::from_ref(&effect));
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&events[0]).is_empty());
        let next = work(part.carry_out(&effect, &w, 0)).wait();
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert!(
                matches!(&calls[2], Call::Exec { machine:Some(machine), program }
                if machine=="morpork" && program.argv.iter().any(|s| s=="make deploy")
                  && program.argv.iter().any(|s| s.ends_with("/after-merge-1")))
            );
        }
        let Outcome::Done { events: last, .. } = part.settled(next, &w, 0) else {
            panic!("last command")
        };
        assert_ne!(last, events);
        let mut done = w.clone();
        done.apply(&last[0]);
        assert_eq!(part.carry_out(&effect, &done, 0), Outcome::done());
        let mut missing = w.clone();
        missing.folders.clear();
        assert!(
            matches!(part.carry_out(&effect,&missing,0), Outcome::Done{events,..}
            if matches!(events.as_slice(), [Event::AfterMergeRan{key:Some(key),passed:false,tail,..}]
                if tail.contains("no checkout") && Some(key)==missing.projects[&p].after_merge.execution_key(&p).as_ref()))
        );
        let late = work(part.carry_out(&effect, &w, 0)).lose("interrupted".into());
        assert_eq!(part.settled(late, &done, 0), Outcome::done());
        let lost = work(part.carry_out(&effect, &w, 0)).lose("never started".into());
        let Outcome::Done { events, .. } = part.settled(lost, &w, 0) else {
            panic!("lost command")
        };
        assert!(
            matches!(events.as_slice(),[Event::AfterMergeRan {passed:false,key:Some(key),tail,..}]
            if tail.contains("never started") && Some(key)==w.projects[&p].after_merge.execution_key(&p).as_ref())
        );
        assert_eq!(calls.lock().unwrap().len(), 3);
        for (code, why) in [
            (9, "failed run"),
            (7, "failed check"),
            (124, "command timed out"),
        ] {
            let output = format!("{why}\n@@after-merge-exit {code}\n");
            let (passed, tail) = super::result(Ok(output));
            assert!(!passed && tail.contains(why) && tail.contains(&format!("Exit: {code}")));
        }
        for (count, why) in [(4, "command timed out"), (5, "machine was lost")] {
            let _ = fake.clone().exec_fails(RunnerError::Other(why.into()));
            let result = work(part.carry_out(&effect, &w, 0)).wait();
            assert_eq!(calls.lock().unwrap().len(), count);
            assert!(
                matches!(part.settled(result, &w, 0), Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::AfterMergeRan { passed: false, tail, .. }] if tail.contains(why)))
            );
        }
    }
}
