//! The programs that make a work folder ready for an issue's author, and a
//! project's readers' folder ready for its next reader, switch a main folder back
//! after a merge and remove a worktree, and how the runner part reads their verdicts.

use std::time::Duration;

use crate::Program;

/// How long one of these programs, a fetch and the project's setup, may run
/// before its runner ends it.
pub const WITHIN: Duration = Duration::from_secs(600);

/// How many of the last lines a failed step printed its problem names.
pub const LAST_LINES: usize = 5;

/// The shell functions every script uses: `run`, `default_branch`,
/// `uncommitted`, `worktree_of`, and `remove_folder`, which removes a folder
/// only under the resolved worktrees folder.
const PRELUDE: &str = r#"set -u
fail() {
	printf 'failed %s\n' "$1"
	if [ -n "${2:-}" ]; then printf '%s\n' "$2" | tail -n 20; fi
	exit 0
}
run() {
	what=$1
	shift
	out=$("$@" 2>&1) || fail "$what exited $?" "$out"
}
branch_available() {
	run "git worktree list in $1" git -C "$1" -c core.quotePath=false worktree list --porcelain
	wt=
	while IFS= read -r line; do
		case $line in
		"worktree "*) wt=${line#worktree } ;;
		"branch refs/heads/$2")
			holder=$(cd -P -- "$wt" 2>/dev/null && pwd) || continue
			[ "$holder" != "$3" ] || continue
			printf 'held %s %s\n' "$2" "$holder"
			exit 0
			;;
		esac
	done <<EOF
$out
EOF
}
fetch_origin() {
	out=$(LC_ALL=C git -C "$1" fetch --quiet origin 2>&1) && return 0
	what="git fetch origin in $1 exited $?"
	lock=$(printf '%s\n' "$out" | sed -n "s/.*Unable to create '\(.*\.lock\)': File exists.*/\1/p" | head -n 1)
	if [ -z "$lock" ]; then
		ref=$(printf '%s\n' "$out" | sed -n 's/.*fetching ref \(refs\/[^ ]*\) failed: reference already exists.*/\1/p' | head -n 1)
		[ -n "$ref" ] || fail "$what" "$out"
		common=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir) || fail "$what" "$out"
		lock=$common/$ref.lock
		[ -f "$lock" ] || fail "$what" "$out"
	fi
	if [ -f "$lock" ] && [ -n "$(find "$lock" -mmin +1 -print 2>/dev/null)" ]; then
		fail "$what (stale ref lock)" "$out"
	fi
	printf 'ref_lock %s\n%s\n%s\n' "$what" "$out" "ref lock: $lock"
	exit 0
}
default_branch() {
	ref=$(git -C "$1" symbolic-ref --quiet --short refs/remotes/origin/HEAD) || {
		run "git remote set-head origin --auto in $1" git -C "$1" remote set-head origin --auto
		ref=$(git -C "$1" symbolic-ref --quiet --short refs/remotes/origin/HEAD) ||
			fail "origin/HEAD names no branch in $1 after git remote set-head origin --auto"
	}
	default=${ref#origin/}
}
uncommitted() {
	changed=$(git -C "$1" status --porcelain 2>/dev/null) || {
		run "git status in $1" git -C "$1" status --porcelain
		changed=$out
	}
	count=0
	[ -z "$changed" ] || count=$(printf '%s\n' "$changed" | wc -l | tr -d ' ')
}
worktree_of() {
	[ -e "$1/.git" ] && [ -e "$2/.git" ] || return 1
	mine=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 1
	theirs=$(git -C "$2" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 1
	mine=$(cd -P -- "$mine" 2>/dev/null && pwd) || return 1
	theirs=$(cd -P -- "$theirs" 2>/dev/null && pwd) || return 1
	[ "$mine" = "$theirs" ]
}
remove_folder() {
	[ -e "$1" ] || [ -L "$1" ] || return 0
	[ -n "$2" ] || fail "refusing to remove $1: the daemon names no worktrees folder"
	case $1 in
	*/) fail "refusing to remove $1: it ends in a slash" ;;
	esac
	if [ -L "$1" ]; then fail "refusing to remove $1: it is a symbolic link"; fi
	base=$(basename -- "$1")
	case $base in
	. | ..) fail "refusing to remove $1" ;;
	esac
	root=$(cd -P -- "$2" 2>/dev/null && pwd) ||
		fail "refusing to remove $1: the worktrees folder $2 is not there"
	parent=$(cd -P -- "$(dirname -- "$1")" 2>/dev/null && pwd) ||
		fail "refusing to remove $1: its folder cannot be entered"
	case $parent/ in
	"$root"/ | "$root"/?*) ;;
	*) fail "refusing to remove $1: it does not lie under the worktrees folder $2" ;;
	esac
	run "rm -rf $1" rm -rf -- "$parent/$base"
}
exclude_worktrees() {
	case $2 in
	*..*) ;;
	"$1"/?*)
		common=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) ||
			fail "git rev-parse --git-common-dir in $1 found no git folder"
		line=/${2#"$1"/}/
		mkdir -p "$common/info" && touch "$common/info/exclude" || fail "cannot write $common/info/exclude"
		grep -qxF -- "$line" "$common/info/exclude" || printf '%s\n' "$line" >>"$common/info/exclude"
		;;
	esac
}
"#;

/// `copy_instructions CHECKOUT PATH`: mirrors into `PATH` the checkout's
/// instruction files that git ignores in `PATH` and neither folder tracks, and
/// lists them in `temet-work-instructions` in `PATH`'s git folder.
const COPY_INSTRUCTIONS: &str = r#"is_instruction() {
	case $1 in
	CLAUDE.md | CLAUDE.local.md | AGENTS.md) return 0 ;;
	*/../* | ../* | */..) return 1 ;;
	.claude/rules/?* | .claude/agents/?* | .claude/skills/?* | .claude/commands/?*) return 0 ;;
	esac
	return 1
}
copy_instructions() {
	ci_from=$1
	ci_to=$2
	ci_git=$(git -C "$ci_to" rev-parse --absolute-git-dir 2>/dev/null) ||
		fail "git rev-parse --absolute-git-dir in $ci_to found no git folder"
	ci_record=$ci_git/temet-work-instructions
	ci_tracked=$ci_git/temet-work-tracked
	ci_paths='CLAUDE.md CLAUDE.local.md AGENTS.md .claude/rules .claude/agents .claude/skills .claude/commands'
	# shellcheck disable=SC2086
	run "git ls-files in $ci_from" git -C "$ci_from" -c core.quotePath=false ls-files -- $ci_paths
	ci_theirs=$out
	# shellcheck disable=SC2086
	run "git ls-files in $ci_to" git -C "$ci_to" -c core.quotePath=false ls-files -- $ci_paths
	printf '%s\n%s\n' "$ci_theirs" "$out" >"$ci_tracked" || fail "cannot write $ci_tracked"
	ci_wanted=$(cd "$ci_from" 2>/dev/null && {
		for f in CLAUDE.md CLAUDE.local.md AGENTS.md; do
			if [ -f "$f" ] || [ -L "$f" ]; then printf '%s\n' "$f"; fi
		done
		for d in .claude/rules .claude/agents .claude/skills .claude/commands; do
			if [ -d "$d" ]; then find -H "$d" \( -type f -o -type l \) -print; fi
		done
	} | grep -vxF -f "$ci_tracked" | git -C "$ci_to" -c core.quotePath=false check-ignore --stdin)
	if [ -f "$ci_record" ]; then
		while IFS= read -r f; do
			[ -n "$f" ] && is_instruction "$f" || continue
			if printf '%s\n' "$ci_wanted" | grep -qxF -- "$f"; then continue; fi
			if grep -qxF -- "$f" "$ci_tracked"; then continue; fi
			if [ -L "$ci_to/$f" ] || [ -f "$ci_to/$f" ]; then
				run "rm $ci_to/$f" rm -f -- "$ci_to/$f"
			fi
			d=$(dirname "$f")
			while [ "$d" != . ] && [ "$d" != .claude ] && rmdir "$ci_to/$d" 2>/dev/null; do
				d=$(dirname "$d")
			done
		done <"$ci_record"
	fi
	: >"$ci_record" || fail "cannot write $ci_record"
	while IFS= read -r f; do
		[ -n "$f" ] && is_instruction "$f" || continue
		if [ -d "$ci_to/$f" ] && [ ! -L "$ci_to/$f" ]; then continue; fi
		if [ -L "$ci_from/$f" ]; then
			if [ -L "$ci_to/$f" ] && [ "$(readlink "$ci_to/$f")" = "$(readlink "$ci_from/$f")" ]; then
				printf '%s\n' "$f" >>"$ci_record"
				continue
			fi
		elif [ ! -L "$ci_to/$f" ] && cmp -s "$ci_from/$f" "$ci_to/$f"; then
			printf '%s\n' "$f" >>"$ci_record"
			continue
		fi
		run "mkdir -p for $ci_to/$f" mkdir -p -- "$(dirname "$ci_to/$f")"
		run "rm $ci_to/$f" rm -f -- "$ci_to/$f"
		run "cp $ci_from/$f to $ci_to/$f" cp -P -- "$ci_from/$f" "$ci_to/$f"
		printf '%s\n' "$f" >>"$ci_record"
	done <<EOF
$ci_wanted
EOF
	rm -f -- "$ci_tracked"
}
"#;

/// Makes `$2` a worktree of the checkout `$1` (removing anything else there
/// within `$3`, kept out of `git status`), detached at the fetched default
/// head, clean but for ignored files, then copies in the instruction files.
const WORKTREE: &str = r#"checkout=$1
path=$2
worktrees=$3
echo "preparing the worktree $path of $checkout" >&2
if ! worktree_of "$path" "$checkout"; then
	remove_folder "$path" "$worktrees"
	parent=$(dirname "$path")
	run "mkdir -p $parent" mkdir -p "$parent"
	run "git -C $checkout worktree prune" git -C "$checkout" worktree prune
	run "git -C $checkout worktree add --detach $path" git -C "$checkout" worktree add --detach "$path"
fi
fetch_origin "$path"
default_branch "$path"
run "git checkout --detach origin/$default in $path" git -C "$path" checkout --quiet --detach --force "origin/$default"
run "git reset --hard origin/$default in $path" git -C "$path" reset --quiet --hard "origin/$default"
run "git clean -fd in $path" git -C "$path" clean -fdq
exclude_worktrees "$checkout" "$worktrees"
copy_instructions "$checkout" "$path"
echo "done $(git -C "$path" rev-parse HEAD 2>/dev/null)"
"#;

pub(super) const IDENTITY: &str = r#"identity() {
    log=$(git -C "$1" rev-parse --path-format=absolute --git-path "logs/refs/heads/$2") || return 1
    [ -f "$log" ] && [ ! -L "$log" ] || return 1
    IFS= read -r birth < "$log" || return 1
    case $birth in 0000000000000000000000000000000000000000*) ;; *) return 1;; esac
    printf '%s\n%s\n' "$3" "$birth" | git -C "$1" hash-object --stdin
}
"#;

const REMOVE_AUTHOR: &str = r#"remove_tree() {
    state=clean
    message=$(LC_ALL=C git -C "$checkout" worktree remove "$1" 2>&1) && return 0
    rc=$?
    case $message in
    "fatal: '"*"' contains modified or untracked files, use --force to delete it") state=dirty ;;
    *) fail "git -C $checkout worktree remove $1 exited $rc" "$message" ;;
    esac
}
"#;

/// Makes `$2` a worktree of checkout `$1` on branch `$3` (from the remote's copy of it, else
/// the default branch), keeps `$4` out of `git status`, removes a clean pool worktree `$5`
/// under `$6`, and copies in the instruction files; a worktree already there stays as it is.
const ISSUE_WORKTREE: &str = r##"checkout=$1
path=$2
branch=$3
worktrees=$4
legacy=$5
pool=$6
created=
echo "preparing the worktree $path of $checkout on $branch" >&2
if ! worktree_of "$path" "$checkout"; then
	run "git -C $checkout worktree prune" git -C "$checkout" worktree prune
	branch_available "$checkout" "$branch" "$path"
	fetch_origin "$checkout"
	branch_available "$checkout" "$branch" "$path"
	remove_folder "$path" "$worktrees"
	parent=$(dirname "$path")
	run "mkdir -p $parent" mkdir -p "$parent"
	if git -C "$checkout" show-ref --verify --quiet "refs/remotes/origin/$branch"; then
		run "git -C $checkout worktree add -B $branch $path origin/$branch" git -C "$checkout" worktree add -B "$branch" "$path" "origin/$branch"
	elif [ "$?" != 1 ]; then
		fail "cannot check origin's branch"
	elif git -C "$checkout" show-ref --verify --quiet "refs/heads/$branch"; then
		run "git -C $checkout worktree add $path $branch" git -C "$checkout" worktree add "$path" "$branch"
	elif [ "$?" != 1 ]; then
		fail "cannot check local branch"
	else
		fetch=$(git -C "$checkout" config --get-all remote.origin.fetch || :)
		if [ "$fetch" = '+refs/heads/*:refs/remotes/origin/*' ]; then
			url=$(git -C "$checkout" remote get-url origin) || fail "cannot read origin"
			created=yes
		fi
		default_branch "$checkout"
		run "git -C $checkout worktree add -b $branch $path origin/$default" git -C "$checkout" worktree add -b "$branch" "$path" "origin/$default"
	fi
fi
if [ -n "$legacy" ] && [ -n "$pool" ] && [ "$legacy" != "$path" ]; then
	case $legacy in
	"$pool"/?*)
		if worktree_of "$legacy" "$checkout"; then
			remove_tree "$legacy"
			echo "legacy $state"
		elif [ ! -e "$legacy" ] && [ ! -L "$legacy" ]; then
			echo "legacy clean"
		fi
		;;
	esac
fi
exclude_worktrees "$checkout" "$worktrees"
copy_instructions "$checkout" "$path"
if [ "$created" = yes ] && digest=$(identity "$checkout" "$branch" "$url"); then
	created=" created $digest"
else
	created=
fi
status=$(git --no-optional-locks -C "$path" status --porcelain=v2 --branch --no-ahead-behind --untracked-files=normal 2>/dev/null) ||
    fail "git status in $path exited $?"
head=
state=clean
while IFS= read -r line; do
    case $line in
    "# branch.oid "*) head=${line#\# branch.oid } ;;
    "# "*|"") ;;
    *) state=dirty ;;
    esac
done <<EOF
$status
EOF
echo "target $state"
echo "done $head$created"
"##;

/// Clones the repository at `$4` into the checkout `$1` when nothing is there,
/// through the working folder `$3` in `$2`, and runs the project's setup `$5`
/// on a clone still marked to be set up. A checkout with no marker is used as is.
const CLONE: &str = r#"checkout=$1
folders_in=$2
work=$3
address=$4
setup=$5
if [ ! -e "$checkout" ] && [ ! -L "$checkout" ]; then
	echo "cloning $address into $checkout" >&2
	run "mkdir -p $folders_in" mkdir -p "$folders_in"
	if [ -L "$work" ]; then fail "refusing to remove $work: it is a symbolic link"; fi
	if [ -e "$work" ]; then run "rm -rf $work" rm -rf -- "$work"; fi
	run "git clone $address into $checkout" git clone --quiet -- "$address" "$work"
	run "mark $checkout to be set up" touch "$work/.git/temet-work-setup"
	run "mv $work $checkout" mv -- "$work" "$checkout"
fi
marker=$checkout/.git/temet-work-setup
if [ -f "$marker" ]; then
	if [ -n "$setup" ]; then
		echo "running the setup of $checkout: $setup" >&2
		cd "$checkout" 2>/dev/null || fail "cannot enter $checkout to run its setup"
		run "setup \`$setup\` in $checkout" sh -c "$setup"
	fi
	run "rm $marker" rm -f -- "$marker"
fi
echo done
"#;

/// Checks the person's own checkout at `$1`: clean and on its default branch,
/// or it waits. It changes nothing there.
const MAIN: &str = r#"path=$1
echo "checking the main folder $path" >&2
default_branch "$path"
uncommitted "$path"
branch=$(git -C "$path" symbolic-ref --quiet --short HEAD) || branch=-
if [ "$count" -gt 0 ] || [ "$branch" != "$default" ]; then
	echo "waits $default $branch $count"
	exit 0
fi
echo "done $(git -C "$path" rev-parse HEAD 2>/dev/null)"
"#;

/// Runs the project's setup command `$2` with `sh -c` in the folder `$1`.
const SETUP: &str = r#"path=$1
setup=$2
echo "running the setup of $path: $setup" >&2
cd "$path" 2>/dev/null || fail "cannot enter $path to run its setup"
run "setup \`$setup\` in $path" sh -c "$setup"
echo done
"#;

/// Switches the main folder at `$1` to its default branch when nothing there is
/// uncommitted; otherwise leaves it and says why.
const SWITCH_BACK: &str = r#"path=$1
echo "switching $path back to its default branch" >&2
default_branch "$path"
branch=$(git -C "$path" symbolic-ref --quiet --short HEAD) || branch=-
if [ "$branch" = "$default" ]; then
	echo done
	exit 0
fi
uncommitted "$path"
if [ "$count" -gt 0 ]; then
	echo "waits $default $branch $count"
	exit 0
fi
run "git switch $default in $path" git -C "$path" switch --quiet "$default"
echo done
"#;

const REMOVE_TEMPORARY: &str = r#"remove_tree() {
    state=clean
    run "git -C $checkout worktree remove --force $path" git -C "$checkout" worktree remove --force "$path"
}
"#;

/// Removes a worktree and prunes the checkout's list, keeping dirty author folders.
const REMOVE: &str = r#"checkout=$1
path=$2
worktrees=$3
echo "removing the worktree $path of $checkout" >&2
if worktree_of "$path" "$checkout"; then
	remove_tree "$path"
	if [ "$state" = dirty ]; then
		echo dirty
		exit 0
	fi
else
	remove_folder "$path" "$worktrees"
fi
if [ -e "$checkout/.git" ] && git -C "$checkout" rev-parse --git-dir >/dev/null 2>&1; then
	run "git -C $checkout worktree prune" git -C "$checkout" worktree prune
fi
echo done
"#;

/// `sh -c` with the prelude and `body`, given `args` as `$1`, `$2`... A git
/// command that would ask for a password fails instead: there is no one to
/// type it.
pub(crate) fn script(body: &str, args: &[&str], git: bool) -> Program {
    let mut argv = vec![
        "sh".to_string(),
        "-c".to_string(),
        format!("{PRELUDE}{body}"),
        "sh".to_string(),
    ];
    argv.extend(args.iter().map(|a| (*a).to_string()));
    let env = if git {
        vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())]
    } else {
        Vec::new()
    };
    Program { argv, env }
}

/// The program that makes and resets the worktree at `path` of the checkout
/// at `checkout`, removing anything else at `path` only within the worktrees
/// folder `worktrees` (empty: nothing is removed).
pub fn worktree(checkout: &str, path: &str, worktrees: &str) -> Program {
    script(
        &format!("{COPY_INSTRUCTIONS}{WORKTREE}"),
        &[checkout, path, worktrees],
        true,
    )
}

/// Where an issue's worktree is made: `path` of the checkout at `checkout`, on
/// `branch`, with anything else there removed only within `worktrees`; and the
/// pool worktree `legacy` it replaces, removed when it lies under `pool`.
#[derive(Clone, Copy, Debug)]
pub struct IssueWorktree<'a> {
    /// The person's checkout.
    pub checkout: &'a str,
    /// The issue's worktree.
    pub path: &'a str,
    /// The issue's branch.
    pub branch: &'a str,
    /// The folder the worktree is in.
    pub worktrees: &'a str,
    /// The slot's idle path in the daemon's worktrees folder.
    pub legacy: &'a str,
    /// The daemon's worktrees folder; empty: the pool worktree is left.
    pub pool: &'a str,
}

/// The program that makes an issue's own worktree ([`IssueWorktree`]).
pub fn issue_worktree(w: IssueWorktree) -> Program {
    script(
        &format!("{COPY_INSTRUCTIONS}{IDENTITY}{REMOVE_AUTHOR}{ISSUE_WORKTREE}"),
        &[w.checkout, w.path, w.branch, w.worktrees, w.legacy, w.pool],
        true,
    )
}

/// The program that makes the readers' folder `path` a fresh worktree of
/// `checkout`, as [`worktree`] does an author's, removing anything else there
/// only within the worktrees folder `worktrees`.
pub fn readers_folder(checkout: &str, path: &str, worktrees: &str) -> Program {
    worktree(checkout, path, worktrees)
}

/// Leaves a folder at `$2` that is not a worktree of the checkout `$1` as it is;
/// nothing at `$2` lets the worktree be made.
const ONLY_A_WORKTREE: &str = r#"if { [ -e "$2" ] || [ -L "$2" ]; } && ! worktree_of "$2" "$1"; then
	echo "leaving $2 as it stands: it is no worktree of $1" >&2
	echo done
	exit 0
fi
"#;

/// The program that moves the readers' folder `path`, while readers run in it,
/// to the fetched head as [`worktree`] does, making it when nothing is there;
/// it removes nothing and leaves a folder that is no worktree as it stands.
pub fn refresh_readers_folder(checkout: &str, path: &str, worktrees: &str) -> Program {
    script(
        &format!("{COPY_INSTRUCTIONS}{ONLY_A_WORKTREE}{WORKTREE}"),
        &[checkout, path, worktrees],
        true,
    )
}

/// Removes the readers' folder `$2` the daemon once kept in its own folder:
/// as a worktree of the checkout `$1` when it is one, then as a folder under
/// `$3` for what is left, then prunes the checkout's worktree list.
const REMOVE_OLD_READERS: &str = r#"checkout=$1
path=$2
root=$3
if [ -e "$path" ] || [ -L "$path" ]; then
	echo "removing the old readers' folder $path" >&2
	if worktree_of "$path" "$checkout"; then
		run "git -C $checkout worktree remove --force $path" git -C "$checkout" worktree remove --force "$path"
	fi
	remove_folder "$path" "$root"
	run "git -C $checkout worktree prune" git -C "$checkout" worktree prune
fi
echo done
"#;

/// The program that removes the readers' folder `path` the daemon kept in its
/// own folder `root`, once no reader runs in it ([`REMOVE_OLD_READERS`]).
pub fn remove_old_readers_folder(checkout: &str, path: &str, root: &str) -> Program {
    script(REMOVE_OLD_READERS, &[checkout, path, root], true)
}

/// The program that checks the main folder at `path`.
pub fn main_folder(path: &str) -> Program {
    script(MAIN, &[path], true)
}

/// The working folder a clone into `checkout` is made in before it is moved
/// there: `.<name>.cloning` beside it, which no project id can name.
pub fn cloning(checkout: &str) -> String {
    let path = std::path::Path::new(checkout.trim_end_matches('/'));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.cloning"))
        .to_string_lossy()
        .into_owned()
}

/// The program that clones the repository at `address` into `checkout` when
/// nothing is there, and runs `setup` in a new clone before anything else
/// uses it.
pub fn clone(checkout: &str, address: &str, setup: Option<&str>) -> Program {
    let checkout = checkout.trim_end_matches('/');
    let folders_in = std::path::Path::new(checkout)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let work = cloning(checkout);
    script(
        CLONE,
        &[checkout, &folders_in, &work, address, setup.unwrap_or("")],
        true,
    )
}

/// The program that runs the setup command `command` in `path`.
pub fn setup(path: &str, command: &str) -> Program {
    script(SETUP, &[path, command], false)
}

/// The program that switches the main folder at `path` back to its default
/// branch.
pub fn switch_back(path: &str) -> Program {
    script(SWITCH_BACK, &[path], true)
}

/// The program that removes the worktree at `path` of the checkout at
/// `checkout`, or anything else at `path` as a folder, only within the
/// worktrees folder `worktrees` (empty: nothing is removed as a folder).
pub fn remove_worktree(checkout: &str, path: &str, worktrees: &str) -> Program {
    script(
        &format!("{REMOVE_TEMPORARY}{REMOVE}"),
        &[checkout, path, worktrees],
        true,
    )
}

pub(crate) fn remove_author(checkout: &str, path: &str, worktrees: &str) -> Program {
    script(
        &format!("{REMOVE_AUTHOR}{REMOVE}"),
        &[checkout, path, worktrees],
        true,
    )
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Inspection {
    pub legacy: Option<bool>,
    pub target: Option<bool>,
}

pub(crate) fn inspected(mut stdout: &str) -> (Inspection, &str) {
    let mut seen = Inspection::default();
    while let Some((line, rest)) = stdout.split_once('\n') {
        match line {
            "legacy dirty" => seen.legacy = Some(true),
            "legacy clean" => seen.legacy = Some(false),
            "target dirty" => seen.target = Some(true),
            "target clean" => seen.target = Some(false),
            _ => break,
        }
        stdout = rest;
    }
    (seen, stdout)
}

/// What one of these programs printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// It did its job.
    Done {
        /// The commit the folder's HEAD is at, when the program printed one
        /// (a worktree's preparation and a main folder's check do); none for
        /// the others, and when `git rev-parse HEAD` printed nothing.
        commit: Option<String>,
    },
    Held {
        branch: String,
        holder: String,
    },
    RefLock {
        what: String,
        last: Vec<String>,
    },
    /// A main folder is not clean on its default branch.
    Waits {
        /// The default branch.
        default: String,
        /// The branch it is on; none with HEAD detached.
        branch: Option<String>,
        /// How many files are uncommitted there.
        uncommitted: u64,
    },
    /// A step failed.
    Failed {
        /// The step and how it ended, such as `setup `uv sync` in /wt exited 3`.
        what: String,
        /// The last lines it printed, at most [`LAST_LINES`], blank ones left out.
        last: Vec<String>,
    },
}

/// Only the create-only worktree path can emit a checkout identity.
pub fn created(stdout: &str) -> Option<String> {
    let fields: Vec<_> = stdout.split_whitespace().collect();
    match fields.as_slice() {
        ["done", head, "created", origin]
            if temet_work_world::tidy::full_oid(head)
                && temet_work_world::tidy::full_oid(origin) =>
        {
            Some((*origin).into())
        }
        _ => None,
    }
}

/// Reads a verdict from what a program printed on standard output; `None`
/// when it printed none.
pub fn said(stdout: &str) -> Option<Said> {
    let mut lines = inspected(stdout)
        .1
        .lines()
        .skip_while(|l| l.trim().is_empty());
    let first = lines.next()?.trim();
    let (word, rest) = first.split_once(' ').unwrap_or((first, ""));
    match word {
        "done" => Some(Said::Done {
            commit: rest
                .split_whitespace()
                .next()
                .filter(|c| matches!(c.len(), 40 | 64) && c.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase),
        }),
        "waits" => {
            let mut fields = rest.split_whitespace();
            let default = fields.next()?.to_string();
            let branch = fields.next()?;
            let uncommitted = fields.next()?.parse().ok()?;
            Some(Said::Waits {
                default,
                branch: (branch != "-").then(|| branch.to_string()),
                uncommitted,
            })
        }
        "held" => {
            let (branch, holder) = rest.split_once(' ')?;
            Some(Said::Held {
                branch: branch.into(),
                holder: holder.into(),
            })
        }
        "failed" | "ref_lock" => {
            let printed: Vec<String> = lines
                .map(str::trim_end)
                .filter(|l| !l.trim().is_empty())
                .map(String::from)
                .collect();
            let last = printed[printed.len().saturating_sub(LAST_LINES)..].to_vec();
            let what = rest.to_string();
            if word == "ref_lock" || is_ref_lock(&what, &last) {
                Some(Said::RefLock { what, last })
            } else {
                Some(Said::Failed { what, last })
            }
        }
        _ => None,
    }
}

fn is_ref_lock(what: &str, last: &[String]) -> bool {
    what.starts_with("git fetch ")
        && !what.contains("stale ref lock")
        && last.iter().any(|line| line.contains(".lock': File exists"))
}

/// Why a main folder at `path` waits: its uncommitted files, and the branch it
/// is on when that is not `default`, as `3 uncommitted files in PATH` or `PATH
/// is on branch x, not main`. `place` follows `path`, as ` on mac`.
pub fn waits_why(
    path: &str,
    place: &str,
    default: &str,
    branch: Option<&str>,
    uncommitted: u64,
) -> String {
    let mut why = Vec::new();
    if uncommitted > 0 {
        let files = if uncommitted == 1 { "file" } else { "files" };
        why.push(format!(
            "{uncommitted} uncommitted {files} in {path}{place}"
        ));
    }
    match branch {
        Some(b) if b == default => {}
        Some(b) => why.push(format!("{path}{place} is on branch {b}, not {default}")),
        None => why.push(format!(
            "{path}{place} is on no branch (HEAD detached), not {default}"
        )),
    }
    why.join(", and ")
}

/// A failed step, its machine and the last lines it printed, in one line:
/// `setup `uv sync` in /wt exited 3 on mac; its last lines: a | b`.
pub fn failed_why(what: &str, place: &str, last: &[String]) -> String {
    if last.is_empty() {
        format!("{what}{place}")
    } else {
        format!("{what}{place}; its last lines: {}", last.join(" | "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_verdict() {
        assert_eq!(said("done\n"), Some(Said::Done { commit: None }));
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            said(&format!("done {sha}\n")),
            Some(Said::Done {
                commit: Some(sha.into())
            })
        );
        assert_eq!(said("done abc\n"), Some(Said::Done { commit: None }));
        assert_eq!(
            said("waits main watch-12 3\n"),
            Some(Said::Waits {
                default: "main".into(),
                branch: Some("watch-12".into()),
                uncommitted: 3
            })
        );
        assert_eq!(
            said("waits main - 0\n"),
            Some(Said::Waits {
                default: "main".into(),
                branch: None,
                uncommitted: 0
            })
        );
        let common = std::env::temp_dir().join(format!("watch-lock-{}", std::process::id()));
        let lock = common.join("refs/remotes/origin/lamps.lock");
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        let program = r#"
git() {
    case $3 in
    fetch) echo 'error: fetching ref refs/remotes/origin/lamps failed: reference already exists' >&2; return 1 ;;
    rev-parse) echo "$2" ;;
    esac
}
fetch_origin "$1"
"#;
        for held in [false, true] {
            if held {
                std::fs::write(&lock, "").unwrap();
            }
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("{PRELUDE}{program}"), "sh"])
                .arg(&common)
                .output()
                .unwrap();
            let result = said(&String::from_utf8(out.stdout).unwrap()).unwrap();
            assert_eq!(matches!(result, Said::RefLock { .. }), held, "{result:?}");
        }
        std::fs::remove_dir_all(common).unwrap();
        assert_eq!(said(""), None);
        assert_eq!(said("Cloning into...\n"), None);
    }

    #[test]
    fn a_failure_keeps_the_last_lines_it_printed_without_blank_ones() {
        let out = "failed setup `make` in /wt exited 2\n1\n2\n\n3\n4\n5\n6\n";
        assert_eq!(
            said(out),
            Some(Said::Failed {
                what: "setup `make` in /wt exited 2".into(),
                last: ["2", "3", "4", "5", "6"].map(String::from).to_vec(),
            })
        );
    }

    #[test]
    fn a_main_folder_waits_naming_its_files_and_its_branch() {
        let why = |branch, n| waits_why("/home/vimes/watch", "", "main", branch, n);
        assert_eq!(
            why(Some("main"), 3),
            "3 uncommitted files in /home/vimes/watch"
        );
        assert_eq!(
            why(Some("main"), 1),
            "1 uncommitted file in /home/vimes/watch"
        );
        assert_eq!(
            why(Some("x"), 0),
            "/home/vimes/watch is on branch x, not main"
        );
        assert_eq!(
            why(None, 2),
            "2 uncommitted files in /home/vimes/watch, and /home/vimes/watch is on no branch \
             (HEAD detached), not main"
        );
    }

    #[test]
    fn every_program_is_sh_with_its_script_and_arguments() {
        let p = worktree("/home/vimes/watch", "/home/vimes/wt/1", "/home/vimes/wt");
        assert_eq!(p.argv[..2], ["sh", "-c"]);
        assert_eq!(
            p.argv[3..],
            [
                "sh",
                "/home/vimes/watch",
                "/home/vimes/wt/1",
                "/home/vimes/wt"
            ]
        );
        assert_eq!(p.env, [("GIT_TERMINAL_PROMPT".into(), "0".into())]);
        let s = setup("/home/vimes/wt/1", "uv sync");
        assert_eq!(s.argv[3..], ["sh", "/home/vimes/wt/1", "uv sync"]);
        assert!(s.env.is_empty());
    }
}
