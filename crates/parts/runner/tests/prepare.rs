//! Work folders made ready for an author, a main folder switched back after a
//! merge, and worktrees removed: the runner part's own programs, run on real
//! git repositories in a temporary folder by a runner that runs each program
//! on this machine, and sent to another machine through the fake runner.
//!
//! Each git test makes its own repositories in a folder of its own, on tmpfs
//! (`/dev/shm`) where the machine has it and else under `CARGO_TARGET_TMPDIR`,
//! removed when the test ends: a bare `origin.git` with a `main` branch, made
//! from `seed`, and the person's clone of it, `watch`. On a disk other tests
//! are writing to, as on CI, each git command can wait seconds. Every git command runs with no global or system
//! configuration, so the person's own settings, hooks and signing stay out.

use std::path::{Path, PathBuf};
use std::process::Command;

use runner::fake::{Call, FakeRunner};
use runner::{PREPARE_AGAIN_MS, Program, Runner, RunnerError, Runners};
use temet_work_core::Part;
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{FolderKind, Role};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::world::LOCAL;
use temet_work_core::{Effect, Event, Outcome, World};

mod local;

use local::{Local, hermetic};

/// A test's repositories.
struct Repos {
    /// The test's folder, which holds the rest.
    root: PathBuf,
    /// Where commits are made and pushed to `origin.git` from.
    seed: PathBuf,
    /// The bare repository every clone fetches from.
    origin: PathBuf,
    /// The person's own clone.
    watch: PathBuf,
}

impl Drop for Repos {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Repos {
    /// A worktree's place under the test's folder, made by the part.
    fn worktree(&self, n: u32) -> PathBuf {
        self.root.join(format!("worktrees/watch/{n}"))
    }
}

/// Runs git in `dir` and returns what it printed; panics when it fails.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_status(dir, args);
    assert!(
        out.0,
        "git {} in {} failed: {}",
        args.join(" "),
        dir.display(),
        out.2
    );
    out.1
}

/// Runs git in `dir`: whether it exited 0, its standard output trimmed, and
/// its standard error.
fn git_status(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    hermetic(&mut command, dir);
    let out = command.output().expect("git runs");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `seed` with one commit on `main`, the bare `origin.git` cloned from it and
/// the person's clone `watch`, in a folder of the test's own.
fn repos(case: &str) -> Repos {
    let shm = Path::new("/dev/shm");
    let root = if shm.is_dir() {
        shm.join(format!("temet-work-prepare-{}-{case}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("prepare")
            .join(case)
    };
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the test's folder");
    let r = Repos {
        seed: root.join("seed"),
        origin: root.join("origin.git"),
        watch: root.join("watch"),
        root,
    };
    git(&r.root, &["init", "--quiet", "-b", "main", "seed"]);
    std::fs::write(r.seed.join("README"), "The Night Watch\n").expect("write");
    std::fs::write(r.seed.join(".gitignore"), "target/\n").expect("write");
    git(&r.seed, &["add", "."]);
    git(&r.seed, &["commit", "--quiet", "-m", "Found the Watch"]);
    git(
        &r.root,
        &["clone", "--quiet", "--bare", "seed", "origin.git"],
    );
    git(&r.root, &["clone", "--quiet", "origin.git", "watch"]);
    r
}

/// Commits `text` as the README in `seed` and pushes it to `origin.git`'s
/// `main`, which is then at that commit.
fn push_to_origin(r: &Repos, text: &str) -> String {
    std::fs::write(r.seed.join("README"), text).expect("write");
    git(&r.seed, &["commit", "--quiet", "-am", text.trim()]);
    git(&r.seed, &["push", "--quiet", "../origin.git", "main"]);
    git(&r.origin, &["rev-parse", "main"])
}

fn issue() -> IssueId {
    IssueId::new("watch", "12")
}

fn folder() -> FolderId {
    FolderId::new("watch-1")
}

/// A world with the work folder `watch-1` of `kind` at `path` on `machine`,
/// and the project's `setup` when one is given.
fn world(kind: FolderKind, path: &Path, machine: &str, setup: Option<&str>) -> World {
    // The daemon's worktrees folder: a worktree's is `<it>/<project>/<n>`.
    let mut w = World {
        worktrees: path.parent().and_then(Path::parent).map(Path::to_path_buf),
        ..World::default()
    };
    w.apply(&Event::FolderAdded {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(machine),
        path: path.display().to_string(),
        kind,
    });
    w.apply(&Event::IssueSynced {
        issue: issue(),
        title: "Find the stolen dragon".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        closed: false,
    });
    if let Some(setup) = setup {
        w.apply(&Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: "setup".into(),
            value: Value::Text(setup.into()),
            by: "file".into(),
        });
    }
    w
}

/// The worktree `watch-1` at `r`'s first worktree place, of the checkout `watch`.
fn worktree_world(r: &Repos, machine: &str, setup: Option<&str>) -> World {
    let kind = FolderKind::Worktree {
        checkout: r.watch.display().to_string(),
    };
    world(kind, &r.worktree(1), machine, setup)
}

fn part(runner: impl Runner + 'static) -> Runners {
    let mut part = Runners::default();
    part.add(Box::new(runner));
    part
}

/// The outcome of preparing `watch-1` for the issue, its commit as printed.
fn prepare_raw(part: &mut Runners, w: &World, now_ms: u64) -> Outcome {
    let effect = Effect::Prepare {
        issue: issue(),
        folder: folder(),
    };
    carry_out_here(part, &effect, w, now_ms)
}

/// `outcome` with the commit of a `FolderPrepared` left out: the tests that are
/// not about the commit compare what is prepared, not where.
fn without_commit(mut outcome: Outcome) -> Outcome {
    if let Outcome::Done { events, .. } = &mut outcome {
        for e in events {
            if let Event::FolderPrepared { commit, .. } = e {
                *commit = None;
            }
        }
    }
    outcome
}

fn prepare(part: &mut Runners, w: &World, now_ms: u64) -> Outcome {
    without_commit(prepare_raw(part, w, now_ms))
}

fn prepared() -> Outcome {
    prepared_at(None)
}

fn prepared_at(commit: Option<String>) -> Outcome {
    Outcome::Done {
        events: vec![Event::FolderPrepared {
            folder: folder(),
            issue: issue(),
            commit,
        }],
        effects: Vec::new(),
    }
}

fn failed(outcome: Outcome) -> String {
    match outcome {
        Outcome::Failed(why) => why,
        other => panic!("not a failure: {other:?}"),
    }
}

/// Whether `dir` has HEAD detached at `commit`.
fn detached_at(dir: &Path, commit: &str) -> bool {
    !git_status(dir, &["symbolic-ref", "--quiet", "HEAD"]).0
        && git(dir, &["rev-parse", "HEAD"]) == commit
}

#[test]
fn a_missing_worktree_is_made_detached_at_origins_main_head_and_reported_prepared() {
    let r = repos("made");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let w = worktree_world(&r, "mac", None);
    // It says where the folder's HEAD is: the commit `git rev-parse HEAD` gives there.
    let head = |dir: &Path| Some(git(dir, &["rev-parse", "HEAD"]));
    let outcome = prepare_raw(&mut part, &w, 0);
    assert_eq!(outcome, prepared_at(head(&r.worktree(1))));
    let main = git(&r.origin, &["rev-parse", "main"]);
    assert_eq!(head(&r.worktree(1)), Some(main.clone()));
    assert!(detached_at(&r.worktree(1), &main));
    let listed = git(&r.watch, &["worktree", "list", "--porcelain"]);
    assert!(
        listed.contains(&r.worktree(1).display().to_string()),
        "{listed}"
    );
    assert_eq!(
        local.machines(),
        [Some("mac".to_string())],
        "sent to the folder's machine"
    );
}

#[test]
fn a_used_worktree_is_put_at_origins_new_head_with_its_changes_and_branch_gone_and_ignored_files_kept()
 {
    let r = repos("reset");
    let mut part = part(Local::new(&r.root));
    let w = worktree_world(&r, LOCAL, None);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    // An author's leftovers: a branch with a commit, a change, new files, and
    // a build folder git ignores.
    let wt = r.worktree(1);
    git(&wt, &["switch", "--quiet", "-c", "watch-12"]);
    std::fs::write(wt.join("README"), "Carrot was here\n").expect("write");
    git(&wt, &["commit", "--quiet", "-am", "Carrot was here"]);
    std::fs::write(wt.join("README"), "and Nobby\n").expect("write");
    std::fs::write(wt.join("notes.txt"), "the dragon\n").expect("write");
    std::fs::create_dir_all(wt.join("scratch")).expect("mkdir");
    std::fs::write(wt.join("scratch/plan"), "find it\n").expect("write");
    std::fs::create_dir_all(wt.join("target/debug")).expect("mkdir");
    std::fs::write(wt.join("target/debug/watch"), "built\n").expect("write");
    let head = push_to_origin(&r, "The Night Watch, at Pseudopolis Yard\n");

    assert_eq!(prepare(&mut part, &w, 1), prepared());
    assert!(detached_at(&wt, &head), "at the head origin's main has now");
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(wt.join("README")).expect("read"),
        "The Night Watch, at Pseudopolis Yard\n"
    );
    assert!(!wt.join("notes.txt").exists() && !wt.join("scratch").exists());
    assert!(wt.join("target/debug/watch").exists(), "ignored files stay");
}

#[test]
fn a_checkout_without_origin_head_gets_it_from_the_remote() {
    let r = repos("set-head");
    git(&r.watch, &["remote", "set-head", "origin", "--delete"]);
    let mut part = part(Local::new(&r.root));
    let w = worktree_world(&r, LOCAL, None);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    assert_eq!(
        git(&r.watch, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/main"
    );
    let main = git(&r.origin, &["rev-parse", "main"]);
    assert!(detached_at(&r.worktree(1), &main));
}

#[test]
fn the_projects_setup_runs_in_the_worktree_before_it_counts_as_prepared() {
    let r = repos("setup");
    let mut part = part(Local::new(&r.root));
    let w = worktree_world(&r, LOCAL, Some("pwd > ../setup-ran"));
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let ran = std::fs::read_to_string(r.root.join("worktrees/watch/setup-ran")).expect("ran");
    assert_eq!(ran.trim(), r.worktree(1).display().to_string());
}

#[test]
fn a_failing_setup_names_its_command_worktree_exit_and_last_lines_and_prepares_nothing() {
    let r = repos("setup-fails");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let setup = "echo Resolving; echo 'error: no pyproject.toml in Pseudopolis Yard' >&2; exit 3";
    let w = worktree_world(&r, LOCAL, Some(setup));
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "setup `{setup}` in {} exited 3; its last lines: Resolving | error: no \
             pyproject.toml in Pseudopolis Yard",
            r.worktree(1).display()
        )
    );
    assert_eq!(local.runs(), 2, "the git program, then the setup");
    // Within a minute the folder is not prepared again: the reason stands.
    let again = prepare(&mut part, &w, PREPARE_AGAIN_MS - 1);
    assert_eq!(failed(again), why);
    assert_eq!(local.runs(), 2);
    // A minute on, it is.
    let later = prepare(&mut part, &w, PREPARE_AGAIN_MS);
    assert_eq!(failed(later), why);
    assert_eq!(local.runs(), 4);
}

#[test]
fn a_worktree_is_removed_from_disk_and_from_its_checkouts_list() {
    let r = repos("removed");
    let mut part = part(Local::new(&r.root));
    let w = worktree_world(&r, LOCAL, None);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let wt = r.worktree(1);
    std::fs::write(wt.join("notes.txt"), "the dragon\n").expect("write");
    let remove = Effect::RemoveWorktree {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        checkout: r.watch.display().to_string(),
        path: wt.display().to_string(),
    };
    assert_eq!(carry_out_here(&mut part, &remove, &w, 1), removed());
    assert!(!wt.exists());
    let listed = git(&r.watch, &["worktree", "list", "--porcelain"]);
    assert!(!listed.contains(&wt.display().to_string()), "{listed}");
    // Removing one that is gone already only prunes.
    assert_eq!(carry_out_here(&mut part, &remove, &w, 2), removed());
}

/// What a removal of `watch-1`'s worktree that worked comes back as.
fn removed() -> Outcome {
    Outcome::Done {
        events: vec![Event::WorktreeRemoved { folder: folder() }],
        effects: Vec::new(),
    }
}

#[test]
fn two_worktrees_of_one_checkout_prepared_at_once_are_both_prepared() {
    let r = repos("two");
    let mut part = part(Local::new(&r.root));
    let mut w = worktree_world(&r, LOCAL, None);
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("watch-2"),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        path: r.worktree(2).display().to_string(),
        kind: FolderKind::Worktree {
            checkout: r.watch.display().to_string(),
        },
    });
    let other = IssueId::new("watch", "13");
    let effects = [
        Effect::Prepare {
            issue: issue(),
            folder: folder(),
        },
        Effect::Prepare {
            issue: other.clone(),
            folder: FolderId::new("watch-2"),
        },
    ];
    let works: Vec<_> = effects
        .iter()
        .map(|e| match part.carry_out(e, &w, 0) {
            Outcome::Later { work, .. } => work,
            other => panic!("{other:?}"),
        })
        .collect();
    let notes: Vec<_> = works
        .into_iter()
        .map(|work| std::thread::spawn(move || work.wait()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().expect("no panic"))
        .collect();
    let outcomes: Vec<Outcome> = notes
        .into_iter()
        .map(|note| part.settled(note, &w, 1))
        .collect();
    let main = git(&r.origin, &["rev-parse", "main"]);
    let mut outcomes = outcomes.into_iter();
    assert_eq!(
        without_commit(outcomes.next().expect("the first")),
        prepared()
    );
    assert_eq!(
        without_commit(outcomes.next().expect("the second")),
        Outcome::Done {
            events: vec![Event::FolderPrepared {
                folder: FolderId::new("watch-2"),
                issue: other,
                commit: None,
            }],
            effects: Vec::new(),
        }
    );
    assert!(detached_at(&r.worktree(1), &main) && detached_at(&r.worktree(2), &main));
}

#[test]
fn a_main_folder_with_uncommitted_files_waits_and_is_left_as_it_is() {
    let r = repos("main-dirty");
    std::fs::write(r.watch.join("README"), "Vimes's own notes\n").expect("write");
    std::fs::write(r.watch.join("cigars.txt"), "one left\n").expect("write");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let w = world(
        FolderKind::Main,
        &r.watch,
        LOCAL,
        Some("touch ../setup-ran"),
    );
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "watch#12 waits: 2 uncommitted files in {}",
            r.watch.display()
        )
    );
    assert_eq!(local.runs(), 1, "no setup");
    assert!(!r.root.join("setup-ran").exists());
    assert_eq!(
        std::fs::read_to_string(r.watch.join("README")).expect("read"),
        "Vimes's own notes\n"
    );
    assert!(r.watch.join("cigars.txt").exists());
}

#[test]
fn a_main_folder_on_another_branch_waits_and_stays_on_it() {
    let r = repos("main-branch");
    git(&r.watch, &["switch", "--quiet", "-c", "watch-12"]);
    let mut part = part(Local::new(&r.root));
    let w = world(FolderKind::Main, &r.watch, LOCAL, None);
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "watch#12 waits: {} is on branch watch-12, not main",
            r.watch.display()
        )
    );
    assert_eq!(git(&r.watch, &["branch", "--show-current"]), "watch-12");
}

#[test]
fn a_clean_main_folder_on_its_default_branch_is_set_up_and_prepared() {
    let r = repos("main-clean");
    let mut part = part(Local::new(&r.root));
    let w = world(
        FolderKind::Main,
        &r.watch,
        LOCAL,
        Some("pwd > ../setup-ran"),
    );
    let head = git(&r.watch, &["rev-parse", "HEAD"]);
    assert_eq!(prepare_raw(&mut part, &w, 0), prepared_at(Some(head)));
    let ran = std::fs::read_to_string(r.root.join("setup-ran")).expect("ran");
    assert_eq!(ran.trim(), r.watch.display().to_string());
    assert_eq!(git(&r.watch, &["branch", "--show-current"]), "main");
}

fn switch_back(r: &Repos) -> Effect {
    Effect::SwitchBack {
        machine: MachineId::new(LOCAL),
        path: r.watch.display().to_string(),
    }
}

/// What a switch back of the main folder at `path` on `machine` that ran to
/// its end comes back as.
fn switched_back(machine: &str, path: &str) -> Outcome {
    Outcome::Done {
        events: vec![Event::SwitchBackFinished {
            machine: MachineId::new(machine),
            path: path.into(),
        }],
        effects: Vec::new(),
    }
}

#[test]
fn after_the_merge_a_clean_main_folder_is_switched_back_to_its_default_branch() {
    let r = repos("switch-back");
    git(&r.watch, &["switch", "--quiet", "-c", "watch-12"]);
    std::fs::write(r.watch.join("README"), "Found the dragon\n").expect("write");
    git(&r.watch, &["commit", "--quiet", "-am", "Found the dragon"]);
    let mut part = part(Local::new(&r.root));
    let w = world(FolderKind::Main, &r.watch, LOCAL, None);
    let watch = r.watch.display().to_string();
    assert_eq!(
        carry_out_here(&mut part, &switch_back(&r), &w, 0),
        switched_back(LOCAL, &watch)
    );
    assert_eq!(git(&r.watch, &["branch", "--show-current"]), "main");
    assert_eq!(part.problem(), None);
    // The next author may start there.
    assert_eq!(prepare(&mut part, &w, 1), prepared());
}

#[test]
fn a_main_folder_with_uncommitted_files_is_not_switched_back_and_says_why_until_it_is_clean() {
    let r = repos("switch-back-dirty");
    git(&r.watch, &["switch", "--quiet", "-c", "watch-12"]);
    std::fs::write(r.watch.join("cigars.txt"), "one left\n").expect("write");
    let mut part = part(Local::new(&r.root));
    let w = world(FolderKind::Main, &r.watch, LOCAL, None);
    // Left where it is, the one step is over all the same: it is reported
    // finished, and the folder goes to the next issue, whose preparation waits.
    let watch = r.watch.display().to_string();
    assert_eq!(
        carry_out_here(&mut part, &switch_back(&r), &w, 0),
        switched_back(LOCAL, &watch)
    );
    assert_eq!(git(&r.watch, &["branch", "--show-current"]), "watch-12");
    assert!(r.watch.join("cigars.txt").exists());
    assert_eq!(
        part.problem(),
        Some(format!(
            "{} stays on branch watch-12, not main: it has 1 uncommitted file, and only a \
             clean folder is switched back",
            r.watch.display()
        ))
    );
    // The person tidies up and switches back; the next preparation finds it
    // clean on main, and the line goes.
    std::fs::remove_file(r.watch.join("cigars.txt")).expect("rm");
    git(&r.watch, &["switch", "--quiet", "main"]);
    assert_eq!(prepare(&mut part, &w, 1), prepared());
    assert_eq!(part.problem(), None);
}

// The programs sent to another machine, through the fake runner, which runs
// nothing and answers `done` for every `sh -c`.

const CHECKOUT: &str = "/Users/vimes/watch";
const WORKTREE: &str = "/Users/vimes/.local/state/temet-work/worktrees/watch/1";
const WORKTREES: &str = "/Users/vimes/.local/state/temet-work/worktrees";

/// Every `exec` the fake was given: its machine, the script and the script's
/// arguments.
fn execs(fake: &FakeRunner) -> Vec<(Option<String>, String, Vec<String>)> {
    let calls = fake.calls();
    let calls = calls.lock().expect("lock");
    calls
        .iter()
        .filter_map(|c| match c {
            Call::Exec { machine, program } => {
                assert_eq!(program.argv[..2], ["sh", "-c"]);
                assert_eq!(program.argv[3], "sh");
                Some((
                    machine.clone(),
                    program.argv[2].clone(),
                    program.argv[4..].to_vec(),
                ))
            }
            _ => None,
        })
        .collect()
}

fn done_on_mac() -> (FakeRunner, Runners) {
    let fake = FakeRunner::default().prints("-c", "done\n");
    let part = part(fake.clone());
    (fake, part)
}

fn on_mac(kind: FolderKind, path: &str, setup: Option<&str>) -> World {
    world(kind, Path::new(path), "mac", setup)
}

#[test]
fn a_worktree_on_another_machine_is_made_reset_and_set_up_there() {
    let (fake, mut part) = done_on_mac();
    let kind = FolderKind::Worktree {
        checkout: CHECKOUT.into(),
    };
    let w = on_mac(kind, WORKTREE, Some("uv sync"));
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let sent = execs(&fake);
    let [(m1, git, args1), (m2, setup, args2)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let mac = Some("mac".to_string());
    assert_eq!((m1, m2), (&mac, &mac));
    assert_eq!(args1, &[CHECKOUT, WORKTREE, WORKTREES]);
    for command in [
        r#"git -C "$checkout" worktree prune"#,
        r#"git -C "$checkout" worktree add --detach "$path""#,
        r#"git -C "$path" fetch --quiet origin"#,
        "git -C \"$1\" remote set-head origin --auto",
        r#"git -C "$path" checkout --quiet --detach --force "origin/$default""#,
        r#"git -C "$path" reset --quiet --hard "origin/$default""#,
        r#"git -C "$path" clean -fdq"#,
    ] {
        assert!(git.contains(command), "{command} in {git}");
    }
    assert_eq!(args2, &[WORKTREE, "uv sync"]);
    assert!(setup.contains(r#"sh -c "$setup""#), "{setup}");
}

#[test]
fn a_main_folder_on_another_machine_is_checked_and_set_up_there() {
    let (fake, mut part) = done_on_mac();
    let w = on_mac(FolderKind::Main, CHECKOUT, Some("uv sync"));
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let sent = execs(&fake);
    let [(m1, check, args1), (m2, setup, args2)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let mac = Some("mac".to_string());
    assert_eq!((m1, m2), (&mac, &mac));
    assert_eq!(args1, &[CHECKOUT]);
    for command in [
        "git -C \"$1\" status --porcelain",
        r#"git -C "$path" symbolic-ref --quiet --short HEAD"#,
    ] {
        assert!(check.contains(command), "{command} in {check}");
    }
    for changes in ["reset", "clean", "stash", "switch", "checkout"] {
        let body = check
            .split("uncommitted() {")
            .nth(1)
            .expect("the main body");
        assert!(
            !body.contains(&format!("git -C \"$path\" {changes}")),
            "{changes}"
        );
    }
    assert_eq!(args2, &[CHECKOUT, "uv sync"]);
    assert!(setup.contains(r#"sh -c "$setup""#), "{setup}");
}

#[test]
fn a_switch_back_and_a_removal_on_another_machine_run_there() {
    let (fake, mut part) = done_on_mac();
    let w = World {
        worktrees: Some(WORKTREES.into()),
        ..on_mac(FolderKind::Main, CHECKOUT, None)
    };
    let back = Effect::SwitchBack {
        machine: MachineId::new("mac"),
        path: CHECKOUT.into(),
    };
    assert_eq!(
        carry_out_here(&mut part, &back, &w, 0),
        switched_back("mac", CHECKOUT)
    );
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, 0),
        removed()
    );
    let sent = execs(&fake);
    let [(m1, switch, args1), (m2, removal, args2)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let mac = Some("mac".to_string());
    assert_eq!((m1, m2), (&mac, &mac));
    assert_eq!(args1, &[CHECKOUT]);
    assert!(
        switch.contains(r#"git -C "$path" switch --quiet "$default""#),
        "{switch}"
    );
    assert_eq!(args2, &[CHECKOUT, WORKTREE, WORKTREES]);
    for command in [
        r#"git -C "$checkout" worktree remove --force "$path""#,
        r#"git -C "$checkout" worktree prune"#,
    ] {
        assert!(removal.contains(command), "{command} in {removal}");
    }
}

/// The removal of `watch-1`'s worktree on the machine `mac`.
fn remove_on_mac() -> Effect {
    Effect::RemoveWorktree {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new("mac"),
        checkout: CHECKOUT.into(),
        path: WORKTREE.into(),
    }
}

#[test]
fn a_removal_that_fails_reports_nothing_and_runs_again_a_minute_later_until_it_works() {
    let fake = FakeRunner::default()
        .prints("-c", "done\n")
        .exec_fails(RunnerError::Other("mac cannot be reached".into()));
    let mut part = part(fake.clone());
    let kind = FolderKind::Worktree {
        checkout: CHECKOUT.into(),
    };
    let w = on_mac(kind, WORKTREE, None);
    let why = format!("cannot remove {WORKTREE} on mac: mac cannot be reached");
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, 0),
        Outcome::Failed(why.clone()),
        "no WorktreeRemoved"
    );
    assert_eq!(execs(&fake).len(), 1);
    // Asked again within the minute: the reason stands, and nothing runs.
    let fake = fake.exec_works();
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, PREPARE_AGAIN_MS - 1),
        Outcome::Failed(why)
    );
    assert_eq!(execs(&fake).len(), 1);
    // A minute on it runs again, works, and is reported.
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, PREPARE_AGAIN_MS),
        removed()
    );
    assert_eq!(execs(&fake).len(), 2);
}

#[test]
fn a_worktree_being_removed_is_not_removed_twice_at_once() {
    let (fake, mut part) = done_on_mac();
    let kind = FolderKind::Worktree {
        checkout: CHECKOUT.into(),
    };
    let w = on_mac(kind, WORKTREE, None);
    let Outcome::Later { work, .. } = part.carry_out(&remove_on_mac(), &w, 0) else {
        panic!("no work");
    };
    assert_eq!(part.carry_out(&remove_on_mac(), &w, 0), Outcome::done());
    assert_eq!(part.settled(work.wait(), &w, 1), removed());
    assert_eq!(execs(&fake).len(), 1);
}

#[test]
fn a_folder_being_prepared_is_not_prepared_twice_at_once() {
    let (fake, mut part) = done_on_mac();
    let w = on_mac(FolderKind::Main, CHECKOUT, None);
    let effect = Effect::Prepare {
        issue: issue(),
        folder: folder(),
    };
    let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
        panic!("no work");
    };
    assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
    assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done());
    assert_eq!(part.settled(work.wait(), &w, 1), prepared());
    assert_eq!(execs(&fake).len(), 1);
}

#[test]
fn a_preparation_that_fails_holds_back_no_start_on_its_machine() {
    let fake =
        FakeRunner::default().exec_fails(RunnerError::Other("sh exited 1 on this machine".into()));
    let mut part = part(fake.clone());
    let w = world(FolderKind::Main, Path::new(CHECKOUT), LOCAL, None);
    assert_eq!(
        failed(prepare(&mut part, &w, 0)),
        format!("cannot prepare {CHECKOUT}: sh exited 1 on this machine")
    );
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &issue(),
            Some(&folder()),
        )
        .expect("launch");
    let run = Effect::Run {
        launch: Box::new(launch),
        runtime: "fake".into(),
        program: Program {
            argv: vec!["cat".into()],
            env: vec![],
        },
        before: None,
        resume: None,
    };
    let Outcome::Done { events, .. } = carry_out_here(&mut part, &run, &w, 1) else {
        panic!("not started");
    };
    assert!(
        matches!(events.as_slice(), [Event::AgentStarted { .. }]),
        "{events:?}"
    );
    assert_eq!(fake.starts().lock().expect("lock").len(), 1);
}

#[test]
fn a_worktree_whose_checkout_is_gone_is_removed_as_a_folder_and_nothing_else() {
    for gone in ["deleted", "not-a-repository"] {
        let r = repos(&format!("checkout-{gone}"));
        let mut part = part(Local::new(&r.root));
        let w = worktree_world(&r, LOCAL, None);
        assert_eq!(prepare(&mut part, &w, 0), prepared());
        let wt = r.worktree(1);
        std::fs::write(wt.join("notes.txt"), "the dragon\n").expect("write");
        // A neighbour of the worktree, which the removal must leave alone.
        std::fs::create_dir_all(r.worktree(2)).expect("mkdir");
        std::fs::write(r.worktree(2).join("keep"), "Nobby's\n").expect("write");
        // The person deletes the checkout, or clones it again elsewhere and
        // leaves a plain folder at its old path.
        std::fs::remove_dir_all(&r.watch).expect("rm");
        if gone == "not-a-repository" {
            std::fs::create_dir_all(&r.watch).expect("mkdir");
            std::fs::write(r.watch.join("README"), "moved to Pseudopolis Yard\n").expect("write");
        }
        let remove = Effect::RemoveWorktree {
            folder: folder(),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            checkout: r.watch.display().to_string(),
            path: wt.display().to_string(),
        };
        assert_eq!(
            carry_out_here(&mut part, &remove, &w, 1),
            removed(),
            "{gone}"
        );
        assert!(!wt.exists(), "{gone}");
        assert!(r.worktree(2).join("keep").exists(), "{gone}");
        assert!(r.origin.exists() && r.seed.exists(), "{gone}");
        if gone == "not-a-repository" {
            assert!(r.watch.join("README").exists());
        }
        // Gone already: it is reported removed again.
        assert_eq!(
            carry_out_here(&mut part, &remove, &w, 2),
            removed(),
            "{gone}"
        );
        // Another repository at the path, inside the worktrees folder, goes
        // as a folder too: nothing but temet-work's worktrees lies there.
        git(&r.root, &["init", "--quiet", wt.to_str().expect("utf-8")]);
        assert_eq!(
            carry_out_here(&mut part, &remove, &w, 3),
            removed(),
            "{gone}"
        );
        assert!(!wt.exists(), "{gone}");
    }
}

/// The person deletes the checkout of `r` and clones it again at the same
/// path: a worktree made before points at a git folder that is gone.
fn clone_again_in_place(r: &Repos) {
    std::fs::remove_dir_all(&r.watch).expect("rm");
    git(&r.root, &["clone", "--quiet", "origin.git", "watch"]);
}

/// Whether the folder at `wt` is a worktree of `r`'s checkout as it is now.
fn worktree_of_checkout(r: &Repos, wt: &Path) -> bool {
    let common = git_status(
        wt,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    common.0 && Path::new(&common.1).canonicalize().ok() == r.watch.join(".git").canonicalize().ok()
}

#[test]
fn a_worktree_of_a_checkout_cloned_again_in_place_or_a_plain_folder_is_made_again() {
    for left in ["cloned-again", "plain-folder", "another-repository"] {
        let r = repos(&format!("again-{left}"));
        let mut part = part(Local::new(&r.root));
        let w = worktree_world(&r, LOCAL, None);
        let wt = r.worktree(1);
        match left {
            "cloned-again" => {
                assert_eq!(prepare(&mut part, &w, 0), prepared());
                clone_again_in_place(&r);
                assert!(!worktree_of_checkout(&r, &wt), "stale before");
            }
            "plain-folder" => {
                std::fs::create_dir_all(&wt).expect("mkdir");
                std::fs::write(wt.join("notes.txt"), "the dragon\n").expect("write");
            }
            _ => {
                git(&r.root, &["init", "--quiet", wt.to_str().expect("utf-8")]);
            }
        }
        // Prepared again, a minute after any failure: made anew of the
        // checkout as it is now, at origin's head.
        assert_eq!(
            prepare(&mut part, &w, PREPARE_AGAIN_MS),
            prepared(),
            "{left}"
        );
        assert!(worktree_of_checkout(&r, &wt), "{left}");
        assert_eq!(
            git(&wt, &["rev-parse", "HEAD"]),
            git(&r.origin, &["rev-parse", "main"]),
            "{left}"
        );
        assert!(!wt.join("notes.txt").exists(), "{left}");
        assert!(
            r.watch.join("README").exists() && r.origin.exists(),
            "{left}"
        );
    }
}

#[test]
fn a_worktree_of_a_checkout_cloned_again_in_place_or_a_plain_folder_is_removed_as_a_folder() {
    for left in ["cloned-again", "plain-folder"] {
        let r = repos(&format!("remove-{left}"));
        let mut part = part(Local::new(&r.root));
        let w = worktree_world(&r, LOCAL, None);
        let wt = r.worktree(1);
        assert_eq!(prepare(&mut part, &w, 0), prepared());
        if left == "cloned-again" {
            clone_again_in_place(&r);
        } else {
            git(
                &r.watch,
                &["worktree", "remove", "--force", wt.to_str().expect("utf-8")],
            );
            std::fs::create_dir_all(&wt).expect("mkdir");
            std::fs::write(wt.join("notes.txt"), "the dragon\n").expect("write");
        }
        let remove = Effect::RemoveWorktree {
            folder: folder(),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            checkout: r.watch.display().to_string(),
            path: wt.display().to_string(),
        };
        assert_eq!(
            carry_out_here(&mut part, &remove, &w, 1),
            removed(),
            "{left}"
        );
        assert!(!wt.exists(), "{left}");
        assert!(r.watch.join("README").exists(), "{left}");
        // The checkout lists itself alone.
        assert_eq!(
            git(&r.watch, &["worktree", "list", "--porcelain"])
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count(),
            1,
            "{left}"
        );
    }
}

#[test]
fn a_folder_is_removed_only_under_the_worktrees_folder_with_no_trailing_slash_or_link() {
    let r = repos("confined");
    let mut part = part(Local::new(&r.root));
    let mut w = worktree_world(&r, LOCAL, None);
    let root = r.root.join("worktrees");
    std::fs::create_dir_all(root.join("watch")).expect("mkdir");
    // The person's own things, outside the worktrees folder.
    let own = r.root.join("vimes");
    std::fs::create_dir_all(own.join("notes")).expect("mkdir");
    std::fs::write(own.join("notes/keep"), "Sybil\n").expect("write");
    let link = root.join("watch/2");
    std::os::unix::fs::symlink(own.join("notes"), &link).expect("symlink");
    let through = root.join("watch/through");
    std::os::unix::fs::symlink(&own, &through).expect("symlink");
    let remove = |path: String| Effect::RemoveWorktree {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        checkout: r.watch.display().to_string(),
        path,
    };
    for (path, said) in [
        (
            own.join("notes").display().to_string(),
            "does not lie under the worktrees folder",
        ),
        (
            format!("{}/../../vimes/notes", root.join("watch").display()),
            "does not lie under",
        ),
        (link.display().to_string(), "is a symbolic link"),
        (format!("{}/", link.display()), "ends in a slash"),
        (
            through.join("notes").display().to_string(),
            "does not lie under",
        ),
        (root.display().to_string(), "does not lie under"),
    ] {
        let Outcome::Failed(why) = carry_out_here(&mut part, &remove(path.clone()), &w, 0) else {
            panic!("{path} is not removed")
        };
        assert!(why.contains(said), "{path}: {why}");
        assert!(own.join("notes/keep").exists(), "{path}");
        // Each refusal is answered for a minute; the next is asked later.
        part = self::part(Local::new(&r.root));
    }
    // With no worktrees folder named, nothing is removed as a folder.
    w.worktrees = None;
    let plain = root.join("watch/3");
    std::fs::create_dir_all(&plain).expect("mkdir");
    let Outcome::Failed(why) =
        carry_out_here(&mut part, &remove(plain.display().to_string()), &w, 0)
    else {
        panic!("removed with no worktrees folder")
    };
    assert!(
        why.contains("the daemon names no worktrees folder"),
        "{why}"
    );
    assert!(plain.exists());
}

#[test]
fn a_removal_that_fails_on_a_machine_the_configuration_no_longer_lists_is_given_up() {
    let fake = FakeRunner::default().exec_fails(RunnerError::Other("mac is not known".into()));
    let mut part = part(fake.clone());
    let kind = FolderKind::Worktree {
        checkout: CHECKOUT.into(),
    };
    let mut w = on_mac(kind, WORKTREE, None);
    // The configuration lists no checkout on mac any more.
    w.apply(&Event::FolderRemoved { folder: folder() });
    assert!(!w.machine_listed(&MachineId::new("mac")));
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, 0),
        Outcome::Done {
            events: vec![Event::WorktreeLeft { folder: folder() }],
            effects: Vec::new(),
        }
    );
    assert_eq!(execs(&fake).len(), 1, "it was tried once");
    assert_eq!(part.problem(), None);
}

#[test]
fn a_switch_back_that_fails_is_not_reported_and_runs_again_a_minute_later_until_it_works() {
    let fake = FakeRunner::default()
        .prints("-c", "done\n")
        .exec_fails(RunnerError::Other("mac cannot be reached".into()));
    let mut part = part(fake.clone());
    let w = on_mac(FolderKind::Main, CHECKOUT, None);
    let back = Effect::SwitchBack {
        machine: MachineId::new("mac"),
        path: CHECKOUT.into(),
    };
    let why = format!(
        "{CHECKOUT} on mac was not switched back to its default branch: mac cannot be reached"
    );
    assert_eq!(
        carry_out_here(&mut part, &back, &w, 0),
        Outcome::Failed(why.clone()),
        "no SwitchBackFinished"
    );
    // Asked again within the minute: the reason stands, and nothing runs.
    let fake = fake.exec_works();
    assert_eq!(
        carry_out_here(&mut part, &back, &w, PREPARE_AGAIN_MS - 1),
        Outcome::Failed(why)
    );
    assert_eq!(execs(&fake).len(), 1);
    // A minute on it runs again, works, and is reported.
    assert_eq!(
        carry_out_here(&mut part, &back, &w, PREPARE_AGAIN_MS),
        switched_back("mac", CHECKOUT)
    );
    assert_eq!(execs(&fake).len(), 2);
}

#[test]
fn a_main_folder_being_switched_back_is_not_switched_twice_at_once() {
    let (fake, mut part) = done_on_mac();
    let w = World {
        worktrees: Some(WORKTREES.into()),
        ..on_mac(FolderKind::Main, CHECKOUT, None)
    };
    let back = Effect::SwitchBack {
        machine: MachineId::new("mac"),
        path: CHECKOUT.into(),
    };
    let Outcome::Later { work, .. } = part.carry_out(&back, &w, 0) else {
        panic!("no work");
    };
    assert_eq!(part.carry_out(&back, &w, 0), Outcome::done());
    assert_eq!(
        part.settled(work.wait(), &w, 1),
        switched_back("mac", CHECKOUT)
    );
    assert_eq!(execs(&fake).len(), 1);
}

/// Where the daemon clones the checkout of `r`'s project `watch`: `folders_in`
/// is the test's `src`.
fn clone_place(r: &Repos) -> PathBuf {
    r.root.join("src/watch")
}

/// The working folder a clone into [`clone_place`] is made in.
fn cloning(r: &Repos) -> PathBuf {
    r.root.join("src/.watch.cloning")
}

/// A world with worktrees `watch-1`..`watch-N` of `checkout`, which the daemon
/// clones from `r`'s `origin.git` when it is missing, the project's `setup`
/// when one is given, and the project's file read when `read`.
fn clone_world(r: &Repos, n: u32, checkout: &Path, setup: Option<&str>, read: bool) -> World {
    let kind = FolderKind::Worktree {
        checkout: checkout.display().to_string(),
    };
    let mut w = world(kind.clone(), &r.worktree(1), LOCAL, None);
    for k in 2..=n {
        w.apply(&Event::FolderAdded {
            folder: FolderId::new(format!("watch-{k}")),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            path: r.worktree(k).display().to_string(),
            kind: kind.clone(),
        });
    }
    for k in 1..=n {
        w.apply(&Event::FolderClones {
            folder: FolderId::new(format!("watch-{k}")),
            clones: true,
        });
    }
    w.clone_addresses
        .insert(ProjectId::new("watch"), r.origin.display().to_string());
    if read {
        read_project_file(&mut w);
    }
    if let Some(setup) = setup {
        set_setup(&mut w, setup);
    }
    w
}

/// The project's `setup`, as its file gives it.
fn set_setup(w: &mut World, setup: &str) {
    w.apply(&Event::SettingSet {
        scope: Scope::Project(ProjectId::new("watch")),
        role: None,
        key: "setup".into(),
        value: Value::Text(setup.into()),
        by: "file".into(),
    });
}

/// The project's file read, as the code-host part reports it: this one has none.
fn read_project_file(w: &mut World) {
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "github".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("github".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("watch"),
        commit: "4f1c0a2e9b7d3c5a1e0f".into(),
        text: None,
        briefs: Default::default(),
    });
}

/// Whether the clone at `checkout` still carries the mark of a setup not yet
/// passed.
fn marked(checkout: &Path) -> bool {
    checkout.join(".git/temet-work-setup").exists()
}

const HOOKS: &str = "git config core.hooksPath scripts/hooks";

#[test]
fn a_missing_checkout_is_cloned_set_up_and_its_three_worktrees_prepared() {
    let r = repos("clone-three");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let checkout = clone_place(&r);
    let w = clone_world(&r, 3, &checkout, Some(HOOKS), true);
    // The three preparations run at once, as the core asks for them.
    let works: Vec<_> = (1..=3)
        .map(|k| {
            let e = Effect::Prepare {
                issue: IssueId::new("watch", format!("1{k}")),
                folder: FolderId::new(format!("watch-{k}")),
            };
            match part.carry_out(&e, &w, 0) {
                Outcome::Later { work, .. } => work,
                other => panic!("{other:?}"),
            }
        })
        .collect();
    let notes: Vec<_> = works
        .into_iter()
        .map(|work| std::thread::spawn(move || work.wait()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().expect("no panic"))
        .collect();
    for (k, note) in (1..=3).zip(notes) {
        assert_eq!(
            without_commit(part.settled(note, &w, 1)),
            Outcome::Done {
                events: vec![Event::FolderPrepared {
                    folder: FolderId::new(format!("watch-{k}")),
                    issue: IssueId::new("watch", format!("1{k}")),
                    commit: None,
                }],
                effects: Vec::new(),
            }
        );
    }
    assert_eq!(
        git(&checkout, &["config", "--get", "remote.origin.url"]),
        r.origin.display().to_string()
    );
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        "scripts/hooks"
    );
    assert!(!marked(&checkout), "the mark goes once the setup passed");
    assert!(!cloning(&r).exists(), "no working folder is left");
    let main = git(&r.origin, &["rev-parse", "main"]);
    let listed = git(&checkout, &["worktree", "list", "--porcelain"]);
    for k in 1..=3 {
        assert!(detached_at(&r.worktree(k), &main));
        assert!(
            listed.contains(&r.worktree(k).display().to_string()),
            "{listed}"
        );
    }
}

#[test]
fn a_missing_main_folder_is_cloned_and_prepared() {
    let r = repos("clone-main");
    let mut part = part(Local::new(&r.root));
    let checkout = clone_place(&r);
    let mut w = world(FolderKind::Main, &checkout, LOCAL, None);
    w.apply(&Event::FolderClones {
        folder: folder(),
        clones: true,
    });
    w.clone_addresses
        .insert(ProjectId::new("watch"), r.origin.display().to_string());
    read_project_file(&mut w);
    set_setup(&mut w, HOOKS);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    assert_eq!(
        git(&checkout, &["symbolic-ref", "--short", "HEAD"]),
        "main",
        "on its default branch"
    );
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        "scripts/hooks"
    );
    assert!(!marked(&checkout));
    assert!(!cloning(&r).exists());
}

#[test]
fn a_folder_to_clone_waits_for_the_project_file_to_be_read() {
    let r = repos("clone-waits");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let checkout = clone_place(&r);
    let mut w = clone_world(&r, 1, &checkout, None, false);
    let why = format!(
        "watch#12 waits for watch's .temet-work/config.toml to be read before it may clone {}",
        checkout.display()
    );
    assert_eq!(failed(prepare(&mut part, &w, 0)), why);
    assert_eq!(local.runs(), 0, "nothing runs");
    assert!(!checkout.exists() && !cloning(&r).exists());
    // Asked again straight after, it is not held for a minute.
    read_project_file(&mut w);
    set_setup(&mut w, HOOKS);
    assert_eq!(prepare(&mut part, &w, 1), prepared());
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        "scripts/hooks"
    );
    assert!(!marked(&checkout));
}

#[test]
fn a_leftover_working_folder_is_removed_and_the_clone_then_succeeds() {
    let r = repos("clone-leftover");
    let mut part = part(Local::new(&r.root));
    let checkout = clone_place(&r);
    // A clone ended part way: its working folder is left, with a stray file.
    std::fs::create_dir_all(cloning(&r).join(".git")).expect("mkdir");
    std::fs::write(cloning(&r).join("stray"), "half a clone\n").expect("write");
    let w = clone_world(&r, 1, &checkout, None, true);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    assert!(!cloning(&r).exists());
    assert!(!checkout.join("stray").exists());
    assert_eq!(
        git(&checkout, &["config", "--get", "remote.origin.url"]),
        r.origin.display().to_string()
    );
}

#[test]
fn a_checkout_left_with_its_marker_runs_setup_before_anything_else() {
    let r = repos("clone-marked");
    let mut part = part(Local::new(&r.root));
    let checkout = clone_place(&r);
    // A clone moved into place whose setup never passed.
    std::fs::create_dir_all(checkout.parent().expect("parent")).expect("mkdir");
    git(
        &r.root,
        &[
            "clone",
            "--quiet",
            "origin.git",
            checkout.to_str().expect("path"),
        ],
    );
    std::fs::write(checkout.join(".git/temet-work-setup"), "").expect("mark");
    let w = clone_world(&r, 1, &checkout, Some(HOOKS), true);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        "scripts/hooks"
    );
    assert!(!marked(&checkout));
}

#[test]
fn an_existing_checkout_marked_to_clone_is_used_as_it_is() {
    let r = repos("clone-existing");
    let mut part = part(Local::new(&r.root));
    std::fs::write(r.watch.join("notes.txt"), "Vimes' own\n").expect("write");
    let w = clone_world(&r, 1, &r.watch, Some("pwd > ../setup-ran"), true);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    assert!(
        r.watch.join("notes.txt").exists(),
        "the person's file stays"
    );
    assert!(!r.root.join(".watch.cloning").exists(), "no clone ran");
    // Only the worktree is set up, as for any checkout.
    assert!(
        !r.root.join("setup-ran").exists(),
        "no setup in the checkout"
    );
    assert!(r.root.join("worktrees/watch/setup-ran").exists());
    let main = git(&r.origin, &["rev-parse", "main"]);
    assert!(detached_at(&r.worktree(1), &main));
}

#[test]
fn a_cloned_checkouts_worktree_is_removed_and_the_clone_stays() {
    let r = repos("clone-remove");
    let mut part = part(Local::new(&r.root));
    let checkout = clone_place(&r);
    let w = clone_world(&r, 1, &checkout, None, true);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let wt = r.worktree(1);
    let remove = Effect::RemoveWorktree {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        checkout: checkout.display().to_string(),
        path: wt.display().to_string(),
    };
    assert_eq!(carry_out_here(&mut part, &remove, &w, 1), removed());
    assert!(!wt.exists());
    assert!(checkout.join("README").exists(), "the clone stays");
}

#[test]
fn a_clone_that_fails_names_the_checkout_and_gits_last_line_and_is_tried_after_a_minute() {
    let r = repos("clone-fails");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let checkout = clone_place(&r);
    let mut w = clone_world(&r, 1, &checkout, None, true);
    let nowhere = r.root.join("klatch.git").display().to_string();
    w.clone_addresses
        .insert(ProjectId::new("watch"), nowhere.clone());
    let why = failed(prepare(&mut part, &w, 0));
    assert!(
        why.starts_with(&format!(
            "git clone {nowhere} into {} exited 128; its last lines: ",
            checkout.display()
        )),
        "{why}"
    );
    assert!(why.contains("klatch.git"), "git's own last line: {why}");
    assert!(!checkout.exists() && !cloning(&r).exists());
    assert_eq!(local.runs(), 1);
    // Within a minute nothing runs; a minute on, with a good address, it passes.
    assert_eq!(failed(prepare(&mut part, &w, PREPARE_AGAIN_MS - 1)), why);
    assert_eq!(local.runs(), 1);
    w.clone_addresses
        .insert(ProjectId::new("watch"), r.origin.display().to_string());
    assert_eq!(prepare(&mut part, &w, PREPARE_AGAIN_MS), prepared());
    assert!(checkout.join("README").exists());
}

#[test]
fn a_failing_setup_in_a_new_clone_names_the_checkout_and_last_line_and_prepares_nothing_until_it_passes()
 {
    let r = repos("clone-setup-fails");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let checkout = clone_place(&r);
    let broken = "echo broken hooks >&2; exit 3";
    let w = clone_world(&r, 1, &checkout, Some(broken), true);
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "setup `{broken}` in {} exited 3; its last lines: broken hooks",
            checkout.display()
        )
    );
    assert_eq!(local.runs(), 1, "no worktree step after the failed setup");
    assert!(!r.worktree(1).exists(), "no worktree is made");
    assert!(marked(&checkout), "the mark holds the setup owed");
    // A minute on, with a setup that passes, the clone is set up first.
    let w = clone_world(&r, 1, &checkout, Some(HOOKS), true);
    assert_eq!(prepare(&mut part, &w, PREPARE_AGAIN_MS), prepared());
    assert!(!marked(&checkout));
    assert_eq!(
        git(&checkout, &["config", "--get", "core.hooksPath"]),
        "scripts/hooks"
    );
    assert!(r.worktree(1).exists());
}

#[test]
fn folder_failures_back_off_to_thirty_minutes_and_reset_after_success() {
    for operation in ["prepare", "switch", "remove"] {
        let fake = FakeRunner::default()
            .prints("-c", "done\n")
            .exec_fails(RunnerError::Other("connection refused".into()));
        let mut part = part(fake.clone());
        let kind = if operation == "remove" {
            FolderKind::Worktree {
                checkout: CHECKOUT.into(),
            }
        } else {
            FolderKind::Main
        };
        let path = if operation == "remove" {
            WORKTREE
        } else {
            CHECKOUT
        };
        let w = on_mac(kind, path, None);
        let effect = match operation {
            "prepare" => Effect::Prepare {
                issue: issue(),
                folder: folder(),
            },
            "switch" => Effect::SwitchBack {
                machine: MachineId::new("mac"),
                path: CHECKOUT.into(),
            },
            _ => remove_on_mac(),
        };
        let mut at = 0;
        for (n, delay) in [
            60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
        ]
        .into_iter()
        .enumerate()
        {
            let why = failed(carry_out_here(&mut part, &effect, &w, at));
            assert!(why.contains("connection refused"), "{operation}: {why}");
            assert_eq!(execs(&fake).len(), n + 1, "{operation}");
            let problem = part.problem().expect("retry is visible");
            assert!(
                problem.contains(&format!("failed {} time(s)", n + 1)),
                "{problem}"
            );
            assert!(
                problem.contains(&format!("next attempt at {} ms", at + delay)),
                "{problem}"
            );
            assert_eq!(
                carry_out_here(&mut part, &effect, &w, at + delay - 1),
                Outcome::Failed(why)
            );
            assert_eq!(execs(&fake).len(), n + 1, "{operation}: no early retry");
            at += delay;
        }
        let fake = fake.exec_works();
        assert!(matches!(
            carry_out_here(&mut part, &effect, &w, at),
            Outcome::Done { .. }
        ));
        assert!(
            part.problem().is_none(),
            "success clears the problem: {:?}",
            part.problem()
        );
        let fake = fake.exec_fails(RunnerError::Other("connection refused again".into()));
        failed(carry_out_here(&mut part, &effect, &w, at + 1));
        let problem = part.problem().expect("new failure");
        assert!(problem.contains("failed 1 time(s)"), "{problem}");
        let calls = execs(&fake).len();
        failed(carry_out_here(&mut part, &effect, &w, at + 60_000));
        assert_eq!(execs(&fake).len(), calls);
        let fake = fake.exec_works();
        assert!(matches!(
            carry_out_here(&mut part, &effect, &w, at + 60_001),
            Outcome::Done { .. }
        ));
        assert_eq!(
            execs(&fake).len(),
            calls + 1,
            "{operation}: back to a minute"
        );
    }
}

/// Runs `program` on this machine as the part would, and reads its verdict.
fn verdict(r: &Repos, program: &Program) -> Option<runner::prepare::Said> {
    let out = Local::new(&r.root).exec(None, program).expect("it runs");
    runner::prepare::said(&out)
}

/// The readers' folder of watch under the test's folder, and the readers'
/// folder it is in.
fn readers_of_watch(r: &Repos) -> (PathBuf, PathBuf) {
    let readers = r.root.join("readers");
    (readers.join("watch"), readers)
}

/// The program that makes and refreshes the readers' folder of watch.
fn readers_folder(r: &Repos) -> Program {
    let (path, readers) = readers_of_watch(r);
    runner::prepare::readers_folder(
        &r.watch.display().to_string(),
        &path.display().to_string(),
        &readers.display().to_string(),
    )
}

#[test]
fn a_plain_readers_folder_is_replaced_by_a_worktree_at_origins_head_and_moved_on_to_a_newer_one() {
    let r = repos("readers");
    let (path, _) = readers_of_watch(&r);
    std::fs::create_dir_all(path.join("scratch")).expect("mkdir");
    std::fs::write(path.join("notes.txt"), "the dragon\n").expect("write");
    std::fs::write(path.join("scratch/plan"), "find it\n").expect("write");
    let main = git(&r.origin, &["rev-parse", "main"]);
    assert_eq!(
        verdict(&r, &readers_folder(&r)),
        Some(runner::prepare::Said::Done {
            commit: Some(main.clone())
        })
    );
    assert!(detached_at(&path, &main));
    assert!(worktree_of_checkout(&r, &path));
    assert!(!path.join("notes.txt").exists() && !path.join("scratch").exists());
    assert_eq!(git(&path, &["status", "--porcelain"]), "");
    std::fs::write(path.join("README"), "Nobby was here\n").expect("write");
    let head = push_to_origin(&r, "The Night Watch, at Pseudopolis Yard\n");
    assert!(matches!(
        verdict(&r, &readers_folder(&r)),
        Some(runner::prepare::Said::Done { .. })
    ));
    assert!(detached_at(&path, &head));
    assert_eq!(
        std::fs::read_to_string(path.join("README")).expect("read"),
        "The Night Watch, at Pseudopolis Yard\n"
    );
}

/// The program that refreshes the readers' folder of watch while readers run in it.
fn refresh_readers_folder(r: &Repos) -> Program {
    let (path, _) = readers_of_watch(r);
    runner::prepare::refresh_readers_folder(
        &r.watch.display().to_string(),
        &path.display().to_string(),
    )
}

#[test]
fn a_readers_folder_in_use_moves_to_the_newer_head_and_a_plain_one_is_left_as_it_stands() {
    let r = repos("readers-in-use");
    let (path, _) = readers_of_watch(&r);
    std::fs::create_dir_all(&path).expect("mkdir");
    std::fs::write(path.join("notes.txt"), "the dragon\n").expect("write");
    assert_eq!(
        verdict(&r, &refresh_readers_folder(&r)),
        Some(runner::prepare::Said::Done { commit: None })
    );
    assert_eq!(
        std::fs::read_to_string(path.join("notes.txt")).expect("read"),
        "the dragon\n"
    );
    assert!(!path.join(".git").exists(), "still a plain folder");
    std::fs::remove_dir_all(&path).expect("rm");
    assert!(matches!(
        verdict(&r, &readers_folder(&r)),
        Some(runner::prepare::Said::Done { .. })
    ));
    let head = push_to_origin(&r, "The Night Watch, at Pseudopolis Yard\n");
    assert_eq!(
        verdict(&r, &refresh_readers_folder(&r)),
        Some(runner::prepare::Said::Done {
            commit: Some(head.clone())
        })
    );
    assert!(detached_at(&path, &head));
}

/// Writes `text` at `rel` under `dir`, making its folders.
fn put(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

fn read(dir: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(rel)).ok()
}

#[test]
fn a_work_folder_gets_the_instruction_files_its_checkout_ignores_and_nothing_else() {
    let r = repos("instructions");
    put(&r.seed, "AGENTS.md", "How the Watch works\n");
    put(&r.seed, ".claude/rules/oath.md", "Keep the peace\n");
    put(&r.seed, ".gitignore", "target/\nCLAUDE.local.md\n");
    git(&r.seed, &["add", "."]);
    git(&r.seed, &["commit", "--quiet", "-m", "Write the oath down"]);
    git(&r.seed, &["push", "--quiet", "../origin.git", "main"]);
    git(&r.watch, &["pull", "--quiet", "--ff-only"]);
    put(
        &r.watch,
        ".git/info/exclude",
        ".claude/rules/\n.claude/agents/carrot.md\n.claude/skills/\nCLAUDE.md\n",
    );
    put(
        &r.watch,
        ".gitignore",
        "target/\nCLAUDE.local.md\n.claude/commands/\n",
    );
    let copied = [
        ("CLAUDE.md", "Vimes's rules\n"),
        ("CLAUDE.local.md", "Vimes's own notes\n"),
        (".claude/rules/patrol.md", "Walk the beat\n"),
        (".claude/agents/carrot.md", "An honest constable\n"),
        (".claude/skills/clacks/SKILL.md", "Send a clacks\n"),
        (".claude/skills/clacks/codes.txt", "GNU Terry Pratchett\n"),
    ];
    for (rel, text) in copied {
        put(&r.watch, rel, text);
    }
    let left = [
        ".claude/agents/nobby.md",
        ".claude/commands/curfew.md",
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".claude/hooks/check.sh",
        ".claude/worktrees/old/README",
        ".claude/memory/MEMORY.md",
        ".claude/lessons/one.md",
        "README.local",
    ];
    for rel in left {
        put(&r.watch, rel, "not an instruction file\n");
    }
    put(&r.watch, "AGENTS.md", "Vimes's draft\n");
    put(&r.watch, ".claude/rules/oath.md", "Vimes's draft oath\n");

    let (path, _) = readers_of_watch(&r);
    assert!(matches!(
        verdict(&r, &readers_folder(&r)),
        Some(runner::prepare::Said::Done { .. })
    ));
    let mut part = part(Local::new(&r.root));
    let w = worktree_world(&r, LOCAL, None);
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    for dir in [path.clone(), r.worktree(1)] {
        for (rel, text) in copied {
            assert_eq!(read(&dir, rel).as_deref(), Some(text), "{rel} in {dir:?}");
        }
        for rel in left {
            assert!(!dir.join(rel).exists(), "{rel} in {dir:?}");
        }
        assert_eq!(
            read(&dir, "AGENTS.md").as_deref(),
            Some("How the Watch works\n")
        );
        assert_eq!(
            read(&dir, ".claude/rules/oath.md").as_deref(),
            Some("Keep the peace\n")
        );
        assert_eq!(git(&dir, &["status", "--porcelain"]), "");
        assert_eq!(git(&dir, &["clean", "-fdn"]), "");
    }

    std::fs::remove_file(r.watch.join(".claude/rules/patrol.md")).expect("rm");
    std::fs::remove_dir_all(r.watch.join(".claude/skills/clacks")).expect("rm");
    put(&r.watch, "CLAUDE.md", "Vimes's rules, revised\n");
    put(&path, ".claude/rules/nobby.md", "Nobby's own rule\n");
    assert!(matches!(
        verdict(&r, &readers_folder(&r)),
        Some(runner::prepare::Said::Done { .. })
    ));
    assert!(!path.join(".claude/rules/patrol.md").exists());
    assert!(
        !path.join(".claude/skills").exists(),
        "the emptied folders go"
    );
    assert_eq!(
        read(&path, "CLAUDE.md").as_deref(),
        Some("Vimes's rules, revised\n")
    );
    assert_eq!(
        read(&path, "CLAUDE.local.md").as_deref(),
        Some("Vimes's own notes\n"),
        "kept by the clean"
    );
    assert!(!path.join(".claude/commands").exists());
    assert_eq!(
        read(&path, ".claude/rules/oath.md").as_deref(),
        Some("Keep the peace\n")
    );
    assert!(path.join(".claude/rules/nobby.md").exists());
}
