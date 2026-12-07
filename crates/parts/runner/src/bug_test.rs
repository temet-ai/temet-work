//! The program that runs a plan's bug test in an issue's work folder at the
//! merge base and at the head of a review round's change, and how the runner
//! part reads what it prints ([`temet_work_core::Effect::RunBugTest`]).
//!
//! It runs on the folder's machine as `sh -c SCRIPT sh ARGS...`, like the
//! programs of [`crate::prepare`], and never harms the author's folder:
//!
//! 1. It takes a lock first, a directory under the folder's git dir holding
//!    its pid (`mkdir`, as macOS has no `flock` command). A lock whose pid is
//!    alive is another run's: it touches nothing and says so.
//! 2. Holding the lock, it puts back a folder a run killed part way left at
//!    the merge base, from the marker that run left under the git dir.
//! 3. It runs only in a folder that is clean, untracked files counted, and at
//!    the head the ready read; it never forces over anything of the author's.
//! 4. It writes the marker (the branch or commit the folder is on), checks
//!    out the merge base, brings the test files the change adds or edits from
//!    the head (else every new test fails at the base), and runs the test;
//!    then checks out the head and runs it again; then puts the folder back on
//!    its branch and removes the marker and the lock. A trap does the same on
//!    exit and on HUP, INT and TERM.
//!
//! Each run of the test may take [`LIMIT`]; one that runs longer is ended and
//! counts as not run. The script prints, and always exits 0:
//!
//! | Line | Meaning |
//! |---|---|
//! | `notrun WHY` | the test ran at neither commit, for `WHY` |
//! | `failed WHAT` | a step of [`crate::prepare`]'s prelude failed: not run |
//! | `@@base OUTCOME` then `\| LINE`... | the run at the merge base: `passed`, `failed` or `notrun`, then its last lines |
//! | `@@head OUTCOME` then `\| LINE`... | the run at the head, the same way |
//! | `@@commits BASE HEAD` | the commits it ran at |
//! | `@@back yes` or `@@back no WHY` | whether the folder is back on its branch |

use std::time::Duration;

use temet_work_core::tests_changed::{BugRun, RunOutcome, TestRun, tail};

use crate::Program;

/// How long one run of the test may take before the script ends it. Two runs
/// and the checkouts fit in herdr-core's 600 s limit on a program
/// ([`WITHIN`]), so the script always gets to put the folder back.
pub const LIMIT: Duration = Duration::from_secs(270);

/// How long the whole program may run before its runner ends it.
pub const WITHIN: Duration = crate::prepare::WITHIN;

/// The shell functions both programs use, after [`crate::prepare::PRELUDE`]:
/// `notrun WHY` prints the verdict and exits; `lock` takes the lock or exits
/// saying who holds it; `restore` puts the folder back from the marker, when
/// there is one, setting `back` to `yes` or to why not; `unlock` removes the
/// lock.
const COMMON: &str = r#"notrun() {
	printf 'notrun %s\n' "$1"
	exit 0
}
path=$1
cd "$path" 2>/dev/null || notrun "cannot enter the work folder $path"
gitdir=$(git rev-parse --absolute-git-dir 2>/dev/null) || notrun "$path is not a git checkout"
lock=$gitdir/temet-work-bug-test.lock
marker=$gitdir/temet-work-bug-test
locked=
lock() {
	if ! mkdir "$lock" 2>/dev/null; then
		holder=$(cat "$lock/pid" 2>/dev/null || true)
		if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
			notrun "another bug test run (pid $holder) holds $path"
		fi
		rm -rf "$lock"
		mkdir "$lock" 2>/dev/null || notrun "cannot take the lock $lock"
	fi
	echo $$ >"$lock/pid"
	locked=1
}
unlock() {
	if [ -n "$locked" ]; then rm -rf "$lock"; locked=; fi
}
back=yes
restore() {
	[ -f "$marker" ] || return 0
	read -r kind ref <"$marker" || true
	case $kind in
	branch) out=$(git checkout --quiet --force "$ref" 2>&1) ;;
	*) out=$(git checkout --quiet --force --detach "$ref" 2>&1) ;;
	esac
	if [ $? -eq 0 ]; then
		rm -f "$marker"
		back=yes
	else
		back="git checkout --force $ref failed: $(printf '%s' "$out" | tail -n 1)"
	fi
}
"#;

/// Runs the bug test `$4` in the folder `$1` at the merge base `$3` (found from
/// the default branch when empty) and at the head `$2`, each run given `$5`
/// seconds.
const RUN: &str = r#"head=$2
base=$3
command=$4
limit=$5
echo "running the bug test in $path" >&2
# Only a run that holds the lock touches the folder on its way out.
finish() {
	if [ -n "$locked" ]; then
		restore
		unlock
	fi
}
trap finish EXIT
trap 'exit 1' HUP INT TERM
lock
# A run killed part way left the folder at the merge base: put it back first.
restore
[ "$back" = yes ] || notrun "the folder is left at the merge base by an earlier run and could not be put back: $back"
changed=$(git status --porcelain 2>&1) || notrun "git status failed in $path"
[ -z "$changed" ] || notrun "$path has uncommitted or untracked files; the bug test runs only in a clean folder"
now=$(git rev-parse HEAD 2>/dev/null) || notrun "$path has no commit checked out"
[ "$now" = "$head" ] || notrun "$path is at $now, not at the head $head the ready read"
if [ -z "$base" ]; then
	run "git fetch origin in $path" git fetch --quiet origin
	default_branch "$path"
	base=$(git merge-base "origin/$default" "$head" 2>/dev/null) ||
		notrun "the head $head shares no history with origin/$default"
fi
if ! git cat-file -e "$base^{commit}" 2>/dev/null; then
	git fetch --quiet origin 2>/dev/null || true
	git cat-file -e "$base^{commit}" 2>/dev/null || notrun "the merge base $base is not in $path"
fi
# The test files the change adds or edits, which go to the merge base with it:
# those temet_work_core::tests_changed::is_test_path accepts.
is_test() {
	case /$1 in
	*/tests/*) return 0 ;;
	esac
	case ${1##*/} in
	*_tests.rs | *_test.rs | *_test.py | conftest.py | test_*.py) return 0 ;;
	esac
	return 1
}
files=$(git diff --name-only --no-renames --diff-filter=AM "$base" "$head" 2>/dev/null) ||
	notrun "cannot list the files the change adds or edits"
branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null) || branch=
if [ -n "$branch" ]; then
	printf 'branch %s\n' "$branch" >"$marker"
else
	printf 'commit %s\n' "$head" >"$marker"
fi
out=$(git checkout --quiet --detach "$base" 2>&1) || {
	restore
	notrun "git checkout --detach $base failed: $(printf '%s' "$out" | tail -n 1)"
}
printf '%s\n' "$files" | while IFS= read -r f; do
	[ -n "$f" ] && is_test "$f" && git checkout --quiet "$head" -- "$f" 2>/dev/null
	true
done
# Runs the test once, as the run at $1, printing its outcome and last lines.
attempt() {
	log=$(mktemp "${TMPDIR:-/tmp}/temet-work-bug-test.XXXXXX") || {
		printf '@@%s notrun\n| cannot make a file for its output\n' "$1"
		return 0
	}
	sh -c "$command" >"$log" 2>&1 </dev/null &
	pid=$!
	(
		trap 'kill $nap 2>/dev/null; exit 0' TERM
		sleep "$limit" &
		nap=$!
		wait $nap
		: >"$log.late"
		pkill -TERM -P "$pid" 2>/dev/null
		kill -TERM "$pid" 2>/dev/null
	) >/dev/null 2>&1 &
	watch=$!
	if wait "$pid"; then outcome=passed; else outcome=failed; fi
	kill -TERM "$watch" 2>/dev/null
	wait "$watch" 2>/dev/null
	if [ -f "$log.late" ]; then
		outcome=notrun
		printf 'it ran over its limit of %s s and was ended\n' "$limit" >>"$log"
		rm -f "$log.late"
	fi
	printf '@@%s %s\n' "$1" "$outcome"
	tail -n 30 "$log" | tail -c 4096 | sed 's/^/| /'
	rm -f "$log"
}
attempt base
out=$(git checkout --quiet --force --detach "$head" 2>&1)
if [ $? -eq 0 ]; then
	attempt head
else
	printf '@@head notrun\n| git checkout --detach %s failed: %s\n' "$head" "$(printf '%s' "$out" | tail -n 1)"
fi
restore
unlock
printf '@@commits %s %s\n' "$base" "$head"
if [ "$back" = yes ]; then echo "@@back yes"; else echo "@@back no $back"; fi
"#;

/// Puts the folder `$1` back from the marker a run left, under the lock: for
/// a run whose program ended before it could, as at its runner's time limit.
const RESTORE: &str = r#"echo "putting $path back after a bug test" >&2
trap unlock EXIT
trap 'exit 1' HUP INT TERM
lock
restore
unlock
if [ "$back" = yes ]; then echo "@@back yes"; else echo "@@back no $back"; fi
"#;

/// The program that runs `command` in the folder at `path` at the merge base
/// `base` (none: found from the default branch) and at `head`, each run given
/// `limit`.
pub fn run(path: &str, head: &str, base: Option<&str>, command: &str, limit: Duration) -> Program {
    let limit = format!("{:.3}", limit.as_secs_f64());
    crate::prepare::script(
        &format!("{COMMON}{RUN}"),
        &[path, head, base.unwrap_or(""), command, &limit],
        true,
    )
}

/// The program that puts the folder at `path` back from a run's marker.
pub fn restore(path: &str) -> Program {
    crate::prepare::script(&format!("{COMMON}{RESTORE}"), &[path], true)
}

/// What the program that runs a bug test printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    /// The run at the merge base.
    pub at_base: TestRun,
    /// The run at the head.
    pub at_head: TestRun,
    /// The merge base and head it ran at, when it got that far.
    pub commits: Option<(String, String)>,
    /// Whether the folder was put back on its branch: `Ok` when it was, or
    /// needed nothing, else why not.
    pub back: Result<(), String>,
}

impl Said {
    /// The bug run for `command`, with the commits it ran at, or `base` and
    /// `head` when it did not get that far. A folder not put back is said in
    /// both runs' text.
    pub fn bug_run(self, command: &str, base: &str, head: &str) -> BugRun {
        let (base, head) = self
            .commits
            .unwrap_or_else(|| (base.to_string(), head.to_string()));
        let mut run = BugRun {
            command: command.to_string(),
            base,
            head,
            at_base: self.at_base,
            at_head: self.at_head,
        };
        if let Err(why) = self.back {
            let line = format!("\nThe work folder was not put back on its branch: {why}");
            run.at_head.tail.push_str(&line);
        }
        run
    }
}

/// Reads what the program that runs a bug test printed; `None` when it
/// printed nothing it says.
pub fn said(stdout: &str) -> Option<Said> {
    let mut at_base: Option<TestRun> = None;
    let mut at_head: Option<TestRun> = None;
    let mut commits = None;
    let mut back: Option<Result<(), String>> = None;
    // The run whose lines follow.
    let mut current: Option<(bool, RunOutcome, Vec<String>)> = None;
    let finish = |current: &mut Option<(bool, RunOutcome, Vec<String>)>,
                  at_base: &mut Option<TestRun>,
                  at_head: &mut Option<TestRun>| {
        if let Some((is_base, outcome, lines)) = current.take() {
            let run = TestRun {
                outcome,
                tail: tail(&lines.join("\n")),
            };
            if is_base {
                *at_base = Some(run);
            } else {
                *at_head = Some(run);
            }
        }
    };
    for line in stdout.lines() {
        if let Some(text) = line
            .strip_prefix("| ")
            .or_else(|| (line == "|").then_some(""))
        {
            if let Some((.., lines)) = current.as_mut() {
                lines.push(text.to_string());
            }
            continue;
        }
        finish(&mut current, &mut at_base, &mut at_head);
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "notrun" | "failed" => {
                let why = if word == "failed" {
                    format!("{rest} (a step before the test failed)")
                } else {
                    rest.to_string()
                };
                return Some(Said {
                    at_base: TestRun::not_run(why.clone()),
                    at_head: TestRun::not_run(why),
                    commits: None,
                    back: Ok(()),
                });
            }
            "@@base" | "@@head" => {
                let outcome = match rest.trim() {
                    "passed" => RunOutcome::Passed,
                    "failed" => RunOutcome::Failed,
                    _ => RunOutcome::NotRun,
                };
                current = Some((word == "@@base", outcome, Vec::new()));
            }
            "@@commits" => {
                let mut ids = rest.split_whitespace();
                if let (Some(b), Some(h)) = (ids.next(), ids.next()) {
                    commits = Some((b.to_string(), h.to_string()));
                }
            }
            "@@back" => {
                back = Some(match rest.split_once(' ') {
                    None if rest.trim() == "yes" => Ok(()),
                    Some(("no", why)) => Err(why.to_string()),
                    _ => Err(rest.to_string()),
                });
            }
            _ => {}
        }
    }
    finish(&mut current, &mut at_base, &mut at_head);
    let back = back?;
    let missing = || TestRun::not_run("the program printed no result for this run");
    Some(Said {
        at_base: at_base.unwrap_or_else(missing),
        at_head: at_head.unwrap_or_else(missing),
        commits,
        back,
    })
}

/// What the program that puts a folder back printed: `Ok` when it is back
/// or needed nothing, else why not; `None` when it printed nothing it says.
pub fn said_back(stdout: &str) -> Option<Result<(), String>> {
    let line = stdout.lines().find(|l| {
        l.starts_with("@@back ") || l.starts_with("notrun ") || l.starts_with("failed ")
    })?;
    let (word, rest) = line.split_once(' ')?;
    Some(match word {
        "@@back" if rest.trim() == "yes" => Ok(()),
        "@@back" => Err(rest.strip_prefix("no ").unwrap_or(rest).to_string()),
        _ => Err(rest.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_runs_their_tails_the_commits_and_whether_the_folder_is_back() {
        let out = "@@base failed\n| the bell rang at noon\n|\n@@head passed\n| rang\n\
                   @@commits b0 c0\n@@back yes\n";
        assert_eq!(
            said(out),
            Some(Said {
                at_base: TestRun {
                    outcome: RunOutcome::Failed,
                    tail: "the bell rang at noon".into(),
                },
                at_head: TestRun {
                    outcome: RunOutcome::Passed,
                    tail: "rang".into(),
                },
                commits: Some(("b0".into(), "c0".into())),
                back: Ok(()),
            })
        );
    }

    #[test]
    fn a_run_that_did_not_start_is_not_run_at_both_commits() {
        let refused = said("notrun /wt has uncommitted or untracked files\n").expect("read");
        assert_eq!(refused.at_base.outcome, RunOutcome::NotRun);
        assert_eq!(
            refused.at_head.tail,
            "/wt has uncommitted or untracked files"
        );
        assert_eq!(said("Cloning...\n"), None);
    }

    #[test]
    fn a_folder_not_put_back_is_said_in_the_bug_run() {
        let out =
            "@@base failed\n| a\n@@head passed\n| b\n@@commits b0 c0\n@@back no git said no\n";
        let run = said(out).expect("read").bug_run("make test", "", "");
        assert!(run.shows_bug());
        assert_eq!(
            run.at_head.tail,
            "b\nThe work folder was not put back on its branch: git said no"
        );
        assert_eq!(said_back("@@back yes\n"), Some(Ok(())));
        assert_eq!(
            said_back("@@back no it is held\n"),
            Some(Err("it is held".into()))
        );
    }
}
