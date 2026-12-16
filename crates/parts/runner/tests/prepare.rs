//! Work folders made ready for an author, a main folder switched back after a
//! merge, and worktrees removed, by the runner part's own programs on real git
//! repositories in a temporary folder, and through the fake runner.

use temet_work_core::Commands as _;

use std::path::{Path, PathBuf};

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

use local::{Local, Repos, git, git_status, part, put, read};

fn repos(case: &str) -> Repos {
    Repos::new("prepare", case)
}

/// The `n`th worktree place under the test's folder, made by the part.
fn worktree(r: &Repos, n: u32) -> PathBuf {
    r.root.join(format!("worktrees/watch/{n}"))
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
        labels: None,
        issue: issue(),
        title: "Find the stolen dragon".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    if let Some(setup) = setup {
        set_setup(&mut w, setup);
    }
    w
}

/// The worktree `watch-1` at the `n`th worktree place, of the checkout `watch`.
fn worktree_world(r: &Repos, n: u32, machine: &str, setup: Option<&str>) -> World {
    let kind = FolderKind::Worktree {
        checkout: r.watch.display().to_string(),
    };
    world(kind, &worktree(r, n), machine, setup)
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

/// Prepares `watch-1` in `w` with a part of its own on this machine, and
/// checks that it is prepared.
fn prepared_here(r: &Repos, w: &World, case: &str) {
    let mut part = local::part(Local::new(&r.root));
    assert_eq!(prepare(&mut part, w, 0), prepared(), "{case}");
}

/// The worktree `name` the part makes in the checkout `watch` by default.
fn issue_worktree(r: &Repos, name: &str) -> PathBuf {
    r.watch.join(".claude/worktrees").join(name)
}

/// The project's stage file, as its file read gives it.
fn set_stage_file(w: &mut World, text: &str) {
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "github".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("watch"),
        commit: "4f1c0a2e9b7d3c5a1e0f".into(),
        text: None,
        briefs: [(temet_work_core::flow::FILE.to_string(), text.to_string())]
            .into_iter()
            .collect(),
    });
}

/// The outcome of preparing `watch-1` for issue `key`, its commit left out.
fn prepare_for(part: &mut Runners, w: &World, key: &str, now_ms: u64) -> Outcome {
    let effect = Effect::Prepare {
        issue: IssueId::new("watch", key),
        folder: folder(),
    };
    let mut outcome = carry_out_here(part, &effect, w, now_ms);
    if let Outcome::Done { events, .. } = &mut outcome {
        for e in events {
            if let Event::FolderPrepared { commit, .. } = e {
                *commit = None;
            }
        }
    }
    outcome
}

fn prepared_for(key: &str) -> Outcome {
    prepared_as(folder(), IssueId::new("watch", key), None)
}

fn prepared() -> Outcome {
    prepared_as(folder(), issue(), None)
}

fn prepared_at(commit: Option<String>) -> Outcome {
    prepared_as(folder(), issue(), commit)
}

fn prepared_as(folder: FolderId, issue: IssueId, commit: Option<String>) -> Outcome {
    Outcome::Done {
        events: vec![Event::FolderPrepared {
            folder,
            issue,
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
    git(dir, &["rev-parse", "HEAD", "--abbrev-ref", "HEAD"]) == format!("{commit}\nHEAD")
}

/// Whether `checkout`'s list of worktrees names `wt`.
fn listed(checkout: &Path, wt: &Path) -> bool {
    git(checkout, &["worktree", "list", "--porcelain"]).contains(&wt.display().to_string())
}

/// The removal of `watch-1`'s worktree at `path` of `checkout` on `machine`.
fn remove(machine: &str, checkout: &Path, path: &Path) -> Effect {
    Effect::RemoveWorktree {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(machine),
        checkout: checkout.display().to_string(),
        path: path.display().to_string(),
    }
}

/// What a removal of `watch-1`'s worktree that worked comes back as.
fn removed() -> Outcome {
    Outcome::Done {
        events: vec![Event::WorktreeRemoved { folder: folder() }],
        effects: Vec::new(),
    }
}

/// Prepares the issues concurrently in successive slots of the same checkout.
fn prepare_together(part: &mut Runners, w: &World, keys: &[&str]) {
    let works: Vec<_> = keys
        .iter()
        .zip(1..)
        .map(|(key, k)| {
            let issue = IssueId::new("watch", *key);
            let folder = FolderId::new(format!("watch-{k}"));
            let expected = prepared_as(folder.clone(), issue.clone(), None);
            match part.carry_out(&Effect::Prepare { issue, folder }, w, 0) {
                Outcome::Later { work, .. } => (work, expected),
                other => panic!("issue-{key}: {other:?}"),
            }
        })
        .collect();
    let notes: Vec<_> = works
        .into_iter()
        .map(|(work, expected)| (std::thread::spawn(move || work.wait()), expected))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(t, expected)| (t.join().expect("no panic"), expected))
        .collect();
    for ((note, expected), key) in notes.into_iter().zip(keys) {
        assert_eq!(
            without_commit(part.settled(note, w, 1)),
            expected,
            "concurrent preparation of issue-{key}"
        );
    }
}

#[test]
fn issue_worktree_picks_open_pull_or_linked_branch_and_skips_forks() {
    let r = repos("issue-branches");
    let head = r.origin_main();
    let main = r.push_to_origin("New watch house");
    let linked = "vimes/linked-lamps";
    let pull = "vimes/fix-lamps";
    let mut part = part(Local::new(&r.root));
    let wt = issue_worktree(&r, "issue-12");
    for (case, recorded, open, link, expected) in [
        ("default", Some(true), false, false, "issue-12"),
        ("remote", Some(true), false, false, "issue-12"),
        ("linked", None, false, true, linked),
        ("fork and link", Some(true), false, true, linked),
        ("open and link", None, true, true, pull),
        ("recorded", Some(false), false, true, pull),
    ] {
        let mut w = worktree_world(&r, 1, LOCAL, None);
        if case != "default" {
            git(
                &r.origin,
                &["update-ref", &format!("refs/heads/{expected}"), &head],
            );
        }
        if let Some(from_fork) = recorded {
            w.issues
                .get_mut(&issue())
                .unwrap()
                .pulls
                .insert(issue().project, "57".into());
            w.apply(&Event::PullBranch {
                issue: issue(),
                repo: issue().project,
                number: "57".into(),
                branch: if from_fork { "carrot/fork" } else { pull }.into(),
                from_fork,
            });
        }
        w.apply(&Event::IssueBranchesRead {
            issue: issue(),
            project: issue().project,
            pulls: open.then(|| pull.to_string()).into_iter().collect(),
            linked: link.then(|| linked.to_string()).into_iter().collect(),
        });
        let commit = if case == "default" { &main } else { &head };
        assert_eq!(
            prepare_raw(&mut part, &w, 0),
            prepared_at(Some(commit.clone())),
            "{case}"
        );
        assert_eq!(
            git(&wt, &["rev-parse", "HEAD", "--abbrev-ref", "HEAD"]),
            format!("{commit}\n{expected}"),
            "{case}"
        );
        assert_eq!(
            carry_out_here(&mut part, &remove(LOCAL, &r.watch, &wt), &w, 0),
            removed(),
            "{case}"
        );
    }
}

#[test]
fn held_branch_waits_naming_folder_and_prepares_once_released() {
    use temet_work_core::view::{View, Wait, WaitKind};
    let r = repos("branch-held");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let mut w = worktree_world(&r, 1, LOCAL, None);
    w.folders.get_mut(&folder()).unwrap().holder = Some(issue());
    let item = w.issues.get_mut(&issue()).unwrap();
    item.folder = Some(folder());
    item.stage = temet_work_core::model::Stage::Working;
    git(&r.watch, &["switch", "-c", "issue-12"]);
    git(&r.watch, &["commit", "--allow-empty", "-m", "Local lamps"]);
    let local_commit = git(&r.watch, &["rev-parse", "HEAD"]);
    assert_eq!(prepare(&mut part, &w, 0), Outcome::done());
    assert!(part.problem().is_none());
    assert!(!issue_worktree(&r, "issue-12").exists());
    w.branch_holds = part.branch_holds();
    let waits = |w: &World| View::new(w, &Default::default()).issues.remove(0).waits;
    let held = Wait {
        kind: WaitKind::BranchInUse,
        words: format!(
            "branch issue-12 is checked out in {}",
            r.watch.canonicalize().unwrap().display()
        ),
    };
    assert!(waits(&w).contains(&held));
    assert_eq!(part.due(&w, 0).next_ms, Some(PREPARE_AGAIN_MS));
    assert_eq!(
        prepare(&mut part, &w, PREPARE_AGAIN_MS - 1),
        Outcome::done()
    );
    assert_eq!(local.runs(), 1);
    git(&r.watch, &["switch", "main"]);
    assert_eq!(
        prepare_raw(&mut part, &w, PREPARE_AGAIN_MS),
        prepared_at(Some(local_commit))
    );
    assert_eq!(local.runs(), 2);
    w.branch_holds = part.branch_holds();
    assert!(w.branch_holds.is_empty() && !waits(&w).contains(&held));
    assert!(part.problem().is_none());

    let (fake, mut part) = done_on_mac();
    let w = worktree_on_mac(None);
    for release in [switch_back_on_mac(), remove_on_mac()] {
        let path = match &release {
            Effect::SwitchBack { path, .. } | Effect::RemoveWorktree { path, .. } => path,
            _ => unreachable!(),
        };
        let before = execs(&fake).len();
        fake.print_next(&format!("held issue-12 {path}"));
        assert_eq!(prepare(&mut part, &w, 0), Outcome::done());
        assert!(matches!(
            carry_out_here(&mut part, &release, &w, 1),
            Outcome::Done { .. }
        ));
        assert_eq!(prepare(&mut part, &w, 2), prepared(), "{release:?}");
        assert_eq!(execs(&fake).len(), before + 3, "{release:?}");
    }
}

#[test]
fn fetch_retries_held_ref_lock_before_counting_failure() {
    let lock = "ref_lock git fetch origin in /watch exited 1\nref lock: /watch/.git/refs/remotes/origin/main.lock";
    let busy = "failed git fetch origin in /watch exited 1\ncannot lock ref 'refs/remotes/origin/main': Unable to create 'main.lock': File exists";
    let denied = "failed git fetch origin in /watch exited 1\npermission denied";
    let disk_full = "failed git fetch origin in /watch exited 1\n\
        cannot lock ref 'refs/remotes/origin/main': Unable to create \
        '/watch/.git/refs/remotes/origin/main.lock': No space left on device";
    for (case, first, later, attempts, success) in [
        ("released", busy, "done", 2, true),
        ("persistent", lock, lock, 4, false),
        ("denied", denied, "done", 1, false),
        ("disk full", disk_full, "done", 1, false),
    ] {
        let fake = FakeRunner::default().prints("-c", later);
        fake.print_next(first);
        let mut part = part(fake.clone()).fetch_lock_waits([std::time::Duration::ZERO; 3]);
        let result = prepare(&mut part, &worktree_on_mac(None), 0);
        assert_eq!(execs(&fake).len(), attempts, "{case}");
        if success {
            assert_eq!(result, prepared(), "{case}");
            assert!(part.problem().is_none(), "{case}");
        } else {
            assert!(failed(result).contains("git fetch"), "{case}");
            assert!(
                part.problem().unwrap().contains("failed 1 time(s)"),
                "{case}"
            );
        }
    }
}

#[test]
fn an_issue_gets_its_own_worktree_on_its_branch_where_the_project_says_set_up_kept_and_removed() {
    let r = repos("worktree");
    git(&r.watch, &["remote", "set-head", "origin", "--delete"]);
    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let pool = add_worktree(&r, 1);
    let w = worktree_world(&r, 1, "mac", Some("pwd > ../setup-ran"));
    let wt = issue_worktree(&r, "issue-12");
    let main = r.origin_main();
    assert_eq!(
        prepare_raw(&mut part, &w, 0),
        prepared_at(Some(main.clone())),
        "the project sets nothing: R/.claude/worktrees/issue-12"
    );
    assert_eq!(git(&wt, &["symbolic-ref", "--short", "HEAD"]), "issue-12");
    assert_eq!(
        git(&wt, &["rev-parse", "HEAD"]),
        main,
        "made at origin's main"
    );
    assert!(listed(&r.watch, &wt));
    assert!(
        !listed(&r.watch, &pool) && !pool.exists(),
        "the pool one is gone"
    );
    assert_eq!(
        git(&r.watch, &["status", "--porcelain"]),
        "",
        "the checkout does not show the worktrees folder"
    );
    assert_eq!(
        git(&r.watch, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
        "refs/remotes/origin/main",
        "origin's HEAD taken from the remote"
    );
    assert_eq!(
        read(&r.watch, ".claude/worktrees/setup-ran")
            .as_deref()
            .map(str::trim),
        Some(wt.display().to_string().as_str()),
        "the setup ran in the worktree"
    );
    let mac = Some("mac".to_string());
    assert_eq!(
        local.machines(),
        [mac.clone(), mac],
        "the git program, then the setup, sent to the folder's machine"
    );

    put(&wt, "README", "Carrot was here\n");
    git(&wt, &["commit", "--quiet", "-am", "Carrot was here"]);
    put(&wt, "notes.txt", "the dragon\n");
    r.push_to_origin("The Night Watch, at Pseudopolis Yard\n");
    let old = add_worktree(&r, 1);
    put(&old, "notes.txt", "The Watch");
    let head = git(&wt, &["rev-parse", "HEAD"]);
    assert_eq!(part.observations().len(), 2);
    assert_eq!(prepare_raw(&mut part, &w, 1), prepared_at(Some(head)));
    assert_eq!(read(&old, "notes.txt").as_deref(), Some("The Watch"));
    let seen = part.observations();
    assert_eq!(seen.len(), 2);
    for (observation, expected) in seen.iter().zip([&old, &wt]) {
        assert!(
            matches!(observation, temet_work_core::unheld::Observation::Worktree { path, dirty: true, .. }
            if Path::new(path) == expected),
            "{observation:?}"
        );
    }
    assert_eq!(read(&wt, "README").as_deref(), Some("Carrot was here\n"));
    assert!(
        wt.join("notes.txt").exists(),
        "a worktree there is kept as it is"
    );

    let head = r.push_to_origin("Nobby was here\n");
    git(&r.origin, &["branch", "issue-13", &head]);
    r.push_to_origin("Colon was here\n");
    assert_eq!(prepare_for(&mut part, &w, "13", 2), prepared_for("13"));
    let other = issue_worktree(&r, "issue-13");
    assert_eq!(
        git(&other, &["rev-parse", "HEAD"]),
        head,
        "from the remote's branch"
    );

    let mut own = worktree_world(&r, 2, LOCAL, None);
    set_stage_file(
        &mut own,
        "[project]\nworktrees = \"wt\"\nbranch = \"fix-{n}\"\nsetup = \"pwd > ../from-file\"\n",
    );
    set_setup(&mut own, "pwd > ../from-settings");
    let fix = r.watch.join("wt/fix-6");
    assert_eq!(
        prepare_for(&mut part, &own, "6", 3),
        prepared_for("6"),
        "the project sets worktrees and branch: R/wt/fix-6"
    );
    assert_eq!(git(&fix, &["symbolic-ref", "--short", "HEAD"]), "fix-6");
    assert!(
        r.watch.join("wt/from-file").exists(),
        "the stage file's setup ran"
    );
    assert!(
        !r.watch.join("wt/from-settings").exists(),
        "and not the settings one"
    );
    assert_eq!(git(&r.watch, &["status", "--porcelain"]), "");

    put(&wt, "notes.txt", "the dragon\n");
    let removal = remove("mac", &r.watch, &wt);
    let left = || Outcome::Done {
        events: vec![Event::WorktreeLeft { folder: folder() }],
        effects: vec![],
    };
    let before = local.runs();
    assert_eq!(carry_out_here(&mut part, &removal, &w, 4), left());
    assert_eq!(read(&wt, "notes.txt").as_deref(), Some("the dragon\n"));
    assert!(listed(&r.watch, &wt));
    std::fs::remove_file(wt.join("notes.txt")).unwrap();
    put(&wt, "README", "Carrot's changes\n");
    assert_eq!(carry_out_here(&mut part, &removal, &w, 4), left());
    assert_eq!(read(&wt, "README").as_deref(), Some("Carrot's changes\n"));
    git(&wt, &["restore", "README"]);
    let exclude = r.watch.join(".git/info/exclude");
    let rules = std::fs::read_to_string(&exclude).unwrap();
    std::fs::write(&exclude, format!("{rules}\nnotes.txt\n")).unwrap();
    put(&wt, "notes.txt", "ignored");
    assert_eq!(carry_out_here(&mut part, &removal, &w, 4), removed());
    assert_eq!(local.runs(), before + 3);
    assert!(!wt.exists());
    assert!(!listed(&r.watch, &wt));
    assert_eq!(
        carry_out_here(&mut part, &removal, &w, 5),
        removed(),
        "removed again"
    );
    assert_eq!(
        carry_out_here(&mut part, &remove(LOCAL, &r.watch, &fix), &own, 6),
        removed(),
        "under the project's own worktrees folder"
    );
    assert!(!fix.exists());

    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let setup = "echo Resolving; echo 'error: no pyproject.toml in Pseudopolis Yard' >&2; exit 3";
    let w = worktree_world(&r, 2, LOCAL, Some(setup));
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "setup `{setup}` in {} exited 3; its last lines: Resolving | error: no \
             pyproject.toml in Pseudopolis Yard",
            wt.display()
        )
    );
    assert_eq!(local.runs(), 2, "the git program, then the setup");
    let again = prepare(&mut part, &w, PREPARE_AGAIN_MS - 1);
    assert_eq!(failed(again), why);
    assert_eq!(local.runs(), 2);
    let later = prepare(&mut part, &w, PREPARE_AGAIN_MS);
    assert_eq!(failed(later), why);
    assert_eq!(local.runs(), 4);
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
fn a_main_folder_is_prepared_only_clean_on_its_default_branch_and_switched_back_after_the_merge() {
    let r = repos("main");
    let watch = r.watch.display().to_string();
    let branch = || git(&r.watch, &["branch", "--show-current"]);

    put(&r.watch, "README", "Vimes's own notes\n");
    put(&r.watch, "cigars.txt", "one left\n");
    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let w = world(
        FolderKind::Main,
        &r.watch,
        LOCAL,
        Some("touch ../setup-ran"),
    );
    assert_eq!(
        failed(prepare(&mut part, &w, 0)),
        format!("watch#12 waits: 2 uncommitted files in {watch}")
    );
    assert_eq!(local.runs(), 1, "no setup");
    assert!(!r.root.join("setup-ran").exists());
    assert_eq!(
        read(&r.watch, "README").as_deref(),
        Some("Vimes's own notes\n")
    );
    assert!(r.watch.join("cigars.txt").exists());
    put(&r.watch, "README", "The Night Watch\n");
    std::fs::remove_file(r.watch.join("cigars.txt")).expect("rm");

    git(&r.watch, &["switch", "--quiet", "-c", "watch-12"]);
    let w = world(FolderKind::Main, &r.watch, LOCAL, None);
    let mut part = local::part(Local::new(&r.root));
    assert_eq!(
        failed(prepare(&mut part, &w, 0)),
        format!("watch#12 waits: {watch} is on branch watch-12, not main")
    );
    assert_eq!(branch(), "watch-12", "it stays on its branch");

    put(&r.watch, "README", "Found the dragon\n");
    git(&r.watch, &["commit", "--quiet", "-am", "Found the dragon"]);
    let mut part = local::part(Local::new(&r.root));
    assert_eq!(
        carry_out_here(&mut part, &switch_back(&r), &w, 0),
        switched_back(LOCAL, &watch)
    );
    assert_eq!(branch(), "main", "switched back after the merge");
    assert_eq!(part.problem(), None);
    assert_eq!(prepare(&mut part, &w, 1), prepared());

    git(&r.watch, &["switch", "--quiet", "watch-12"]);
    put(&r.watch, "cigars.txt", "one left\n");
    let mut part = local::part(Local::new(&r.root));
    assert_eq!(
        carry_out_here(&mut part, &switch_back(&r), &w, 0),
        switched_back(LOCAL, &watch)
    );
    assert_eq!(
        branch(),
        "watch-12",
        "an unclean folder is not switched back"
    );
    assert!(r.watch.join("cigars.txt").exists());
    assert_eq!(
        part.problem(),
        Some(format!(
            "{watch} stays on branch watch-12, not main: it has 1 uncommitted file, and only a \
             clean folder is switched back"
        ))
    );
    std::fs::remove_file(r.watch.join("cigars.txt")).expect("rm");
    git(&r.watch, &["switch", "--quiet", "main"]);
    assert_eq!(prepare(&mut part, &w, 1), prepared());
    assert_eq!(part.problem(), None);

    let mut part = local::part(Local::new(&r.root));
    let w = world(
        FolderKind::Main,
        &r.watch,
        LOCAL,
        Some("pwd > ../setup-ran"),
    );
    let head = git(&r.watch, &["rev-parse", "HEAD"]);
    assert_eq!(prepare_raw(&mut part, &w, 0), prepared_at(Some(head)));
    assert_eq!(
        read(&r.root, "setup-ran").as_deref().map(str::trim),
        Some(watch.as_str()),
        "a clean main folder on its default branch is set up"
    );
    assert_eq!(branch(), "main");
}

/// The person deletes the checkout of `r` and clones it again at the same
/// path: a worktree made before points at a git folder that is gone.
fn clone_again_in_place(r: &Repos) {
    std::fs::remove_dir_all(&r.watch).expect("rm");
    r.clone_watch();
}

/// Adds the `n`th worktree place as a worktree of `r`'s checkout, as a
/// preparation leaves it, and returns its path.
fn add_worktree(r: &Repos, n: u32) -> PathBuf {
    let wt = worktree(r, n);
    let path = wt.to_str().expect("utf-8");
    git(&r.watch, &["worktree", "add", "--quiet", "--detach", path]);
    wt
}

/// Whether the folder at `wt` is a worktree of `r`'s checkout as it is now.
fn worktree_of_checkout(r: &Repos, wt: &Path) -> bool {
    let common = git_status(
        wt,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    common.0 && Path::new(&common.1).canonicalize().ok() == r.watch.join(".git").canonicalize().ok()
}

fn repair_issue_worktrees(r: &Repos) {
    let main = r.push_to_origin("The Night Watch at the new watch house\n");
    let mut w = worktree_world(r, 3, LOCAL, None);
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("watch-2"),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        path: worktree(r, 4).display().to_string(),
        kind: FolderKind::Worktree {
            checkout: r.watch.display().to_string(),
        },
    });
    let other = issue_worktree(r, "issue-15");
    git(&r.root, &["init", "--quiet", other.to_str().unwrap()]);
    let cases = [
        ("cloned-again", "issue-14"),
        ("another-repository", "issue-15"),
    ];
    for (_, branch) in cases {
        put(&issue_worktree(r, branch), "notes.txt", "the dragon\n");
    }
    let mut part = local::part(Local::new(&r.root));
    prepare_together(&mut part, &w, &["14", "15"]);
    for (left, branch) in cases {
        let wt = issue_worktree(r, branch);
        assert!(worktree_of_checkout(r, &wt), "{left}");
        assert_eq!(
            git(&wt, &["rev-parse", "HEAD", "--abbrev-ref", "HEAD"]),
            format!("{main}\n{branch}"),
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
fn a_reclone_repairs_issue_worktrees_and_removal_stays_under_the_worktrees_folder() {
    let r = repos("remove");
    let remove_here = |path: &Path, now_ms: u64| {
        let mut part = local::part(Local::new(&r.root));
        let w = worktree_world(&r, 1, LOCAL, None);
        carry_out_here(&mut part, &remove(LOCAL, &r.watch, path), &w, now_ms)
    };

    let stale = issue_worktree(&r, "issue-14");
    let held = r.root.join("held-issue-14");
    git(
        &r.watch,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            stale.to_str().unwrap(),
        ],
    );
    std::fs::rename(&stale, &held).expect("mv");
    let plain = worktree(&r, 1);
    put(&plain, "notes.txt", "the dragon\n");
    let cloned_again = add_worktree(&r, 2);
    clone_again_in_place(&r);
    std::fs::create_dir_all(stale.parent().unwrap()).expect("mkdir");
    std::fs::rename(&held, &stale).expect("mv");
    assert!(!worktree_of_checkout(&r, &stale), "stale before");
    for (left, wt) in [("plain-folder", &plain), ("cloned-again", &cloned_again)] {
        assert_eq!(remove_here(wt, 1), removed(), "{left}");
        assert!(!wt.exists(), "{left}");
        assert!(r.watch.join("README").exists(), "{left}");
        assert_eq!(
            git(&r.watch, &["worktree", "list", "--porcelain"])
                .lines()
                .filter(|l| l.starts_with("worktree "))
                .count(),
            1,
            "{left}: only the checkout itself"
        );
    }

    repair_issue_worktrees(&r);

    for n in [3, 5] {
        let wt = add_worktree(&r, n);
        put(&wt, "notes.txt", "the dragon\n");
        put(&worktree(&r, n + 1), "keep", "Nobby's\n");
    }
    std::fs::remove_dir_all(&r.watch).expect("rm");
    for (gone, n) in [("deleted", 3), ("not-a-repository", 5)] {
        let wt = worktree(&r, n);
        let beside = worktree(&r, n + 1);
        if gone == "not-a-repository" {
            put(&r.watch, "README", "moved to Pseudopolis Yard\n");
        }
        assert_eq!(remove_here(&wt, 1), removed(), "{gone}");
        assert!(!wt.exists(), "{gone}");
        assert!(beside.join("keep").exists(), "{gone}");
        assert!(r.origin.exists() && r.seed.exists(), "{gone}");
        if gone == "not-a-repository" {
            assert!(r.watch.join("README").exists());
        }
        assert_eq!(remove_here(&wt, 2), removed(), "{gone}");
        git(&r.root, &["init", "--quiet", wt.to_str().expect("utf-8")]);
        assert_eq!(remove_here(&wt, 3), removed(), "{gone}");
        assert!(!wt.exists(), "{gone}");
    }

    clone_again_in_place(&r);
    std::fs::create_dir_all(r.watch.join(".claude/worktrees")).expect("mkdir");
    std::fs::create_dir_all(r.watch.join("wt")).expect("mkdir");
    let root = r.root.join("worktrees");
    let own = r.root.join("vimes");
    put(&own, "notes/keep", "Sybil\n");
    let link = root.join("watch/link");
    std::os::unix::fs::symlink(own.join("notes"), &link).expect("symlink");
    let through = root.join("watch/through");
    std::os::unix::fs::symlink(&own, &through).expect("symlink");
    for (path, said) in [
        (own.join("notes"), "does not lie under the worktrees folder"),
        (
            PathBuf::from(format!(
                "{}/../../vimes/notes",
                root.join("watch").display()
            )),
            "does not lie under",
        ),
        (link.clone(), "is a symbolic link"),
        (
            PathBuf::from(format!("{}/", link.display())),
            "ends in a slash",
        ),
        (through.join("notes"), "does not lie under"),
        (root.clone(), "does not lie under"),
    ] {
        let Outcome::Failed(why) = remove_here(&path, 0) else {
            panic!("{} is not removed", path.display())
        };
        assert!(why.contains(said), "{}: {why}", path.display());
        assert!(own.join("notes/keep").exists(), "{}", path.display());
    }
    let mut w = worktree_world(&r, 1, LOCAL, None);
    w.worktrees = None;
    let mut own_folder = w.clone();
    set_stage_file(&mut own_folder, "[project]\nworktrees = \"wt\"\n");
    for (case, w, plain, removed_at_once) in [
        ("no daemon folder", &w, root.join("watch/plain"), false),
        (
            "the default folder",
            &w,
            r.watch.join(".claude/worktrees/plain"),
            true,
        ),
        (
            "outside the project's own",
            &own_folder,
            r.watch.join(".claude/worktrees/plain"),
            false,
        ),
        (
            "the project's own",
            &own_folder,
            r.watch.join("wt/plain"),
            true,
        ),
    ] {
        std::fs::create_dir_all(&plain).expect("mkdir");
        let mut part = local::part(Local::new(&r.root));
        let outcome = carry_out_here(&mut part, &remove(LOCAL, &r.watch, &plain), w, 0);
        if removed_at_once {
            assert_eq!(outcome, removed(), "{case}");
            assert!(!plain.exists(), "{case}");
        } else {
            let Outcome::Failed(why) = outcome else {
                panic!("{case}: removed")
            };
            assert!(
                why.contains("does not lie under the worktrees folder"),
                "{case}: {why}"
            );
            assert!(plain.exists(), "{case}");
        }
    }
}

const CHECKOUT: &str = "/Users/vimes/watch";
const WORKTREE: &str = "/Users/vimes/.local/state/temet-work/worktrees/watch/1";
const WORKTREES: &str = "/Users/vimes/.local/state/temet-work/worktrees";
const ISSUE_WORKTREES: &str = "/Users/vimes/watch/.claude/worktrees";
const ISSUE_WORKTREE: &str = "/Users/vimes/watch/.claude/worktrees/issue-12";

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

fn worktree_on_mac(setup: Option<&str>) -> World {
    let kind = FolderKind::Worktree {
        checkout: CHECKOUT.into(),
    };
    on_mac(kind, WORKTREE, setup)
}

/// The removal of `watch-1`'s worktree on the machine `mac`.
fn remove_on_mac() -> Effect {
    remove("mac", Path::new(CHECKOUT), Path::new(WORKTREE))
}

fn switch_back_on_mac() -> Effect {
    Effect::SwitchBack {
        machine: MachineId::new("mac"),
        path: CHECKOUT.into(),
    }
}

/// The two scripts the fake was given, each with its arguments, both sent to `mac`.
fn two_on_mac(fake: &FakeRunner) -> [(String, Vec<String>); 2] {
    let sent = execs(fake);
    let [(m1, s1, a1), (m2, s2, a2)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let mac = Some("mac".to_string());
    assert_eq!((m1, m2), (&mac, &mac));
    [(s1.clone(), a1.clone()), (s2.clone(), a2.clone())]
}

#[test]
fn a_folder_on_another_machine_is_prepared_switched_back_and_removed_there() {
    let (fake, mut part) = done_on_mac();
    assert_eq!(
        prepare(&mut part, &worktree_on_mac(Some("uv sync")), 0),
        prepared()
    );
    let [(git, args1), (setup, args2)] = two_on_mac(&fake);
    assert_eq!(
        args1,
        [
            CHECKOUT,
            ISSUE_WORKTREE,
            "issue-12",
            ISSUE_WORKTREES,
            WORKTREE,
            WORKTREES
        ]
    );
    for command in [
        r#"git -C "$checkout" worktree prune"#,
        r#"git -C "$checkout" worktree add -B "$branch" "$path" "origin/$branch""#,
        r#"git -C "$checkout" worktree add "$path" "$branch""#,
        r#"git -C "$checkout" worktree add -b "$branch" "$path" "origin/$default""#,
        r#"fetch_origin "$checkout""#,
        r#"git -C "$1" fetch --quiet origin"#,
        "git -C \"$1\" remote set-head origin --auto",
        r#"remove_tree "$legacy""#,
        r#"LC_ALL=C git -C "$checkout" worktree remove "$1""#,
        r#"git --no-optional-locks -C "$path" status --porcelain=v2 --branch"#,
    ] {
        assert!(git.contains(command), "{command} in {git}");
    }
    assert_eq!(git.matches("status --porcelain=v2").count(), 1);
    for never in [
        "reset --quiet --hard",
        "clean -fdq",
        "worktree remove --force",
        r#"git -C "$path" rev-parse HEAD"#,
    ] {
        assert!(!git.contains(never), "{never} in {git}");
    }
    assert_eq!(args2, [ISSUE_WORKTREE, "uv sync"]);
    assert!(setup.contains(r#"sh -c "$setup""#), "{setup}");

    let (fake, mut part) = done_on_mac();
    let w = on_mac(FolderKind::Main, CHECKOUT, Some("uv sync"));
    assert_eq!(prepare(&mut part, &w, 0), prepared());
    let [(check, args1), (setup, args2)] = two_on_mac(&fake);
    assert_eq!(args1, [CHECKOUT]);
    for command in [
        "git -C \"$1\" status --porcelain",
        r#"git -C "$path" symbolic-ref --quiet --short HEAD"#,
    ] {
        assert!(check.contains(command), "{command} in {check}");
    }
    let body = check
        .split("uncommitted() {")
        .nth(1)
        .expect("the main body");
    for changes in ["reset", "clean", "stash", "switch", "checkout"] {
        assert!(
            !body.contains(&format!("git -C \"$path\" {changes}")),
            "the main folder is not changed by {changes}"
        );
    }
    assert_eq!(args2, [CHECKOUT, "uv sync"]);
    assert!(setup.contains(r#"sh -c "$setup""#), "{setup}");

    let (fake, mut part) = done_on_mac();
    let w = World {
        worktrees: Some(WORKTREES.into()),
        ..on_mac(FolderKind::Main, CHECKOUT, None)
    };
    assert_eq!(
        carry_out_here(&mut part, &switch_back_on_mac(), &w, 0),
        switched_back("mac", CHECKOUT)
    );
    assert_eq!(
        carry_out_here(&mut part, &remove_on_mac(), &w, 0),
        removed()
    );
    let [(switch, args1), (removal, args2)] = two_on_mac(&fake);
    assert_eq!(args1, [CHECKOUT]);
    assert!(
        switch.contains(r#"git -C "$path" switch --quiet "$default""#),
        "{switch}"
    );
    assert_eq!(args2, [CHECKOUT, WORKTREE, WORKTREES]);
    for command in [
        r#"LC_ALL=C git -C "$checkout" worktree remove "$1""#,
        r#"git -C "$checkout" worktree prune"#,
    ] {
        assert!(removal.contains(command), "{command} in {removal}");
    }

    let (fake, mut part) = done_on_mac();
    let issue_removal = remove("mac", Path::new(CHECKOUT), Path::new(ISSUE_WORKTREE));
    assert_eq!(
        carry_out_here(&mut part, &issue_removal, &worktree_on_mac(None), 0),
        removed()
    );
    let sent = execs(&fake);
    assert_eq!(sent.len(), 1, "one removal");
    assert_eq!(sent[0].2, [CHECKOUT, ISSUE_WORKTREE, ISSUE_WORKTREES]);
    unheld_worktrees_on_two_machines();
}

fn unheld_worktrees_on_two_machines() {
    use temet_work_core::host::{Host, Performed};
    let (fake, part) = done_on_mac();
    let mut w = worktree_on_mac(None);
    set_stage_file(&mut w, "[project]\nbranch='issue-{n}'\n");
    let far = FolderId::new("watch-2");
    let mut other = w.folders[&folder()].clone();
    other.id = far.clone();
    other.machine = MachineId::new("far");
    w.folders.insert(far.clone(), other);
    for f in w.folders.values_mut() {
        f.holder = Some(issue());
    }
    let mut h = Host::new(w, vec![Box::new(part)]);
    h.advance(0).unwrap();
    let baseline = execs(&fake).len();
    let run = |h: &mut Host, at, effect: Effect, printed: &str| {
        fake.print_next(printed);
        let before = execs(&fake).len();
        assert!(matches!(
            h.perform(at, &effect).unwrap(),
            Performed::Now(Ok(_))
        ));
        h.advance(at).unwrap();
        assert_eq!(execs(&fake).len(), before + 1, "{effect:?}");
        h.advance(at + 1).unwrap();
        assert_eq!(execs(&fake).len(), before + 1, "idle");
        let view = h.view();
        assert!(!format!("{:?}", view.problems).contains("/Users/"));
        temet_work_core::text::text(h.world(), h.problems())
            .split_once("Problems\n")
            .unwrap()
            .1
            .to_string()
    };
    let prepare = |folder| Effect::Prepare {
        issue: issue(),
        folder,
    };
    let dirty = "legacy dirty\ntarget dirty\ndone\n";
    let first = run(&mut h, 1, prepare(folder()), dirty);
    assert_eq!(first.matches(WORKTREE).count(), 1, "{first}");
    assert!(
        first.contains("watch-1 on mac") && !first.contains(ISSUE_WORKTREE),
        "{first}"
    );
    assert_eq!(
        h.view()
            .problems
            .keys()
            .filter(|k| k.starts_with("unheld worktree "))
            .count(),
        1
    );
    let both = run(&mut h, 3, prepare(far.clone()), dirty);
    assert_eq!(both.matches(WORKTREE).count(), 2, "{both}");
    assert!(both.contains("watch-2 on far"));
    let one = run(
        &mut h,
        5,
        prepare(folder()),
        "legacy clean\ntarget clean\ndone\n",
    );
    assert_eq!(one.matches(WORKTREE).count(), 1);
    assert!(!one.contains("watch-1 on mac"));
    let mut removal = remove("far", Path::new(CHECKOUT), Path::new(WORKTREE));
    if let Effect::RemoveWorktree { folder, .. } = &mut removal {
        *folder = far;
    }
    assert!(!run(&mut h, 7, removal, "done\n").contains(WORKTREE));
    let calls = execs(&fake);
    assert_eq!(calls.len(), baseline + 4);
    assert_eq!(calls[baseline].0.as_deref(), Some("mac"));
    assert_eq!(calls[baseline + 1].0.as_deref(), Some("far"));

    let (fake, mut part) = done_on_mac();
    fake.print_next(dirty);
    fake.print_next("failed setup exited 1\n");
    let w = worktree_on_mac(Some("uv sync"));
    failed(prepare_raw(&mut part, &w, 0));
    assert_eq!(part.observations().len(), 2);
    assert!(part.observations().is_empty());
    assert_eq!(execs(&fake).len(), 2);
}

#[test]
fn a_folder_being_prepared_switched_back_or_removed_is_not_worked_on_twice_at_once() {
    let prepare = Effect::Prepare {
        issue: issue(),
        folder: folder(),
    };
    let main = World {
        worktrees: Some(WORKTREES.into()),
        ..on_mac(FolderKind::Main, CHECKOUT, None)
    };
    for (case, effect, w, done) in [
        (
            "prepare",
            prepare,
            worktree_on_mac(None),
            prepared_for("12"),
        ),
        (
            "switch back",
            switch_back_on_mac(),
            main,
            switched_back("mac", CHECKOUT),
        ),
        ("remove", remove_on_mac(), worktree_on_mac(None), removed()),
    ] {
        let (fake, mut part) = done_on_mac();
        let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
            panic!("{case}: no work");
        };
        assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done(), "{case}");
        assert_eq!(part.carry_out(&effect, &w, 0), Outcome::done(), "{case}");
        assert_eq!(part.settled(work.wait(), &w, 1), done, "{case}");
        assert_eq!(execs(&fake).len(), 1, "{case}");
    }
}

fn a_preparation_that_fails_holds_back_no_start_on_its_machine() {
    let fake =
        FakeRunner::default().exec_fails(RunnerError::Other("sh exited 1 on this machine".into()));
    let mut part = local::part(fake.clone());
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
        matches!(
            events.as_slice(),
            [
                Event::AgentStarted { .. },
                Event::LaunchPending { .. },
                Event::LaunchSettled { .. }
            ]
        ),
        "{events:?}"
    );
    assert_eq!(fake.starts().lock().expect("lock").len(), 1);
}

fn a_removal_that_fails_on_a_machine_the_configuration_no_longer_lists_is_given_up() {
    let fake = FakeRunner::default().exec_fails(RunnerError::Other("mac is not known".into()));
    let mut part = local::part(fake.clone());
    let mut w = worktree_on_mac(None);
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
fn folder_failures_report_nothing_back_off_to_thirty_minutes_and_reset_after_success() {
    a_preparation_that_fails_holds_back_no_start_on_its_machine();
    a_removal_that_fails_on_a_machine_the_configuration_no_longer_lists_is_given_up();
    let unreached = "mac cannot be reached";
    for (operation, effect, w, why, done) in [
        (
            "prepare",
            Effect::Prepare {
                issue: issue(),
                folder: folder(),
            },
            on_mac(FolderKind::Main, CHECKOUT, None),
            format!("cannot prepare {CHECKOUT} on mac: {unreached}"),
            prepared(),
        ),
        (
            "switch",
            switch_back_on_mac(),
            on_mac(FolderKind::Main, CHECKOUT, None),
            format!("{CHECKOUT} on mac was not switched back to its default branch: {unreached}"),
            switched_back("mac", CHECKOUT),
        ),
        (
            "remove",
            remove_on_mac(),
            worktree_on_mac(None),
            format!("cannot remove {WORKTREE} on mac: {unreached}"),
            removed(),
        ),
    ] {
        let fake = FakeRunner::default()
            .prints("-c", "done\n")
            .exec_fails(RunnerError::Other(unreached.into()));
        let mut part = local::part(fake.clone());
        let mut at = 0;
        for (n, delay) in [
            60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                carry_out_here(&mut part, &effect, &w, at),
                Outcome::Failed(why.clone()),
                "{operation}: nothing reported"
            );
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
                Outcome::Failed(why.clone())
            );
            assert_eq!(execs(&fake).len(), n + 1, "{operation}: no early retry");
            at += delay;
        }
        let fake = fake.exec_works();
        assert_eq!(
            without_commit(carry_out_here(&mut part, &effect, &w, at)),
            done,
            "{operation}: until it works"
        );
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
        assert_eq!(
            without_commit(carry_out_here(&mut part, &effect, &w, at + 60_001)),
            done,
            "{operation}: a minute after a new failure"
        );
        assert_eq!(
            execs(&fake).len(),
            calls + 1,
            "{operation}: back to a minute"
        );
    }
}

/// The checkout of the project `watch` that the daemon clones in the clone
/// place `place` under the test's folder.
fn clone_place(r: &Repos, place: &str) -> PathBuf {
    r.root.join(place).join("watch")
}

/// The working folder a clone into [`clone_place`] is made in.
fn cloning(r: &Repos, place: &str) -> PathBuf {
    r.root.join(place).join(".watch.cloning")
}

/// A world with worktrees `watch-1`..`watch-N` of `checkout` at the worktree
/// places `first`.., which the daemon clones from `r`'s `origin.git` when it is
/// missing, the project's `setup` when one is given, and its file read when `read`.
fn clone_world(
    r: &Repos,
    first: u32,
    n: u32,
    checkout: &Path,
    setup: Option<&str>,
    read: bool,
) -> World {
    let kind = FolderKind::Worktree {
        checkout: checkout.display().to_string(),
    };
    let mut w = world(kind.clone(), &worktree(r, first), LOCAL, None);
    for k in 2..=n {
        w.apply(&Event::FolderAdded {
            folder: FolderId::new(format!("watch-{k}")),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            path: worktree(r, first + k - 1).display().to_string(),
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

/// Whether the clone at `checkout` has had the [`HOOKS`] setup.
fn hooked(checkout: &Path) -> bool {
    git(checkout, &["config", "--get", "core.hooksPath"]) == "scripts/hooks"
}

#[test]
fn a_missing_checkout_is_cloned_once_set_up_and_used_and_an_existing_one_as_it_is() {
    let r = repos("clone");
    retry_clone_and_setup(&r);

    let checkout = clone_place(&r, "three");
    let mut w = clone_world(&r, 1, 3, &checkout, None, false);
    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    assert_eq!(
        failed(prepare(&mut part, &w, 0)),
        format!(
            "watch#12 waits for watch's .temet-work/config.toml to be read before it may clone {}",
            checkout.display()
        )
    );
    assert_eq!(local.runs(), 0, "nothing runs");
    assert!(!checkout.exists() && !cloning(&r, "three").exists());
    read_project_file(&mut w);
    set_setup(&mut w, HOOKS);
    let keys = ["12", "13", "14"];
    prepare_together(&mut part, &w, &keys);
    assert_eq!(
        git(&checkout, &["config", "--get", "remote.origin.url"]),
        r.origin.display().to_string()
    );
    assert!(hooked(&checkout));
    assert!(!marked(&checkout), "the mark goes once the setup passed");
    assert!(!cloning(&r, "three").exists(), "no working folder is left");
    let main = r.origin_main();
    let list = git(&checkout, &["worktree", "list", "--porcelain"]);
    for key in keys {
        let wt = checkout.join(format!(".claude/worktrees/issue-{key}"));
        assert!(wt.join(".git").is_file(), "{}", wt.display());
        assert!(
            list.contains(&format!("worktree {}\nHEAD {main}\n", wt.display())),
            "{list}"
        );
    }

    let checkout = clone_place(&r, "main");
    let mut w = world(FolderKind::Main, &checkout, LOCAL, None);
    w.apply(&Event::FolderClones {
        folder: folder(),
        clones: true,
    });
    w.clone_addresses
        .insert(ProjectId::new("watch"), r.origin.display().to_string());
    read_project_file(&mut w);
    set_setup(&mut w, HOOKS);
    prepared_here(&r, &w, "a missing main folder");
    assert_eq!(
        git(&checkout, &["symbolic-ref", "--short", "HEAD"]),
        "main",
        "on its default branch"
    );
    assert!(hooked(&checkout) && !marked(&checkout));
    assert!(!cloning(&r, "main").exists());

    let wt = issue_worktree(&r, "issue-12");
    put(&wt, "notes.txt", "the dragon\n");
    put(&r.watch, "notes.txt", "Vimes' own\n");
    prepared_here(
        &r,
        &clone_world(&r, 5, 1, &r.watch, Some("pwd > ../setup-ran"), true),
        "an existing checkout",
    );
    assert!(
        r.watch.join("notes.txt").exists(),
        "the person's file stays"
    );
    assert!(!r.root.join(".watch.cloning").exists(), "no clone ran");
    assert!(
        !r.root.join("setup-ran").exists(),
        "no setup in the checkout"
    );
    assert!(r.watch.join(".claude/worktrees/setup-ran").exists());
    assert!(worktree_of_checkout(&r, &wt), "plain folder replaced");
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), main);
    assert!(!wt.join("notes.txt").exists());
    assert!(r.watch.join("README").exists() && r.origin.exists());
}

fn retry_clone_and_setup(r: &Repos) {
    let checkout = clone_place(r, "fails");
    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let mut w = clone_world(r, 3, 1, &checkout, None, true);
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
    assert!(!checkout.exists() && !cloning(r, "fails").exists());
    assert_eq!(local.runs(), 1);
    assert_eq!(failed(prepare(&mut part, &w, PREPARE_AGAIN_MS - 1)), why);
    assert_eq!(local.runs(), 1);
    let leftover = cloning(r, "fails");
    std::fs::create_dir_all(leftover.join(".git")).expect("mkdir");
    put(&leftover, "stray", "half a clone\n");
    w.clone_addresses
        .insert(ProjectId::new("watch"), r.origin.display().to_string());
    assert_eq!(prepare(&mut part, &w, PREPARE_AGAIN_MS), prepared());
    assert!(checkout.join("README").exists());
    assert!(!leftover.exists());
    assert!(!checkout.join("stray").exists());
    assert_eq!(
        git(&checkout, &["config", "--get", "remote.origin.url"]),
        r.origin.display().to_string()
    );
    let wt = checkout.join(".claude/worktrees/issue-12");
    assert!(wt.join(".git").is_file());
    assert_eq!(
        carry_out_here(
            &mut part,
            &remove(LOCAL, &checkout, &wt),
            &w,
            PREPARE_AGAIN_MS + 1
        ),
        removed()
    );
    assert!(!wt.exists());
    assert!(checkout.join("README").exists(), "the clone stays");

    let checkout = clone_place(r, "setup");
    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let broken = "echo broken hooks >&2; exit 3";
    let w = clone_world(r, 4, 1, &checkout, Some(broken), true);
    let why = failed(prepare(&mut part, &w, 0));
    assert_eq!(
        why,
        format!(
            "setup `{broken}` in {} exited 3; its last lines: broken hooks",
            checkout.display()
        )
    );
    assert_eq!(local.runs(), 1, "no worktree step after the failed setup");
    assert!(
        !checkout.join(".claude/worktrees").exists(),
        "no worktree is made"
    );
    assert!(marked(&checkout), "the mark holds the setup owed");
    let local = Local::new(&r.root);
    let mut restarted = local::part(local.clone());
    assert_eq!(failed(prepare(&mut restarted, &w, 0)), why);
    assert_eq!(local.runs(), 1, "restart retries setup before the worktree");
    assert!(marked(&checkout) && !checkout.join(".claude/worktrees").exists());
    let setup = format!("test ! -d .git || {HOOKS}");
    let w = clone_world(r, 4, 1, &checkout, Some(&setup), true);
    assert_eq!(
        failed(prepare(&mut restarted, &w, PREPARE_AGAIN_MS - 1)),
        why
    );
    assert_eq!(local.runs(), 1);
    assert_eq!(prepare(&mut restarted, &w, PREPARE_AGAIN_MS), prepared());
    assert!(hooked(&checkout) && !marked(&checkout));
    assert!(checkout.join(".claude/worktrees/issue-12").exists());
}

/// Runs `program` on this machine as the part would, and reads its verdict.
fn verdict(r: &Repos, program: &Program) -> Option<runner::prepare::Said> {
    let out = Local::new(&r.root).exec(None, program).expect("it runs");
    runner::prepare::said(&out)
}

/// Whether a program's verdict says it is done.
fn is_done(said: &Option<runner::prepare::Said>) -> bool {
    matches!(said, Some(runner::prepare::Said::Done { .. }))
}

/// The readers' folder `name` in the checkout's default worktrees folder, and
/// that folder; `readers` is the name the daemon gives it.
fn readers_of_watch(r: &Repos, name: &str) -> (PathBuf, PathBuf) {
    let worktrees = r.watch.join(".claude/worktrees");
    (worktrees.join(name), worktrees)
}

/// The program that makes and refreshes the readers' folder `name` of watch.
fn readers_folder(r: &Repos, name: &str) -> Program {
    let (path, worktrees) = readers_of_watch(r, name);
    runner::prepare::readers_folder(
        &r.watch.display().to_string(),
        &path.display().to_string(),
        &worktrees.display().to_string(),
    )
}

/// The program that refreshes the readers' folder `name` of watch while readers
/// run in it.
fn refresh_readers_folder(r: &Repos, name: &str) -> Program {
    let (path, worktrees) = readers_of_watch(r, name);
    runner::prepare::refresh_readers_folder(
        &r.watch.display().to_string(),
        &path.display().to_string(),
        &worktrees.display().to_string(),
    )
}

/// The program that removes the old readers' folder `old` of the daemon's
/// readers' folder `root`.
fn remove_old_readers_folder(r: &Repos, old: &Path, root: &Path) -> Program {
    runner::prepare::remove_old_readers_folder(
        &r.watch.display().to_string(),
        &old.display().to_string(),
        &root.display().to_string(),
    )
}

fn readers_move_to_a_newer_head_while_in_use(r: &Repos) {
    let (path, _) = readers_of_watch(r, "in-use");
    put(&path, "notes.txt", "the dragon\n");
    assert_eq!(
        verdict(r, &refresh_readers_folder(r, "in-use")),
        Some(runner::prepare::Said::Done { commit: None })
    );
    assert_eq!(
        read(&path, "notes.txt").as_deref(),
        Some("the dragon\n"),
        "a plain one in use is left as it stands"
    );
    assert!(!path.join(".git").exists(), "still a plain folder");
    std::fs::remove_dir_all(&path).expect("rm");
    assert!(
        is_done(&verdict(r, &refresh_readers_folder(r, "in-use"))),
        "one in use finds nothing at the place and makes the worktree"
    );
    assert!(worktree_of_checkout(r, &path));
    assert_eq!(
        git(&r.watch, &["status", "--porcelain"]),
        "",
        "the worktrees folder is kept out of the checkout's status"
    );
    let head = r.push_to_origin("The Night Watch, at Pseudopolis Yard\n");
    assert_eq!(
        verdict(r, &refresh_readers_folder(r, "in-use")),
        Some(runner::prepare::Said::Done {
            commit: Some(head.clone())
        })
    );
    assert!(
        detached_at(&path, &head),
        "one in use moves to the newer head"
    );

    let (path, _) = readers_of_watch(r, "plain");
    put(&path, "notes.txt", "the dragon\n");
    put(&path, "scratch/plan", "find it\n");
    assert_eq!(
        verdict(r, &readers_folder(r, "plain")),
        Some(runner::prepare::Said::Done {
            commit: Some(head.clone())
        })
    );
    assert!(detached_at(&path, &head));
    assert!(
        worktree_of_checkout(r, &path),
        "the plain folder is replaced"
    );
    assert!(!path.join("notes.txt").exists() && !path.join("scratch").exists());
    assert_eq!(git(&path, &["status", "--porcelain"]), "");
    put(&path, "README", "Nobby was here\n");
    let newer = "The Night Watch, at the Watch House in Treacle Mine Road\n";
    let head = r.push_to_origin(newer);
    assert!(is_done(&verdict(r, &readers_folder(r, "plain"))));
    assert!(detached_at(&path, &head));
    assert_eq!(read(&path, "README").as_deref(), Some(newer));
    assert_eq!(git(&r.watch, &["status", "--porcelain"]), "");

    let old_root = r.root.join("old-readers");
    let old = old_root.join("watch");
    let new = readers_of_watch(r, "plain").0;
    let wt = old.to_str().expect("utf-8");
    git(&r.watch, &["worktree", "add", "--quiet", "--detach", wt]);
    assert!(listed(&r.watch, &old));
    assert!(is_done(&verdict(
        r,
        &remove_old_readers_folder(r, &old, &old_root)
    )));
    assert!(!old.exists() && !listed(&r.watch, &old), "the old worktree");
    assert!(new.exists() && listed(&r.watch, &new), "the new one stays");
    put(&old, "notes.txt", "the dragon\n");
    assert!(is_done(&verdict(
        r,
        &remove_old_readers_folder(r, &old, &old_root)
    )));
    assert!(!old.exists(), "a plain old folder goes too");
    assert!(is_done(&verdict(
        r,
        &remove_old_readers_folder(r, &old, &old_root)
    )));
    assert!(old_root.exists(), "the readers' folder of the daemon stays");
}

#[test]
fn a_work_folder_gets_the_instruction_files_its_checkout_ignores_and_nothing_else() {
    let r = Repos::with_files(
        "prepare",
        "instructions",
        &[
            ("AGENTS.md", "How the Watch works\n"),
            (".claude/rules/oath.md", "Keep the peace\n"),
            (".gitignore", "target/\nCLAUDE.local.md\n"),
        ],
    );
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

    let (path, _) = readers_of_watch(&r, "readers");
    assert!(is_done(&verdict(&r, &readers_folder(&r, "readers"))));
    prepared_here(&r, &worktree_world(&r, 1, LOCAL, None), "the worktree");
    for dir in [path.clone(), issue_worktree(&r, "issue-12")] {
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
    assert!(is_done(&verdict(&r, &readers_folder(&r, "readers"))));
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

#[test]
fn after_merge_waits_for_settlement_before_running_the_next_command() {
    let mut w = world(FolderKind::Main, Path::new("/watch"), LOCAL, None);
    let project = ProjectId::new("watch");
    set_stage_file(
        &mut w,
        r#"
[[stage]]
name = "merge"
merge = true
[[stage]]
name = "deploy"
after = "merge"
run = "make deploy"
[[stage]]
name = "verify"
after = "deploy"
run = "make verify"
"#,
    );
    w.apply(&Event::IssueFlowsEnabled);
    if let Ok(upgrade) = serde_json::from_str(r#""AfterMergeStagesEnabled""#) {
        w.apply(&upgrade);
    }
    let i = w.issues.get_mut(&issue()).unwrap();
    i.stage = temet_work_core::model::Stage::Merging;
    i.pulls.insert(project.clone(), "12".into());
    let dispatch = Effect::RunAfterMerge {
        project: project.clone(),
    };
    let out = w.apply(&Event::Merged {
        snapshot: None,
        issue: issue(),
        repo: Some(project.clone()),
        commit: Some("feed".into()),
    });
    assert_eq!(out, std::slice::from_ref(&dispatch));
    let fake = FakeRunner::default().prints("-c", "passed\n@@after-merge-exit 0\n");
    let calls = fake.calls();
    let mut runner = Runners::default();
    runner.add(Box::new(fake));
    for (n, name) in ["make deploy", "make verify"].into_iter().enumerate() {
        let Outcome::Done { events, .. } = carry_out_here(&mut runner, &dispatch, &w, 0) else {
            panic!("{name}")
        };
        {
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), n + 1);
            assert!(
                matches!(&calls[n], Call::Exec {machine: None,program} if program.argv.iter().any(|a|a==name))
            );
        }
        let run = w.projects[&project].after_merge.running.as_ref().unwrap();
        assert_eq!(run.commands.len(), 1);
        assert_eq!(run.commands[0].command, name);
        assert!(matches!(
            events.as_slice(),
            [Event::AfterMergeRan { passed: true, .. }]
        ));
        let effects = w.apply(&events[0]);
        assert_eq!(effects.contains(&dispatch), n == 0);
        assert!(w.apply(&events[0]).is_empty());
    }
    assert!(w.issues[&issue()].closed_by_loop);
    assert_eq!(
        carry_out_here(&mut runner, &dispatch, &w, 0),
        Outcome::done()
    );
    assert_eq!(calls.lock().unwrap().len(), 2);
}

fn wait_for_person(w: &mut World, issue: &IssueId) {
    w.apply(&Event::WorkflowSet {
        workflow: temet_work_core::model::IssueWorkflow {
            issue: issue.clone(),
            stages: None,
            agents: Default::default(),
            agents_commit: None,
            planned: false,
            runs: false,
            until: None,
            at_ms: 1,
        },
    });
}

fn start_command(w: &mut World, issue: IssueId, stage: &str) -> Vec<Effect> {
    let command = temet_work_core::Command::StartStage {
        issue,
        stage: stage.into(),
        guard: temet_work_core::version::Guard::FORCE,
    };
    let events = w.events(None, &command).unwrap();
    assert_eq!(events.len(), 1);
    w.apply(&events[0])
}

fn named_results(r: &Repos, commit: &str, metadata: &Path) {
    let mut w = worktree_world(r, 1, LOCAL, None);
    let p = ProjectId::new("watch");
    let calls = r.root.join("stage-calls");
    let command = format!("echo start >> '{}' && : > deployed", calls.display());
    let check = format!("test -f deployed && echo check >> '{}'", calls.display());
    let flow = |command: &str, check: &str| {
        format!(
            r#"
[[stage]]
name = "land"
merge = true
[[stage]]
name = "deploy"
run = "{command}"
check = "{check}"
[[stage]]
name = "verify"
after = "deploy"
run = "{command}"
check = "{check}"
"#
        )
    };
    set_stage_file(&mut w, &flow(&command, &check));
    w.apply(&Event::IssueFlowsEnabled);
    let upgrade: Event = serde_json::from_str(r#""AfterMergeStagesEnabled""#).unwrap();
    w.apply(&upgrade);
    let dispatch = Effect::RunAfterMerge { project: p.clone() };
    let merge = |w: &mut World, key: &str| {
        let issue = IssueId::new("watch", key);
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Check the bell".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
        if key == "20" {
            wait_for_person(w, &issue);
        }
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = temet_work_core::model::Stage::Merging;
        i.pulls.insert(p.clone(), key.to_owned());
        let effects = w.apply(&Event::Merged {
            snapshot: None,
            issue: issue.clone(),
            repo: Some(p.clone()),
            commit: Some(commit.to_string()),
        });
        if key == "20" {
            assert!(effects.is_empty());
            assert_eq!(
                start_command(w, issue, "deploy"),
                std::slice::from_ref(&dispatch)
            );
        } else {
            assert_eq!(effects, std::slice::from_ref(&dispatch));
        }
    };
    let invoke = |w: &World, expected| {
        let out = carry_out_here(&mut part(Local::new(&r.root)), &dispatch, w, 0);
        assert!(
            matches!(&out,Outcome::Done{events,..} if matches!(events.as_slice(),
            [Event::AfterMergeRan{passed,..}] if *passed==expected)),
            "{out:?}"
        );
        let loaded = World::from_loaded(w.objects(), Default::default());
        assert_eq!(
            carry_out_here(&mut part(Local::new(&r.root)), &dispatch, &loaded, 0),
            out
        );
        let Outcome::Done { mut events, .. } = out else {
            unreachable!()
        };
        events.remove(0)
    };
    merge(&mut w, "20");
    let first = invoke(&w, true);
    assert_eq!(read(&r.root, "stage-calls").unwrap(), "start\ncheck\n");
    let key = read(metadata, "after-merge-result")
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    assert_ne!(key, commit);
    assert!(w.apply(&first).is_empty());
    assert!(w.projects[&p].after_merge.running.is_none());
    assert_eq!(
        start_command(&mut w, IssueId::new("watch", "20"), "verify"),
        std::slice::from_ref(&dispatch)
    );
    let second = invoke(&w, true);
    assert_ne!(first, second);
    assert!(
        !read(metadata, "after-merge-result")
            .unwrap()
            .starts_with(&key)
    );
    w.apply(&second);
    assert_eq!(
        read(&r.root, "stage-calls").unwrap(),
        "start\ncheck\n".repeat(2)
    );
    merge(&mut w, "21");
    let interrupted = |id: &str| {
        put(metadata, "after-merge-running/pid", "2147483646\n");
        put(metadata, "after-merge-running/commit", format!("{id}\n"));
    };
    interrupted(&key);
    let again = invoke(&w, true);
    assert_ne!(again, first);
    assert_eq!(
        read(&r.root, "stage-calls").unwrap(),
        "start\ncheck\n".repeat(3)
    );
    let record = read(metadata, "after-merge-result").unwrap();
    std::fs::remove_file(metadata.join("after-merge-result")).unwrap();
    interrupted(record.lines().next().unwrap());
    let lost = invoke(&w, false);
    assert!(matches!(&lost,Event::AfterMergeRan{tail,..} if tail.contains("interrupted")));
    w.apply(&lost);
    set_stage_file(&mut w, &flow("echo failed; exit 42", &check));
    merge(&mut w, "22");
    let failed = invoke(&w, false);
    assert!(matches!(&failed,Event::AfterMergeRan{tail,..} if tail.contains("Exit: 42")));
    w.apply(&failed);
    assert_eq!(
        read(&r.root, "stage-calls").unwrap(),
        "start\ncheck\n".repeat(3)
    );
    set_stage_file(&mut w, &flow(&command, "echo failed-check; exit 17"));
    merge(&mut w, "23");
    let checked = invoke(&w, false);
    assert!(
        matches!(&checked,Event::AfterMergeRan{tail,..} if tail.contains("failed-check") && tail.contains("Exit: 17"))
    );
    assert!(!w.apply(&checked).contains(&dispatch));
    assert_eq!(
        read(&r.root, "stage-calls").unwrap(),
        format!("{}start\n", "start\ncheck\n".repeat(3))
    );
}

#[test]
fn after_merge_uses_the_merged_worktree_and_keeps_results_across_restarts() {
    let r = repos("after-merge");
    let mut w = worktree_world(&r, 1, LOCAL, None);
    let project = ProjectId::new("watch");
    w.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    let commit = r.origin_main();
    let run = temet_work_core::after_merge::Run {
        commit: commit.clone(),
        issues: Default::default(),
        commands: vec![temet_work_core::flow::Run {
            command:
                r#"echo ran >> calls; test "$(git rev-parse HEAD)" = "$1" && printf '%s\n' "$1""#
                    .into(),
            on: MachineId::new(LOCAL),
            timeout_minutes: 1,
            check: Some("test -f calls && echo checked > verified".into()),
        }],
    };
    w.projects
        .get_mut(&project)
        .expect("project")
        .after_merge
        .running = Some(run);
    let effect = Effect::RunAfterMerge {
        project: project.clone(),
    };
    let mut runner = part(Local::new(&r.root));
    let outcome = carry_out_here(&mut runner, &effect, &w, 0);
    assert!(
        matches!(&outcome, Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::AfterMergeRan { passed: true, tail, .. }] if tail.contains(&commit))),
        "{outcome:?}"
    );
    let path = r.watch.join(".claude/worktrees/after-merge-0");
    assert_eq!(read(&path, "verified").as_deref(), Some("checked\n"));
    assert_eq!(read(&path, "calls").as_deref(), Some("ran\n"));
    let mut restarted = part(Local::new(&r.root));
    assert_eq!(carry_out_here(&mut restarted, &effect, &w, 0), outcome);
    assert_eq!(read(&path, "calls").as_deref(), Some("ran\n"));
    let metadata = PathBuf::from(git(&path, &["rev-parse", "--absolute-git-dir"]));
    put(
        &metadata,
        "after-merge-result",
        format!("{commit}\nold indexed result\n@@after-merge-exit 0\n"),
    );
    assert!(
        matches!(carry_out_here(&mut restarted,&effect,&w,0),Outcome::Done{events,..}
        if matches!(events.as_slice(),[Event::AfterMergeRan{passed:true,tail,..}] if tail=="old indexed result"))
    );
    named_results(&r, &commit, &metadata);
    let run = w
        .projects
        .get_mut(&project)
        .expect("project")
        .after_merge
        .running
        .as_mut()
        .expect("run");
    run.commands[0].command = "echo last failure line; exit 42".into();
    let outcome = carry_out_here(&mut runner, &effect, &w, 0);
    assert!(
        matches!(&outcome, Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::AfterMergeRan { passed: false, tail, .. }] if tail.contains("last failure line"))),
        "{outcome:?}"
    );
    let newer = r.push_to_origin("The watch house has a bell\n");
    let run = w
        .projects
        .get_mut(&project)
        .expect("project")
        .after_merge
        .running
        .as_mut()
        .expect("run");
    run.commit = newer;
    run.commands[0].command = "sleep 10".into();
    run.commands[0].timeout_minutes = 0;
    let outcome = carry_out_here(&mut runner, &effect, &w, 0);
    assert!(
        matches!(&outcome, Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::AfterMergeRan { passed: false, tail, .. }] if tail.contains("timed out") && tail.contains("Exit: 124"))),
        "{outcome:?}"
    );
    assert_eq!(git(&r.watch, &["rev-parse", "HEAD"]), commit);
    assert_eq!(git(&r.watch, &["status", "--porcelain"]), "");
}

#[test]
fn merge_check_runs_on_main_with_the_reviewed_head_and_reports_failure_and_conflict() {
    let r = repos("merge-check");
    let base = r.origin_main();
    let mut w = worktree_world(&r, 1, LOCAL, None);
    set_stage_file(
        &mut w,
        r#"[[stage]]
name = "land"
merge = true
check = '''
echo ran >> "$PWD/../checks"
test "$(git rev-parse HEAD^1)" = "$2" && test "$(git rev-parse HEAD^2)" = "$1" &&
grep -q 'City Watch' README && grep -q fixed src/watch.txt || exit 1
echo "checked $1 on $2"
if test -f midnight; then
    echo first
    seq 1 30
    echo 'the clock stopped' >&2
    exit 42
fi
'''
"#,
    );
    let project = issue().project;
    let effect = Effect::RunMergeCheck {
        issue: issue(),
        repo: project.clone(),
    };
    let run = |w: &mut World, head: &str| {
        let i = w.issues.get_mut(&issue()).unwrap();
        i.stage = temet_work_core::model::Stage::Merging;
        i.pulls.insert(project.clone(), "57".into());
        i.heads.insert(project.clone(), head.into());
        w.apply(&Event::Resumed);
        carry_out_here(&mut part(Local::new(&r.root)), &effect, w, 0)
    };
    git(&r.seed, &["switch", "-c", "issue-12"]);
    put(&r.seed, "src/watch.txt", "fixed\n");
    git(&r.seed, &["commit", "-am", "Fix the watch"]);
    git(&r.seed, &["push", "../origin.git", "issue-12"]);
    let head = git(&r.seed, &["rev-parse", "HEAD"]);
    git(&r.seed, &["switch", "main"]);
    let main = r.push_to_origin("The City Watch\n");
    let first = run(&mut w, &head);
    assert!(
        matches!(&first, Outcome::Done { events, .. } if matches!(events.as_slice(),
        [Event::MergeCheckRan { passed: true, main: at, tail, .. }] if at == &main && tail == &format!("checked {head} on {main}"))),
        "{first:?}"
    );
    assert_eq!(run(&mut w, &head), first);
    let calls = || read(&r.watch, ".claude/worktrees/checks").unwrap();
    assert_eq!(calls(), "ran\n");
    put(&r.seed, "midnight", "");
    git(&r.seed, &["add", "midnight"]);
    let later = r.push_to_origin("The City Watch at midnight\n");
    let failed = run(&mut w, &head);
    assert!(
        matches!(&failed, Outcome::Done { events, .. } if matches!(events.as_slice(),
        [Event::MergeCheckRan { passed: false, main: at, tail, .. }] if at == &later && tail.lines().count() == 30 && tail.starts_with("2\n") && tail.ends_with("the clock stopped"))),
        "{failed:?}"
    );
    put(&r.seed, "src/watch.txt", "late\n");
    r.push_to_origin("The City Watch at one\n");
    let conflict = run(&mut w, &head);
    assert!(
        matches!(&conflict, Outcome::Done { events, .. } if matches!(events.as_slice(),
        [Event::MergeCheckRan { passed: false, tail, .. }] if tail.contains("CONFLICT") && tail.contains("src/watch.txt"))),
        "{conflict:?}"
    );
    assert_eq!(calls(), "ran\nran\n");
    assert_eq!(git(&r.watch, &["rev-parse", "HEAD"]), base);
    assert_eq!(git(&r.watch, &["status", "--porcelain"]), "");
}

#[test]
fn rebase_before_review_script_rebases_pushes_and_aborts_on_conflict() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos("review-prep");
    let wt = add_worktree(&r, 1);
    let path = wt.to_str().unwrap();
    let local = Local::new(&r.root);
    git(&wt, &["checkout", "-qb", "issue-12"]);
    let commit = |file: &str, text: &str| {
        put(&wt, file, text);
        git(&wt, &["commit", "-qam", "Repair watch"]);
        git(&wt, &["push", "-q", "origin", "issue-12"]);
        git(&wt, &["rev-parse", "HEAD"])
    };
    let first = commit("src/watch.txt", "Fixed\n");
    let base = r.push_to_origin("New watch rota\n");
    let remote = || git(&r.origin, &["rev-parse", "issue-12"]);
    let run = |head: &str| {
        let program = runner::rebase::program(path, "issue-12", head);
        assert!(program.argv[2].contains("--force-with-lease="));
        local.exec(None, &program).unwrap()
    };
    put(&wt, "loose", "Uncommitted\n");
    assert!(run(&first).starts_with("@@dirty "));
    assert_eq!(remote(), first);
    std::fs::remove_file(wt.join("loose")).unwrap();
    let report = run(&first);
    let next = remote();
    assert_ne!(next, first, "{report}");
    assert!(
        report.starts_with(&format!("@@rebased {base} {first} {next} 1")),
        "{report}"
    );
    assert!(report.contains("New watch rota | README"), "{report}");
    assert_eq!(git(&wt, &["rev-parse", "HEAD^"]), base);
    assert!(run(&next).starts_with("@@current "));
    let check = runner::stage_check::program(
        path,
        "echo ran >> ../count; test \"$1\" = \"$(git rev-parse HEAD)\"",
        60,
        &next,
    );
    for _ in 0..2 {
        let output = local.exec(None, &check).unwrap();
        assert!(output.ends_with("@@stage-check-exit 0\n"), "{output}");
    }
    assert_eq!(read(&wt, "../count").as_deref(), Some("ran\n"));
    let stale = runner::stage_check::program(path, "echo stale >> ../count", 60, &first);
    assert!(local.exec(None, &stale).unwrap().contains("@@dirty "));
    assert_eq!(read(&wt, "../count").as_deref(), Some("ran\n"));
    let changed = runner::stage_check::program(path, "echo edits >> README", 60, &next);
    assert!(local.exec(None, &changed).unwrap().contains("@@dirty "));
    assert!(run(&next).starts_with("@@dirty "));
    git(&wt, &["restore", "README"]);
    let other = r.push_to_origin("The day watch\n");
    let hooks = r.root.join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    put(
        &hooks,
        "pre-rebase",
        format!(
            "#!/bin/sh\nunset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE\ngit --git-dir='{}' update-ref refs/heads/issue-12 {other}\n",
            r.origin.display()
        ),
    );
    std::fs::set_permissions(
        hooks.join("pre-rebase"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    git(&wt, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
    let stale = run(&next);
    assert!(
        stale.contains("cannot push issue-12 with a lease"),
        "{stale}"
    );
    assert_eq!(remote(), other);
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), next);
    git(&wt, &["config", "--unset", "core.hooksPath"]);
    git(
        &r.origin,
        &["update-ref", "refs/heads/issue-12", &next, &other],
    );
    let conflict = commit("README", "The night watch\n");
    let report = run(&conflict);
    assert!(
        report.starts_with("@@conflict issue-12 main README"),
        "{report}"
    );
    assert_eq!(remote(), conflict);
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), conflict);
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn stage_run_script_checks_out_head_runs_command_then_check_and_keeps_40_lines() {
    use temet_work_core::model::Stage;
    use temet_work_core::tests_changed::ReadyTests;
    let r = repos("stage-run");
    let local = Local::new(&r.root);
    let commit = r.origin_main();
    let default = r.push_to_origin("A new watch house\n");
    for (machine, on) in [(LOCAL, ""), ("morpork", "on='morpork'")] {
        let mut w = worktree_world(&r, 1, machine, None);
        let project = issue().project;
        w.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        let file = format!(
            r#"[[stage]]
name="implement"
checkout="worktree"
[[stage]]
name="integration"
run='test "$1" = "$(git rev-parse HEAD)" && test "$TEMET_WORK_COMMIT" = "$1" && echo ran >> calls'
check='test -f calls && test "$TEMET_WORK_ISSUE" = "watch#12" && echo "$TEMET_WORK_STAGE" > verified && echo completed'
timeout_minutes=15
{on}
[[stage]]
name="publish"
run='touch successor'
[[stage]]
name="review"
reviewers=["vimes"]
"#
        );
        w.apply(&Event::ProjectFileRead {
            project,
            commit: commit.clone(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.to_string(), file)].into(),
        });
        w.apply(&Event::IssueFlowsEnabled);
        wait_for_person(&mut w, &issue());
        let i = w.issues.get_mut(&issue()).unwrap();
        i.stage = Stage::Working;
        i.folder = Some(folder());
        let out = w.apply(&Event::PullRequestReady {
            issue: issue(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: vec![],
            tests: Some(ReadyTests {
                paths: Default::default(),
                head: commit.clone(),
                base: commit.clone(),
                size: vec![],
                preparation: vec![],
                changes: vec![],
            }),
        });
        assert!(!out.iter().any(|e| matches!(e, Effect::RunStage { .. })));
        let out = start_command(&mut w, issue(), "integration");
        let effect = out
            .iter()
            .find(|e| matches!(e, Effect::RunStage { .. }))
            .unwrap_or_else(|| panic!("{out:?}"));
        let mut runner = part(local.clone());
        let Outcome::Later { work, .. } = runner.carry_out(effect, &w, 0) else {
            panic!("command was not sent")
        };
        assert_eq!(runner.carry_out(effect, &w, 1), Outcome::done());
        let outcome = runner.settled(work.wait(), &w, 2);
        assert!(
            matches!(&outcome,Outcome::Done{events,..} if matches!(events.as_slice(),[Event::StageRunFinished{result,..}] if result.exit==0 && result.check && result.commit==commit && result.tail.ends_with("completed"))),
            "{outcome:?}"
        );
        let path = r.watch.join(".claude/worktrees/run-integration");
        assert_eq!(read(&path, "calls").as_deref(), Some("ran\n"));
        assert_eq!(read(&path, "verified").as_deref(), Some("integration\n"));
        put(&path, "keep", "marker");
        let mut restarted = part(local.clone());
        assert_eq!(carry_out_here(&mut restarted, effect, &w, 3), outcome);
        assert_eq!(read(&path, "keep").as_deref(), Some("marker"));
        assert_eq!(read(&path, "calls").as_deref(), Some("ran\n"));
        assert_eq!(read(&path, "verified").as_deref(), Some("integration\n"));
        let mut recovered = World::from_loaded(w.objects(), Default::default());
        let Outcome::Done { events, .. } = &outcome else {
            unreachable!()
        };
        assert!(recovered.apply(&events[0]).is_empty());
        assert!(recovered.issues[&issue()].pending_command().is_none());
        assert!(!path.join("successor").exists());
        if machine == LOCAL {
            assert_eq!(git(&path, &["rev-parse", "HEAD"]), commit);
            let run = |command: &str, check: &str, minutes: u64| {
                let mut case = w.clone();
                let job = case
                    .issues
                    .get_mut(&issue())
                    .unwrap()
                    .flow
                    .as_mut()
                    .unwrap()
                    .command
                    .as_mut()
                    .unwrap();
                job.pre = true;
                job.head = None;
                job.run.command = command.into();
                job.run.check = Some(check.into());
                job.run.timeout_minutes = minutes;
                let mut runner = part(Local::new(&r.root));
                let result = carry_out_here(&mut runner, effect, &case, 0);
                let Outcome::Done { events, .. } = result else {
                    panic!("{result:?}")
                };
                let [Event::StageRunFinished { result, .. }] = events.as_slice() else {
                    panic!("{events:?}")
                };
                assert_eq!(result.commit, default);
                assert_eq!(git(&path, &["rev-parse", "HEAD"]), default);
                result.clone()
            };
            let failure = run("echo broken; exit 9", "touch unexpected", 1);
            assert!(!failure.check && failure.exit == 9 && failure.tail == "broken");
            assert!(!path.join("unexpected").exists());
            let failed_check = run(
                "echo done > report",
                r#"test -s report || exit 1; i=0; while [ "$i" -lt 45 ]; do i=$((i+1)); echo "lamp $i"; done; exit 7"#,
                1,
            );
            assert!(failed_check.check && failed_check.exit == 7);
            assert_eq!(failed_check.tail.lines().count(), 40);
            assert!(
                failed_check.tail.starts_with("lamp 6\n") && failed_check.tail.ends_with("lamp 45")
            );
            let timeout = run("exec sleep 10", "touch unexpected", 0);
            assert_eq!(timeout.exit, 124);
            assert!(!timeout.check && timeout.tail.contains("timed out"));
            assert!(!path.join("unexpected").exists());
        }
        let Outcome::Done { events, .. } = outcome else {
            unreachable!()
        };
        w.apply(&events[0]);
        assert_eq!(
            carry_out_here(&mut restarted, effect, &w, 4),
            Outcome::done()
        );
    }
    assert_eq!(
        local.machines(),
        [None, None, Some("morpork".into()), Some("morpork".into())]
    );
}

mod unpushed {
    use super::*;

    #[test]
    fn tests_each_checkout_against_the_pull_branch_without_fetching() {
        use runner::unpushed::{Target, check};
        let r = repos("unpushed");
        let watch = r.root.join("night watch; true");
        std::fs::rename(&r.watch, &watch).expect("move checkout");
        let local = Local::new(&r.root);
        let seed = git(&r.seed, &["rev-parse", "HEAD"]);
        let inspect = |head: &str, branch: Option<&str>, expected: &str| {
            let mut program = check(&[
                Target {
                    project: ProjectId::new("guild"),
                    path: r.seed.display().to_string(),
                    branch: None,
                },
                Target {
                    project: ProjectId::new("watch"),
                    path: watch.display().to_string(),
                    branch: branch.map(String::from),
                },
                Target {
                    project: ProjectId::new("river"),
                    path: r.root.display().to_string(),
                    branch: None,
                },
            ]);
            let trace = r.root.join("trace");
            std::fs::write(&trace, "").unwrap();
            program
                .env
                .push(("GIT_TRACE2_EVENT".into(), trace.display().to_string()));
            let out = local.exec(None, &program).expect("read worktrees");
            #[derive(serde::Deserialize)]
            struct Trace<'a> {
                event: &'a str,
                name: Option<&'a str>,
            }
            let (mut status, mut rev_list, mut fetch) = (0, 0, 0);
            for line in std::fs::read_to_string(trace).unwrap().lines() {
                let entry: Trace<'_> = serde_json::from_str(line).unwrap();
                if entry.event == "cmd_name" {
                    match entry.name {
                        Some("status") => status += 1,
                        Some("rev-list") => rev_list += 1,
                        Some("fetch") => fetch += 1,
                        _ => {}
                    }
                }
            }
            assert_eq!(status, 2, "one per checkout");
            assert_eq!(rev_list, 1, "only the clone has an origin");
            assert_eq!(fetch, 0);
            let lines = out.split_whitespace().collect::<Vec<_>>().join(" ");
            assert_eq!(
                lines,
                format!("unpushed 0 0 0 0 {seed} unpushed 1 {expected} {head}"),
                "{branch:?}"
            );
        };
        let head = git(&watch, &["rev-parse", "HEAD"]);
        inspect(&head, None, "0 0 0");
        git(&watch, &["switch", "-qc", "lanterns"]);
        put(&watch, "README", "New lanterns\n");
        put(&watch, "street notes", "Treacle Mine Road\n");
        inspect(&head, None, "2 0 0");
        git(&watch, &["add", "."]);
        git(&watch, &["commit", "-qm", "Fix the lanterns"]);
        let head = git(&watch, &["rev-parse", "HEAD"]);
        inspect(&head, None, "0 1 0");
        inspect(&head, Some("main"), "0 1 0");
        git(&watch, &["push", "-q", "origin", "lanterns"]);
        inspect(&head, None, "0 0 0");
        inspect(&head, Some("main"), "0 1 0");
        inspect(&head, Some("lanterns"), "0 0 0");
        inspect(&head, Some("missing; false"), "0 0 0");
        put(&watch, "README", "More lanterns\n");
        git(&watch, &["commit", "-qam", "Light the bridge"]);
        let head = git(&watch, &["rev-parse", "HEAD"]);
        inspect(&head, Some("lanterns"), "0 1 0");
        git(&watch, &["push", "-q", "origin", "lanterns"]);
        git(&watch, &["switch", "--detach", "-q"]);
        inspect(&head, None, "0 0 0");
        let meta = watch.join(".git");
        std::fs::create_dir(meta.join("rebase-merge")).expect("rebase");
        inspect(&head, None, "0 0 1");
        std::fs::remove_dir(meta.join("rebase-merge")).expect("finish rebase");
        put(&watch, ".git/MERGE_HEAD", r.origin_main());
        inspect(&head, None, "0 0 1");
        assert_eq!(git(&r.seed, &["rev-parse", "HEAD"]), seed);
        assert_eq!(git(&watch, &["rev-parse", "HEAD"]), head);
    }
}

mod scheduled;

#[test]
fn schedule_checkout_on_the_selected_machine() {
    use scheduled::{requested, settle};
    use temet_work_core::schedule_run::Phase;
    let r = repos("scheduled");
    readers_move_to_a_newer_head_while_in_use(&r);
    let head = r.push_to_origin("Lanterns");
    put(&r.watch, "README", "still editing");
    let p = ProjectId::new("watch");
    let m = MachineId::new("tower");
    let mut fake = FakeRunner::default();
    let local = Local::new(&r.root).with_terminals(fake.clone());
    let mut part = Runners::default();
    part.add_remote(Box::new(local.clone()));
    let mut w = World {
        worktrees: Some(r.root.join("pool")),
        ..World::default()
    };
    w.clone_addresses
        .insert(p.clone(), r.origin.display().to_string());
    w.disk_free.insert(
        m.clone(),
        temet_work_core::model::DiskReading {
            free_bytes: 100_000_000_000,
            read_ms: 0,
        },
    );
    let setup = "if test -d .git; then echo ready >> .git/target-ready; else echo ready >> target-ready; fi";
    let mut paths = vec![];
    let mut first = None;
    let history = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let notice = |id: &str| {
        use temet_work_core::repository_change::{Change, Detail, Source};
        Event::RepositoryChanged {
            change: Box::new(Change {
                project: p.clone(),
                source: Source::Channel,
                id: id.into(),
                at_ms: 1,
                detail: Detail::Merged {
                    branch: None,
                    number: "12".into(),
                },
            }),
        }
    };
    for (index, (case, mode, path)) in [
        ("managed", "folder", None),
        ("reuse", "folder", None),
        ("configured", "folder", Some(r.root.join("new"))),
        ("dirty", "folder", Some(r.watch.clone())),
        ("one", "worktree", None),
        ("two", "worktree", None),
        ("read", "readers", None),
        ("shared", "readers", None),
        ("failure", "worktree", None),
    ]
    .into_iter()
    .enumerate()
    {
        if case == "reuse" {
            let mut old = w.schedule_runs.values().next().unwrap().clone();
            assert!(old.commit.is_some());
            old.phase = Phase::Ended;
            old.cleaned = true;
            for e in old.finish(temet_work_core::schedule::ResultOfRun::Passed, 1) {
                w.apply(&e);
            }
            w.apply(&Event::ProjectFileRead{
                project:p.clone(),commit:"b".repeat(40),text:None,briefs:[(
                    temet_work_core::flow::FILE.into(),
                    "[[schedule]]\nname='bell'\non='closed'\noverlap='allow'\nrun='ring'\ncheckout='folder'\nenabled=false".into()
                )].into()
            });
            w.apply(&notice("disabled"));
        }
        let (key, effect) = requested(
            &mut w,
            local.id(),
            &m.0,
            &format!("run='ring'\ncheckout='{mode}'"),
        );
        if let Some(path) = path {
            w.apply(&Event::FolderAdded {
                folder: folder(),
                project: p.clone(),
                machine: m.clone(),
                path: path.display().to_string(),
                kind: FolderKind::Main,
            });
        }
        if case == "reuse" {
            w.apply(&notice("fresh"));
            let mut loaded = World::from_loaded(w.objects(), Default::default());
            loaded.clone_addresses = w.clone_addresses;
            loaded.disk_free = w.disk_free;
            loaded.worktrees = w.worktrees;
            w = loaded;
            let history = history.clone();
            part.schedule_history(std::sync::Arc::new(move |window| {
                assert_eq!(window.after.as_deref(), Some("disabled"));
                assert_eq!(window.through.as_deref(), Some("fresh"));
                assert!(window.since.is_none());
                history.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok("{\"id\":\"fresh\"}\n".into())
            }));
        } else {
            part.schedule_history(std::sync::Arc::new(|_| Ok(String::new())));
        }
        set_setup(&mut w, if case == "failure" { "exit 9" } else { setup });
        let before = local.runs();
        let result = part.carry_out(&effect, &w, 1);
        settle(&mut w, &mut part, result, 1);
        let e = &w.schedule_runs[&key];
        if case == "failure" {
            assert!(matches!(e.phase, Phase::Retry(_)), "{e:?}");
            assert_eq!(fake.starts().lock().unwrap().len(), index);
            break;
        }
        let start = fake.starts().lock().unwrap()[index].clone();
        assert_eq!(start.machine.as_deref(), Some("tower"), "{case}");
        assert_eq!(start.cwd, PathBuf::from(&e.cwd), "{case}");
        assert_eq!(
            local.runs() - before,
            if matches!(case, "one" | "two" | "read" | "reuse") {
                7
            } else {
                6
            },
            "{case}"
        );
        if mode == "folder" {
            assert_eq!(start.cwd, PathBuf::from(&e.checkout));
            assert_eq!(
                e.commit.as_deref(),
                Some(git(&start.cwd, &["rev-parse", "HEAD"]).as_str()),
                "{case}"
            );
            if case != "dirty" {
                assert_eq!(
                    read(&start.cwd, ".git/target-ready").as_deref(),
                    Some("ready\n"),
                    "{case}"
                );
            }
        } else {
            assert_eq!(e.commit.as_ref(), Some(&head), "{case}");
            assert!(detached_at(&start.cwd, &head), "{case}");
        }
        if case == "one" {
            first = Some((
                key,
                runner::TerminalId(e.terminal.clone().unwrap()),
                e.scratch.clone(),
            ));
        }
        if case == "read" {
            put(&start.cwd, "reading", "in use");
        }
        if case == "shared" {
            assert_eq!(read(&start.cwd, "reading").as_deref(), Some("in use"));
        }
        let state = r.root.join("state/temet-work");
        assert!(Path::new(&e.scratch).starts_with(state.join("runs")));
        assert!(!Path::new(&e.scratch).starts_with(&e.checkout));
        if matches!(case, "managed" | "reuse" | "configured") {
            assert_eq!(git(&start.cwd, &["status", "--porcelain"]), "");
        }
        if case == "managed" {
            assert!(start.cwd.starts_with(state.join("checkouts")));
            let mut other = e.clone();
            other.checkout.clear();
            w.locate_schedule(&mut other, &r.root.join("yard/temet-work"));
            assert_ne!(other.checkout, e.checkout);
            assert_ne!(other.scratch, e.scratch);
        }
        let changes = if case == "reuse" {
            assert!(
                start
                    .program
                    .env
                    .contains(&("TEMET_WORK_SINCE".into(), String::new()))
            );
            "{\"id\":\"fresh\"}\n"
        } else {
            ""
        };
        assert_eq!(
            read(Path::new(&e.scratch), "changes").as_deref(),
            Some(changes)
        );
        paths.push(start.cwd);
    }
    assert_eq!(history.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(paths[0], paths[1]);
    assert_eq!(paths[2], r.root.join("new"));
    assert_eq!(paths[3], r.watch);
    assert_ne!(paths[4], paths[5]);
    assert_eq!(paths[6], paths[7]);
    assert_eq!(read(&r.watch, "README").as_deref(), Some("still editing"));
    assert!(
        local
            .machines()
            .iter()
            .all(|m| m.as_deref() == Some("tower"))
    );
    let programs = local.programs();
    assert_eq!(
        programs
            .iter()
            .filter(|p| p.argv[2].contains("preparing the worktree $path"))
            .count(),
        4
    );
    assert_eq!(
        programs
            .iter()
            .filter(|p| p.argv.len() == 9 && p.argv[2].contains("git clone --quiet"))
            .count(),
        9
    );
    let (key, terminal, scratch) = first.unwrap();
    let verdict = temet_work_core::schedule_run::Verdict {
        status: Some(7),
        cpu_ms: Some(18),
        peak_bytes: Some(2048),
        truncated: true,
        ..Default::default()
    };
    let log = "λ".repeat(3000);
    put(
        Path::new(&scratch),
        "result-0",
        serde_json::to_vec(&(&verdict, &log)).unwrap(),
    );
    fake.end_program(&terminal);
    let before = local.runs();
    let mut saved = vec![];
    for at in [2, 3] {
        let due = part.due(&w, at);
        for e in due.events {
            w.apply(&e);
        }
        for job in due.work {
            let out = part.settled(job.wait(), &w, at);
            if let Outcome::Done { events, effects } = out {
                for e in events {
                    w.apply(&e);
                }
                for effect in effects {
                    if let Effect::KeepTexts { texts, .. } = effect {
                        saved.extend(texts.0);
                    }
                }
            }
        }
    }
    assert_eq!(saved, [(w.schedule_runs[&key].log_key(), log)]);
    assert_eq!(w.schedule_runs[&key].verdict, Some(verdict));
    assert_eq!(
        local.programs()[before..]
            .iter()
            .filter(|p| p.argv.get(3).is_some_and(|s| s == "schedule-result"))
            .count(),
        2
    );
    assert!(w.schedule_runs[&key].cleaned);
    assert_eq!(
        local.programs()[before..]
            .iter()
            .filter(|p| p.argv[2].contains("worktree remove --force"))
            .count(),
        1
    );
    assert!(!paths[4].exists() && !Path::new(&scratch).exists());
    assert!(paths[5].is_dir() && paths[6].is_dir());
}

fn tidy_run(
    part: &mut Runners,
    w: &mut World,
    dry_run: bool,
    safe: bool,
) -> Vec<temet_work_core::tidy::Item> {
    use temet_work_core::tidy::{Action, Checked, Checks};
    let request = w.tidy_request(&None, dry_run).unwrap();
    let answers = request
        .sources()
        .into_keys()
        .map(|s| {
            (
                s,
                Checked {
                    action: if safe {
                        Action::Absent
                    } else {
                        Action::Keep("open pull request".into())
                    },
                    local_safe: safe,
                    write: None,
                },
            )
        })
        .collect();
    let mut checks: Option<Checks> = Some(Box::pin(async move { answers }));
    let mut outcome = part.tidy(&request, &mut checks);
    for _ in 0..2 {
        let Outcome::Later { events, work } = outcome else {
            panic!("{outcome:?}")
        };
        for e in events {
            w.apply(&e);
        }
        outcome = part.settled(work.wait(), w, 1);
    }
    let Outcome::Done { events, .. } = outcome else {
        panic!("{outcome:?}")
    };
    let mut items = Vec::new();
    for e in events {
        if !dry_run {
            w.apply(&e);
        }
        if let Event::Tidied { report } = e {
            items.extend(report.items);
        }
    }
    items
}

#[test]
fn tidy_requires_a_fresh_creation_a_missing_worktree_and_a_matching_direct_tip() {
    use temet_work_core::model::Stage;
    use temet_work_core::tidy::{Action, Proof, Source, proof};
    let r = repos("tidy");
    let mut part = local::part(Local::new(&r.root));
    let mut w = worktree_world(&r, 1, LOCAL, None);
    let project = ProjectId::new("watch");
    let repo = "ankh-morpork/watch";
    w.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: repo.into(),
        code_host: None,
        repo: None,
    });
    w.folders.get_mut(&folder()).unwrap().holder = Some(issue());
    let Outcome::Done { events, .. } = prepare_raw(&mut part, &w, 1) else {
        panic!("prepare")
    };
    assert!(
        matches!(
            events.as_slice(),
            [Event::TidyProof { .. }, Event::FolderPrepared { .. }]
        ),
        "{events:?}"
    );
    let wt = issue_worktree(&r, "issue-12");
    assert!(part.observations().iter().any(|seen| matches!(
        seen, temet_work_core::unheld::Observation::Worktree { path, dirty: false, .. }
        if Path::new(path) == wt
    )));
    for e in events {
        w.apply(&e);
    }
    assert_eq!(prepare(&mut part, &w, 2), prepared(), "reuse has no proof");
    let head = r.origin_main();
    let reference = "refs/heads/issue-12";
    let selected = |part: &mut Runners, w: &World, safe: bool| {
        let items = tidy_run(part, &mut w.clone(), false, safe);
        items
            .into_iter()
            .filter(|item| item.action == Action::Remove)
            .count()
    };
    assert_eq!(selected(&mut part, &w, true), 0);
    let i = w.issues.get_mut(&issue()).unwrap();
    i.stage = Stage::Merging;
    i.folder = Some(folder());
    i.pulls.insert(project.clone(), "12".into());
    w.apply(&proof(
        &issue(),
        Proof::Merged(Source {
            project: project.clone(),
            host: "fake".into(),
            repo: repo.into(),
            number: "12".into(),
            branch: "issue-12".into(),
            head: head.clone(),
        }),
    ));
    w.apply(&Event::Merged {
        issue: issue(),
        repo: Some(project),
        snapshot: None,
        commit: Some("b".repeat(40)),
    });
    assert!(w.folders[&folder()].removing.is_some());
    assert_eq!(selected(&mut part, &w, true), 0, "removal pending");
    w.apply(&Event::WorktreeRemoved { folder: folder() });
    assert_eq!(selected(&mut part, &w, true), 0, "worktree exists");
    git(&r.watch, &["worktree", "remove", wt.to_str().unwrap()]);
    git(&r.watch, &["switch", "issue-12"]);
    assert_eq!(selected(&mut part, &w, true), 0, "checked out");
    git(
        &r.watch,
        &["commit", "--allow-empty", "-m", "Keep my changes"],
    );
    let ahead = git(&r.watch, &["rev-parse", "HEAD"]);
    git(&r.watch, &["switch", "main"]);
    assert_eq!(selected(&mut part, &w, true), 0, "local-only commit");
    assert_eq!(git(&r.watch, &["rev-parse", reference]), ahead);
    git(&r.watch, &["update-ref", reference, &head, &ahead]);
    assert_eq!(selected(&mut part, &w, false), 0, "open pull");
    {
        use std::os::unix::fs::PermissionsExt;
        let bin = r.root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        put(
            &bin,
            "git",
            format!(
                r#"#!/bin/sh
set -eu
export PATH=${{PATH#*:}}
if [ "$1" = update-ref ] && [ "$3" = -d ]; then
    git update-ref {reference} {ahead} {head}
    echo moved >> "$HOME/updates"
fi
exec git "$@"
"#
            ),
        );
        std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut race = local::part(Local::new(&r.root).with_bin(bin));
        let mut changed = w.clone();
        let items = tidy_run(&mut race, &mut changed, false, true);
        assert_eq!(read(&r.root, "updates").as_deref(), Some("moved\n"));
        assert_eq!(git(&r.watch, &["rev-parse", reference]), ahead);
        assert!(
            !items.iter().any(|i| i.action == Action::Remove),
            "{items:?}"
        );
        assert!(
            items.iter().any(|i| matches!(i.action, Action::Failed(_))),
            "{items:?}"
        );
        let request = changed.tidy_request(&None, false).unwrap();
        let [branch] = request.machines[&MachineId::new(LOCAL)].branches.as_slice() else {
            panic!("local proof retired")
        };
        assert!(!branch.local_done);
        git(&r.watch, &["update-ref", reference, &head, &ahead]);
    }
    git(&r.watch, &["symbolic-ref", reference, "refs/heads/main"]);
    assert_eq!(selected(&mut part, &w, true), 0, "symbolic");
    git(&r.watch, &["update-ref", "--no-deref", reference, &head]);
    git(
        &r.watch,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/issue-12",
        ],
    );
    assert_eq!(selected(&mut part, &w, true), 0, "default");
    git(
        &r.watch,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(
        &r.watch,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.com/lancre/watch",
        ],
    );
    assert_eq!(selected(&mut part, &w, true), 0, "origin changed");
    git(
        &r.watch,
        &["remote", "set-url", "origin", r.origin.to_str().unwrap()],
    );
    let mut other = w.clone();
    other.folders.get_mut(&folder()).unwrap().kind = FolderKind::Worktree {
        checkout: r.seed.display().to_string(),
    };
    git(&r.seed, &["branch", "issue-12", &head]);
    assert_eq!(
        selected(&mut part, &other, true),
        0,
        "same name in another checkout"
    );
    assert_eq!(git(&r.seed, &["rev-parse", reference]), head);
    let preview = tidy_run(&mut part, &mut w, true, true);
    assert_eq!(git(&r.watch, &["rev-parse", reference]), head);
    assert_eq!(
        preview
            .iter()
            .filter(|i| i.action == Action::Remove)
            .count(),
        1,
        "{preview:?}"
    );
    let fake = runner::fake::FakeRunner::default();
    let counts = std::sync::Arc::new(std::sync::Mutex::new(runner::fake::Cleanup::default()));
    let mut fixtures = local::part(fake.with_cleanup(counts.clone()));
    let mut fixture = w.clone();
    for (name, closed) in [("vimes", true), ("carrot", false)] {
        use temet_work_core::ids::AgentId;
        use temet_work_core::model::AgentState;
        use temet_work_core::tidy::Terminal;
        let agent = AgentId::new(name);
        let digest = runner::digest(name);
        fixture.apply(&Event::AgentStarted {
            agent: agent.clone(),
            issue: Some(issue()),
            group: GroupId::new("watch"),
            machine: MachineId::new(LOCAL),
            role: Role::Author,
            folder: None,
            fresh: None,
            secret_digest: Some(digest.clone()),
            runtime: None,
            model: None,
            effort: None,
            session_id: None,
            base: None,
            brief: None,
            issue_text: None,
        });
        let terminal = Terminal {
            core: Some("watch".into()),
            agent: agent.clone(),
            launch: digest.0,
            issue: issue(),
            group: "watch".into(),
            started: fixture.agents[&agent].started,
            machine: MachineId::new(LOCAL),
            runner: "fake".into(),
            terminal: name.into(),
            closed: false,
            ended: false,
        };
        fixture.apply(&proof(&issue(), Proof::Opened(terminal.clone())));
        if closed {
            fixture.apply(&proof(&issue(), Proof::Closed(terminal)));
        }
        fixture.apply(&Event::AgentChanged {
            agent,
            state: AgentState::Ended,
            lost: false,
        });
    }
    let mut fixture =
        World::from_loaded(fixture.objects().without_done_plans(), Default::default());
    let before = tidy_run(&mut fixtures, &mut fixture, true, true);
    assert_eq!(
        before.iter().filter(|i| i.action == Action::Remove).count(),
        3,
        "{before:?}"
    );
    {
        let c = counts.lock().unwrap();
        assert_eq!(
            (c.lists, c.signals.len(), c.waits, c.closes, c.deletions),
            (1, 0, 0, 0, 0)
        );
    }
    assert_eq!(tidy_run(&mut fixtures, &mut fixture, false, true), before);
    assert!(tidy_run(&mut fixtures, &mut fixture, false, true).is_empty());
    let c = counts.lock().unwrap();
    assert_eq!((c.lists, c.waits, c.closes, c.deletions), (3, 1, 1, 1));
    assert_eq!(c.signals, [(0, "TERM"), (5000, "KILL")]);
    let initial = w.clone();
    assert_eq!(tidy_run(&mut part, &mut w, false, true), preview);
    assert!(!git_status(&r.watch, &["rev-parse", "--verify", reference]).0);
    git(&r.watch, &["branch", "issue-12", &head]);
    assert_eq!(
        selected(&mut part, &initial, true),
        0,
        "recreated at the same head"
    );
    assert!(tidy_run(&mut part, &mut w, false, true).is_empty());
    assert_eq!(git(&r.watch, &["rev-parse", reference]), head);
}

#[test]
fn local_docs_are_ignored_untracked_and_contained() {
    use serde_json::json;
    use std::os::unix::fs::symlink;
    let r = repos("local-docs");
    put(
        &r.watch,
        ".git/info/exclude",
        "CLAUDE.md\n!CLAUDE.local.md\n.claude/rules/\n.claude/settings.json\n",
    );
    put(&r.watch, "CLAUDE.md", "Night watch\n");
    put(&r.watch, "CLAUDE.local.md", "unignored");
    put(&r.watch, ".claude/rules/night/oath.md", "Oath");
    put(&r.watch, ".claude/rules/tracked.md", "tracked");
    git(&r.watch, &["add", "-f", ".claude/rules/tracked.md"]);
    put(&r.watch, ".claude/settings.json", "{}");
    put(&r.watch, ".claude/rules/binary", b"\0");
    put(&r.watch, ".claude/rules/large", vec![b'a'; 128 * 1024 + 1]);
    symlink(&r.seed, r.watch.join(".claude/rules/link")).unwrap();
    symlink(r.seed.join("README"), r.watch.join(".claude/rules/file")).unwrap();
    let run = |root: &Path, path: Option<&str>| {
        let input = json!({"Files":{"root":root,"path":path}});
        let answer = runner::project_reads::helper(&input.to_string(), |_, _| panic!()).unwrap();
        serde_json::from_str::<Result<serde_json::Value, String>>(&answer)
            .unwrap()
            .map(|v| v["Files"].clone())
    };
    assert_eq!(
        run(&r.watch, None).unwrap()["paths"],
        json!([".claude/rules/night/oath.md", "CLAUDE.md"])
    );
    assert_eq!(
        run(&r.root.join("missing"), None).unwrap()["paths"],
        json!([])
    );
    assert_eq!(
        run(&r.watch, Some("CLAUDE.md")).unwrap()["content"],
        "Night watch\n"
    );
    for path in [
        "CLAUDE.local.md",
        "README",
        "/CLAUDE.md",
        "../CLAUDE.md",
        ".claude/settings.json",
        ".claude/rules/../../CLAUDE.md",
        ".claude/rules/tracked.md",
        ".claude/rules/file",
        ".claude/rules/link/README",
        ".claude/rules/binary",
        ".claude/rules/large",
        ".claude/rules/night",
    ] {
        assert!(run(&r.watch, Some(path)).is_err(), "{path}");
    }
    let oath = r.watch.join(".claude/rules/night/oath.md");
    std::fs::remove_file(&oath).unwrap();
    symlink(r.seed.join("README"), &oath).unwrap();
    assert!(run(&r.watch, Some(".claude/rules/night/oath.md")).is_err());
    git(&r.watch, &["add", "-f", "CLAUDE.md"]);
    assert!(run(&r.watch, Some("CLAUDE.md")).is_err());
    let linked = r.root.join("other");
    git(
        &r.watch,
        &["worktree", "add", "--detach", linked.to_str().unwrap()],
    );
    let input = json!({"Sessions":{"machine":"ankh","checkouts":[r.watch],"roots":[r.watch]}});
    runner::project_reads::helper(&input.to_string(), |machine, roots| {
        assert_eq!(machine, "ankh");
        assert!(roots.contains(&linked.canonicalize().unwrap()));
        Ok(Default::default())
    })
    .unwrap();
}
