//! How the runner part runs an eval case's tests ([`Effect::RunCase`]): the bug test's
//! program ([`crate::bug_test`]) in the case worktree `<worktrees>/cases-<project>`, at
//! the case's base and merged head, ending in one [`Event::CaseRan`].

use temet_work_world::cases::{self, CASE_WITHIN, Case};
use temet_work_world::ids::{MachineId, ProjectId};
use temet_work_world::model::{FolderKind, Role};
use temet_work_world::settings::Scope;
use temet_work_world::tests_changed::BugRun;
use temet_work_world::{Event, Outcome, World};

use crate::{Called, Program, RunnerError, Runners, bug_test};

/// Makes the case worktree `$1` of the checkout `$6` when it is missing. Runs
/// before [`bug_test::COMMON`], which enters it.
const MAKE: &str = r#"case_path=$1
checkout=$6
if ! worktree_of "$case_path" "$checkout"; then
	if [ -e "$case_path" ] || [ -L "$case_path" ]; then
		fail "$case_path is there and is not a worktree of $checkout; a case runs only in its own worktree"
	fi
	echo "making the case worktree $case_path of $checkout" >&2
	parent=$(dirname "$case_path")
	run "mkdir -p $parent" mkdir -p "$parent"
	run "git -C $checkout worktree prune" git -C "$checkout" worktree prune
	run "git -C $checkout worktree add --detach $case_path" git -C "$checkout" worktree add --detach "$case_path"
fi
"#;

/// Fetches the default branch and the pull request ref `$pull_ref`, then puts
/// the worktree at the head, with no untracked file but the ignored ones. Runs
/// after [`bug_test::HOLD`], holding the lock.
const CHECKOUT: &str = r#"default_branch "$path"
fetched=$(git fetch --quiet origin "$default" "$pull_ref" 2>&1) ||
	git cat-file -e "$head^{commit}" 2>/dev/null ||
	notrun "git fetch origin $default $pull_ref failed in $path: $(printf '%s' "$fetched" | tail -n 1)"
git cat-file -e "$head^{commit}" 2>/dev/null || notrun "the head $head is not in $pull_ref of origin"
out=$(git checkout --quiet --force --detach "$head" 2>&1) ||
	notrun "git checkout --detach $head failed in $path: $(printf '%s' "$out" | tail -n 1)"
out=$(git clean -fdq 2>&1) || notrun "git clean -fd failed in $path: $(printf '%s' "$out" | tail -n 1)"
"#;

/// The program that runs `case`'s command in the case worktree at `path` of
/// the checkout at `checkout`, at its base and at its head (fetched with its
/// pull request ref), each run given `limit`, the command told its test paths.
pub fn program(path: &str, checkout: &str, case: &Case, limit: std::time::Duration) -> Program {
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    let var = cases::TESTS_VAR;
    let start = format!(
        "head=$2\nbase=$3\ncommand=$4\nlimit=$5\npull_ref=$7\n{var}=$8\nexport {var}\n\
         echo \"running the case tests in $path\" >&2\n"
    );
    let limit = format!("{:.3}", limit.as_secs_f64());
    crate::prepare::script(
        &format!(
            "{MAKE}{}{start}{}{CHECKOUT}{}",
            bug_test::COMMON,
            bug_test::HOLD,
            bug_test::RUN
        ),
        &[
            path,
            &text(&case.head),
            &text(&case.base),
            &text(&case.command),
            &limit,
            checkout,
            &text(&case.pull_ref),
            &case.tests.join("\n"),
        ],
        true,
    )
}

/// The case worktree of `project` under the worktrees folder `worktrees`.
pub fn worktree(worktrees: &str, project: &ProjectId) -> String {
    format!("{}/cases-{project}", worktrees.trim_end_matches('/'))
}

/// A run of a case's tests in its case worktree at `path` on `machine` that
/// came back.
#[derive(Clone)]
pub(crate) struct CaseTested {
    project: ProjectId,
    key: String,
    command: String,
    base: String,
    head: String,
    runner: usize,
    machine: MachineId,
    path: String,
    /// The checkout the case worktree is a worktree of, whose lock the run
    /// holds.
    checkout: String,
    result: Result<String, RunnerError>,
}

/// Reports the case's run.
fn ran(project: &ProjectId, key: &str, run: BugRun) -> Outcome {
    Outcome::Done {
        events: vec![Event::CaseRan {
            project: project.clone(),
            key: key.to_string(),
            run,
        }],
        effects: Vec::new(),
    }
}

impl Runners {
    /// Runs the tests of case `key` of `project` ([`Effect::RunCase`]) in the project's
    /// case worktree, on its first work folder's machine, in work. One that cannot run
    /// is reported not run at once; one whose run is running is left.
    pub(crate) fn run_case(&mut self, world: &World, project: &ProjectId, key: &str) -> Outcome {
        let id = (project.clone(), key.to_string());
        if self.cases.contains(&id) {
            return Outcome::done();
        }
        let case = world.cases.get(&id);
        let text = |v: Option<&String>| v.cloned().unwrap_or_default();
        let command = text(case.and_then(|c| c.command.as_ref()));
        let base = text(case.and_then(|c| c.base.as_ref()));
        let head = text(case.and_then(|c| c.head.as_ref()));
        let not_run = |why: &str| {
            eprintln!("case not run: {key} of {project}: {why}");
            ran(project, key, BugRun::not_run(&command, &base, &head, why))
        };
        let Some(case) = case else {
            return not_run("there is no such case");
        };
        if case.finished() {
            return not_run("the case is finished");
        }
        let missing = [
            (command.is_empty(), "no test command"),
            (base.is_empty(), "no base commit"),
            (head.is_empty(), "no head commit"),
            (case.pull_ref.is_none(), "no pull request ref"),
            (case.tests.is_empty(), "no test files"),
        ];
        if let Some((_, what)) = missing.iter().find(|(gone, _)| *gone) {
            return not_run(&format!("the case has {what}"));
        }
        let Some(folder) = world.folders.values().find(|f| &f.project == project) else {
            return not_run("the project has no work folder");
        };
        let checkout = match &folder.kind {
            FolderKind::Worktree { checkout } => checkout.clone(),
            FolderKind::Main | FolderKind::Clone => folder.path.clone(),
        };
        let Some(worktrees) = world.worktrees.as_ref() else {
            return not_run("the daemon names no worktrees folder for the case worktree");
        };
        let path = worktree(&worktrees.to_string_lossy(), project);
        let runner = match self.pick(world, &Scope::Project(project.clone()), Role::Author) {
            Ok(r) => r,
            Err(e) => return not_run(&e),
        };
        let limit = self.bug_test_limit.unwrap_or(bug_test::LIMIT);
        let program = program(&path, &checkout, case, limit);
        self.cases.insert(id);
        let machine = world.case_machine(project);
        let done = CaseTested {
            project: project.clone(),
            key: key.to_string(),
            command,
            base,
            head,
            runner,
            machine: machine.clone(),
            path,
            checkout: checkout.clone(),
            result: Ok(String::new()),
        };
        let lost = done.clone();
        let work = self.git_work(
            runner,
            &machine,
            Some(&checkout),
            move |held, on| {
                Called::CaseTested(CaseTested {
                    result: held.exec_within(on, &program, CASE_WITHIN),
                    ..done
                })
            },
            move |e| {
                Called::CaseTested(CaseTested {
                    result: Err(e),
                    ..lost
                })
            },
        );
        Outcome::later(work)
    }

    /// Takes in a case's run that came back: reported with what it found. One
    /// whose program ended badly may have left the worktree at the base: it is
    /// put back first, and the case reported not run once that is done.
    pub(crate) fn after_case(&mut self, tested: CaseTested) -> Outcome {
        let said = tested.result.as_deref().ok().and_then(bug_test::said);
        let Some(said) = said else {
            let why = match &tested.result {
                Ok(_) => "its program printed no result".to_string(),
                Err(e) => format!("its program could not run to its end: {e}"),
            };
            let program = bug_test::restore(&tested.path);
            let (done, lost) = (tested.clone(), tested.clone());
            let (why_done, why_lost) = (why.clone(), why);
            let work = self.git_work(
                tested.runner,
                &tested.machine,
                Some(&tested.checkout),
                move |held, on| Called::CaseRestored {
                    tested: done,
                    why: why_done,
                    result: held.exec_within(on, &program, bug_test::WITHIN),
                },
                move |e| Called::CaseRestored {
                    tested: lost,
                    why: why_lost,
                    result: Err(e),
                },
            );
            return Outcome::later(work);
        };
        self.cases
            .remove(&(tested.project.clone(), tested.key.clone()));
        let run = said.bug_run(&tested.command, &tested.base, &tested.head);
        eprintln!(
            "case ran: {} of {} in {}{}: {}",
            tested.key,
            tested.project,
            tested.path,
            self.reach.place(&tested.machine),
            match cases::judge(&run) {
                Ok(()) => "kept".to_string(),
                Err(r) => r.reason(),
            }
        );
        ran(&tested.project, &tested.key, run)
    }

    /// Takes in the putting back of a case worktree after its program ended
    /// badly for `why`: the case is reported not run, saying whether the
    /// worktree is back.
    pub(crate) fn after_case_restore(
        &mut self,
        tested: CaseTested,
        why: &str,
        result: Result<String, RunnerError>,
    ) -> Outcome {
        self.cases
            .remove(&(tested.project.clone(), tested.key.clone()));
        let back = match result {
            Ok(out) => bug_test::said_back(&out)
                .unwrap_or_else(|| Err("the program that puts it back printed no result".into())),
            Err(e) => Err(e.to_string()),
        };
        let why = match back {
            Ok(()) => format!("{why}; the case worktree is back at the head"),
            Err(e) => format!("{why}; the case worktree was not put back: {e}"),
        };
        eprintln!("case not run: {} of {}: {why}", tested.key, tested.project);
        ran(
            &tested.project,
            &tested.key,
            BugRun::not_run(&tested.command, &tested.base, &tested.head, &why),
        )
    }
}
