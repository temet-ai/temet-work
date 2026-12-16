//! `change`, `show`, `search`, `code` and `ci` through the code-host part, a project's
//! own file, and the check of what `ready` names, against a bare repository
//! each test makes on disk as the code host's origin.

use temet_work_core::Commands as _;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

mod common;

use codehost::copy::Copies;
use codehost::read::{self, NewCommit, Range, Since};
use codehost::{
    BlockingCodeHost, CheckRun, Checks, CodeHostError, CodeHosts, FakeChannel, FakeCodeHost, Pull,
    PullOfCommit, PullState, RunState,
};
use common::{Origin, REMOVED, Scratch, cases, git, scratch};
use temet_work_core::files::parse_project;
#[path = "common/merge.rs"]
mod merge_fixture;
use merge_fixture::carry_out_here;
use temet_work_core::host::due_here;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{LandedCommit, Plan, Stage};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::{Answer, At, Claims, Command, Effect, Event, Outcome, Part, Stream, World};

fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

/// A world with project `id` on code host "fake" for each of `repos`, as (id,
/// repository name), and watch#12 in review with pull request 57 in each.
fn world(repos: &[(&str, &str)]) -> World {
    let mut w = World::default();
    for (id, name) in repos {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(*id),
            tracker: "fake".into(),
            name: (*name).into(),
            code_host: None,
            repo: None,
        });
    }
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: watch_12(),
        title: "A night shift rota".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::InReview { round: 1 };
    for (id, _) in repos {
        i.pulls.insert(ProjectId::new(*id), "57".into());
    }
    w
}

fn city_12() -> IssueId {
    IssueId::new("city", "12")
}

/// A world with area city of projects watch and guild, and city#12 in review
/// with pull request 57 in each, its plan naming watch first.
fn city() -> World {
    let mut w = world(&[
        ("watch", "ankh-morpork/watch"),
        ("guild", "ankh-morpork/guild"),
    ]);
    w.apply(&Event::AreaDefined {
        area: ProjectId::new("city"),
        name: "The city".into(),
        projects: vec![ProjectId::new("watch"), ProjectId::new("guild")],
        tracker: "fake".into(),
        tracker_name: "CITY".into(),
    });
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: city_12(),
        title: "A night shift for the guild too".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        from_outside: false,
        closed: false,
    });
    let i = w.issues.get_mut(&city_12()).expect("issue");
    i.stage = Stage::InReview { round: 1 };
    i.plan = Some(Plan {
        repos: vec![ProjectId::new("watch"), ProjectId::new("guild")],
        ..Plan::default()
    });
    for id in ["guild", "watch"] {
        i.pulls.insert(ProjectId::new(id), "57".into());
    }
    w
}

/// The part with a fake code host whose repositories clone from `origins`,
/// as (name, origin), keeping its copies under `dir`.
fn codehosts(dir: &Path, origins: &[(&str, &Origin)]) -> CodeHosts {
    let mut host = FakeCodeHost::default();
    for (name, origin) in origins {
        host.clones
            .insert((*name).into(), origin.bare.to_string_lossy().into_owned());
        host.pulls.push((
            (*name).into(),
            Pull {
                title: None,
                base: None,
                number: "57".into(),
                state: PullState::Open,
                checks: Some(Checks::Pending),
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: "watch-12-night-shift".into(),
                head: String::new(),
                runs: None,
            },
        ));
    }
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    part
}

/// The text `command` answers with, or its refusal.
fn read(part: &mut CodeHosts, w: &World, command: Command) -> Result<String, String> {
    part.read(w, &command)
        .expect("the code-host part answers it")
        .and_then(Answer::wait)
}

fn show(project: &str, path: &str, at: Option<At>) -> Command {
    Command::Show {
        project: ProjectId::new(project),
        path: path.into(),
        at,
        on: None,
    }
}

fn search(pattern: &str, at: Option<At>) -> Command {
    Command::Search {
        project: ProjectId::new("watch"),
        pattern: pattern.into(),
        at,
        hide: Vec::new(),
    }
}

/// How many git commands so far began with `word`.
fn count(part: &CodeHosts, word: &str) -> usize {
    let copies = part.copies_kept().expect("copies");
    let ran = copies.ran.lock().expect("ran");
    ran.iter()
        .filter(|a| a.first().map(String::as_str) == Some(word))
        .count()
}

/// The watch repository: main with a README and a rota, then branch
/// watch-12-night-shift pushed as pull request 57 with two commits, and main
/// moved on by one more commit after the branch left it.
struct Watch {
    origin: Origin,
    first: String,
    night: String,
    moved: String,
}

fn watch(dir: &Path) -> Watch {
    let origin = Origin::new(dir, "watch");
    let ids = origin.import(&[
        (
            None,
            &[
                ("README.md", "The Night Watch\n"),
                ("src/rota.rs", "pub fn rota() -> &'static str { \"day\" }\n"),
                ("src/bell.rs", "pub fn ring() {}\n"),
            ],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[(
                "src/rota.rs",
                "pub fn rota() -> &'static str { \"night\" }\n",
            )],
            "A night shift on the rota",
            "refs/pull/57/head",
        ),
        (
            Some(":2"),
            &[("src/lamp.rs", "pub fn light() {}\n")],
            "A lamp for the night",
            "refs/pull/57/head",
        ),
        (
            Some(":1"),
            &[("README.md", "The City Watch\n")],
            "Rename the watch",
            "refs/heads/main",
        ),
    ]);
    Watch {
        origin,
        first: ids[0].clone(),
        night: ids[2].clone(),
        moved: ids[3].clone(),
    }
}

#[test]
fn docs_lists_default_head_without_a_checkout() {
    let dir = scratch("docs");
    let repo = watch(&dir);
    repo.origin.import(&[
        (
            Some(&repo.moved),
            &[
                ("README", "Watch"),
                ("AGENTS.md", "Rota"),
                ("docs/guide.md", "Guide"),
                ("docs/maps/yard.txt", "Yard"),
                ("src/notes.md", "Notes"),
                ("bell.txt", "Bell"),
            ],
            "Watch notes",
            "refs/heads/main",
        ),
        (
            Some(&repo.night),
            &[("night.md", "Night")],
            "Night notes",
            "refs/pull/57/head",
        ),
    ]);
    let mut part = codehosts(&dir, &[("ankh-morpork/watch", &repo.origin)]);
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let reply = read(
        &mut part,
        &w,
        Command::Docs {
            project: ProjectId::new("watch"),
        },
    )
    .unwrap();
    let list: temet_work_core::project_reads::Documents = serde_json::from_str(&reply).unwrap();
    assert!(list.errors.is_empty());
    assert!(list.documents.iter().all(|doc| doc.machine.is_none()));
    assert_eq!(
        list.documents
            .iter()
            .map(|d| d.path.as_str())
            .collect::<Vec<_>>(),
        [
            "AGENTS.md",
            "README",
            "README.md",
            "docs/guide.md",
            "docs/maps/yard.txt"
        ]
    );
    assert_eq!(count(&part, "ls-tree"), 1);
    assert_eq!(
        git(
            &dir.join("copies/fake/ankh-morpork/watch.git"),
            &["rev-parse", "--is-bare-repository"]
        ),
        "true"
    );
}

/// The watch repository, watch#12 in review with pull request 57 on it, and one
/// part that keeps one copy of it for every case.
struct Shared {
    dir: Scratch,
    repo: Watch,
    w: World,
    part: CodeHosts,
}

/// A case of [`show_search_and_change_read_one_repository_at_each_point`].
type SharedCase = fn(&mut Shared);

#[test]
fn show_search_and_change_read_one_repository_at_each_point() {
    let dir = scratch("watch");
    let repo = watch(&dir);
    let part = codehosts(&dir, &[("ankh-morpork/watch", &repo.origin)]);
    let mut shared = Shared {
        dir,
        repo,
        w: world(&[("watch", "ankh-morpork/watch")]),
        part,
    };
    let list: &[(&str, SharedCase)] = &[
        (
            "readers share one copy, a second read clones nothing and it has no working tree",
            readers_share_one_copy_a_second_read_clones_nothing_and_it_has_no_working_tree,
        ),
        (
            "show prints a file at the default head, a pull request's head and a commit",
            show_prints_a_file_at_the_default_head_a_pull_requests_head_and_a_commit,
        ),
        (
            "show lists a directory with a slash after each folder",
            show_lists_a_directory_with_a_slash_after_each_folder,
        ),
        (
            "show refuses a path, a commit or a pull request the repository does not have",
            show_refuses_a_path_a_commit_or_a_pull_request_the_repository_does_not_have,
        ),
        (
            "search prints each matching line at each point and says so when none match",
            search_prints_each_matching_line_at_each_point_and_says_so_when_none_match,
        ),
        (
            "a change leaves out the hidden paths",
            a_change_leaves_out_the_hidden_paths,
        ),
        (
            "change prints the pull request from where its branch left the default branch",
            change_prints_the_pull_request_from_where_its_branch_left_the_default_branch,
        ),
        (
            "change refuses an issue with no open pull request",
            change_refuses_an_issue_with_no_open_pull_request,
        ),
        (
            "a read at a head shows a commit pushed just before it",
            a_read_at_a_head_shows_a_commit_pushed_just_before_it,
        ),
        (
            "a read at a commit the copy holds fetches nothing",
            a_read_at_a_commit_the_copy_holds_fetches_nothing,
        ),
        (
            "definitions, calls and touched functions share the same copy",
            functions_and_callers_read_the_shared_copy,
        ),
    ];
    cases(list, |case| case(&mut shared));
}

fn functions_and_callers_read_the_shared_copy(s: &mut Shared) {
    use read::{FunctionChange, FunctionHead, touched_functions};
    let Shared { repo, w, part, .. } = s;
    let origin = &repo.origin;
    let prev = git(&origin.bare, &["rev-parse", "main"]);
    let bell = "/// Wake the watch.\n#[inline]\npub fn ring() {\n    sound();\n}";
    let rota = "impl Watch {\n    fn report(&self) { ring(); }\n}\nfn day() { let _ = ring; }\n";
    let js = "export const night = () => tower.ring();\n\
              class Bell {\n  report() { return 'ring()'; }\n  quiet = () => 0;\n}\n\
              // ring()\nfunction outer() { function inner() {} }\n";
    let ids = origin.import(&[
        (
            Some(&prev),
            &[
                ("src/bell.rs", bell),
                ("src/rota.rs", rota),
                ("watch.js", js),
            ],
            "Ring the bell",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[("src/bell.rs", "pub fn ring() {}\n")],
            "Quiet bell",
            "refs/pull/57/head",
        ),
        (
            Some(":1"),
            &[("README.md", "New watch house\n")],
            "New watch house",
            "refs/heads/main",
        ),
    ]);
    let [base, head, main] = ids.as_slice() else {
        panic!("three commits")
    };
    git(&origin.bare, &["update-ref", "refs/heads/quiet", head]);
    let project = watch_repo(origin);
    let copies = part.copies_kept().unwrap();
    let query = |name: &str, callers: bool, at: Option<&str>, hidden: &[&str]| Command::Code {
        project: watch_project(),
        query: name.into(),
        callers,
        at: at.map(String::from),
        hide: hidden.iter().copied().map(String::from).collect(),
    };
    let batches = || {
        copies
            .ran
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.as_slice() == ["cat-file", "--batch"])
            .count()
    };
    let trees = count(part, "ls-tree");
    let fetches = count(part, "fetch");
    let command = query("ring", false, None, &[]);
    let mut deferred = || part.read(w, &command).unwrap().unwrap();
    let (one, two) = (deferred(), deferred());
    assert_eq!(count(part, "ls-tree"), trees);
    let whole = format!("src/bell.rs:1-5 ring at {}\n{bell}\n", &main[..12]);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| one.wait());
        assert_eq!(two.wait().unwrap(), whole);
        assert_eq!(first.join().unwrap().unwrap(), whole);
    });
    assert_eq!(count(part, "fetch"), fetches + 2);
    assert_eq!(count(part, "ls-tree"), trees + 1);
    assert_eq!(batches(), 1);
    let at = Some(main.as_str());
    assert_eq!(
        read(part, w, query("src/bell.rs:4", false, at, &[])).unwrap(),
        whole
    );
    let blobs = count(part, "cat-file");
    let sites = "src/rota.rs:2:24 Watch::report\nwatch.js:1:34 night\n";
    for name in ["ring", "src/bell.rs:1"] {
        assert_eq!(read(part, w, query(name, true, at, &[])).unwrap(), sites);
    }
    assert_eq!(count(part, "fetch"), fetches + 2);
    assert_eq!(count(part, "ls-tree"), trees + 1);
    assert_eq!(count(part, "cat-file"), blobs);
    let err = read(part, w, query("report", false, at, &[])).unwrap_err();
    assert!(
        err.ends_with("\nsrc/rota.rs:2 Watch::report\nwatch.js:3 Bell.report"),
        "{err}"
    );
    for (name, body) in [
        ("Watch::report", "fn report(&self) { ring(); }"),
        ("night", "export const night = () => tower.ring();"),
        ("Bell.report", "report() { return 'ring()'; }"),
        ("Bell.quiet", "quiet = () => 0"),
        ("watch.js:7", "function inner() {}"),
    ] {
        let found = read(part, w, query(name, false, at, &[])).unwrap();
        assert!(found.ends_with(&format!("\n{body}\n")), "{found}");
    }
    let visible = read(part, w, query("report", false, at, &["src/"])).unwrap();
    assert!(visible.starts_with("watch.js:3-3 Bell.report"));
    assert_eq!(
        read(part, w, query("ring", true, at, &["watch.js"])).unwrap(),
        "src/rota.rs:2:24 Watch::report\n"
    );
    assert!(read(part, w, query("ring", true, at, &["src/"])).is_err());
    assert!(
        read(part, w, query("night", true, at, &[]))
            .unwrap()
            .starts_with("no callers of night")
    );
    for name in [
        "missing",
        "src/rota.rs:0",
        "src/rota.rs:27",
        "src/rota.rs:two",
        "../src/rota.rs:2",
    ] {
        assert!(
            read(part, w, query(name, false, at, &[])).is_err(),
            "{name}"
        );
    }
    assert_eq!(count(part, "fetch"), fetches + 2);
    let tips = [
        FunctionHead::Pull {
            number: "57".into(),
            head: "refs/pull/57/head".into(),
        },
        FunctionHead::Branch("quiet".into()),
    ];
    let diffs = count(part, "diff");
    for (i, tip) in tips.iter().enumerate() {
        let touched = touched_functions(Arc::clone(&copies), &project, tip, &[]).unwrap();
        assert_eq!(&touched.base, base);
        assert_eq!(&touched.head, head);
        assert_eq!(
            touched.changes,
            [FunctionChange {
                path: "src/bell.rs".into(),
                name: "ring".into(),
                before: Some(1..=5),
                after: Some(1..=1)
            }]
        );
        assert_eq!(count(part, "diff"), diffs + i + 1);
        assert_eq!(count(part, "fetch"), fetches + 4 + i * 2);
        assert_eq!(batches(), 3);
    }
    let old = read(part, w, query("ring", false, Some(&head[..12]), &[])).unwrap();
    assert!(old.ends_with("\npub fn ring() {}\n"));
    assert_eq!(count(part, "fetch"), fetches + 6);
    let bad = FunctionHead::Branch("quiet:main".into());
    assert!(touched_functions(Arc::clone(&copies), &project, &bad, &[]).is_err());
    assert_eq!(count(part, "fetch"), fetches + 6);
    assert!(read(part, w, query("ring", false, Some(&"f".repeat(40)), &[])).is_err());
    assert_eq!(count(part, "fetch"), fetches + 7);

    let shifts = "fn start() { day() }\nfn start() { night() }\nfn stay() {}\n";
    let reordered = "fn start() { night() }\nfn start() { noon() }\n\
                     fn start() { day() }\nfn stay() {}\n";
    let later = origin.import(&[
        (
            Some(main),
            &[("shifts.rs", shifts)],
            "Shifts",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[
                ("shifts.rs", reordered),
                ("lamp.js", "export function light() {}\n"),
                ("src/bell.rs", REMOVED),
            ],
            "Replace the bell",
            "refs/heads/lamps",
        ),
    ]);
    let tip = FunctionHead::Branch("lamps".into());
    let result = touched_functions(Arc::clone(&copies), &project, &tip, &[]).unwrap();
    assert_eq!(result.base, later[0]);
    assert_eq!(result.head, later[1]);
    assert_eq!(
        result.changes,
        [
            FunctionChange {
                path: "lamp.js".into(),
                name: "light".into(),
                before: None,
                after: Some(1..=1)
            },
            FunctionChange {
                path: "shifts.rs".into(),
                name: "start".into(),
                before: None,
                after: Some(2..=2)
            },
            FunctionChange {
                path: "src/bell.rs".into(),
                name: "ring".into(),
                before: Some(1..=5),
                after: None
            },
        ]
    );
    let hidden = touched_functions(
        Arc::clone(&copies),
        &project,
        &tip,
        &["src/".into(), "lamp.js".into()],
    )
    .unwrap();
    assert_eq!(hidden.changes, &result.changes[1..2]);
    let project = watch_project();
    for round in [1, 2] {
        let request = temet_work_core::prompt::Request {
            issue: watch_12(),
            stage: "review".into(),
            round,
            pulls: w.issues[&watch_12()].pulls.clone(),
            heads: [(project.clone(), later[1].clone())].into(),
            previous: [(
                project.clone(),
                temet_work_core::prompt::Revision {
                    pull: "57".into(),
                    head: head.clone(),
                },
            )]
            .into(),
        };
        let before = (
            count(part, "diff"),
            count(part, "log"),
            count(part, "merge-base"),
            batches(),
        );
        let gathered = part.gather(w, &request).unwrap()();
        let [change] = gathered.as_slice() else {
            panic!("{gathered:?}")
        };
        assert_eq!(change.head, later[1]);
        assert_eq!(change.base, later[0]);
        assert!(
            change
                .commits
                .as_ref()
                .unwrap()
                .contains("Replace the bell")
        );
        assert!(change.patch.as_ref().unwrap().contains("-    sound();"));
        assert!(
            change
                .delta
                .as_ref()
                .unwrap_or_else(|| panic!("no patch since in round {round}"))
                .as_ref()
                .unwrap()
                .contains("-pub fn ring() {}")
        );
        let functions = change.functions.as_ref().unwrap();
        for word in [
            "added lamp.js",
            "removed src/bell.rs",
            "pub fn ring()",
            "fn start() { noon() }",
        ] {
            assert!(functions.contains(word), "{functions}")
        }
        assert_eq!(
            (
                count(part, "diff"),
                count(part, "log"),
                count(part, "merge-base"),
                batches()
            ),
            (before.0 + 3, before.1 + 1, before.2 + 1, before.3 + 1),
            "round {round}"
        );
    }
    assert_eq!(count(part, "clone"), 1);
}

fn readers_share_one_copy_a_second_read_clones_nothing_and_it_has_no_working_tree(s: &mut Shared) {
    let Shared { dir, w, part, .. } = s;
    for _ in 0..2 {
        assert_eq!(
            read(part, w, show("watch", "README.md", None)).as_deref(),
            Ok("The City Watch\n")
        );
    }
    assert_eq!(count(part, "clone"), 1, "the second read clones nothing");
    let copy = dir.join("copies/fake/ankh-morpork/watch.git");
    assert_eq!(git(&copy, &["rev-parse", "--is-bare-repository"]), "true");
    let names: Vec<String> = std::fs::read_dir(&copy)
        .expect("copy")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    for checked_out in ["README.md", "src", ".git", "target"] {
        assert!(
            !names.iter().any(|n| n == checked_out),
            "{checked_out} in {names:?}"
        );
    }
    assert!(!dir.join("copies/fake/ankh-morpork/watch.git.part").exists());
}

fn show_prints_a_file_at_the_default_head_a_pull_requests_head_and_a_commit(s: &mut Shared) {
    let Shared { repo, w, part, .. } = s;
    let rota = |part: &mut CodeHosts, at| read(part, w, show("watch", "src/rota.rs", at));
    assert_eq!(
        rota(part, None).as_deref(),
        Ok("pub fn rota() -> &'static str { \"day\" }\n")
    );
    assert_eq!(
        rota(part, Some(At::Issue(watch_12()))).as_deref(),
        Ok("pub fn rota() -> &'static str { \"night\" }\n")
    );
    assert_eq!(
        read(
            part,
            w,
            show(
                "watch",
                "README.md",
                Some(At::Commit(repo.first[..10].into()))
            )
        )
        .as_deref(),
        Ok("The Night Watch\n")
    );
}

fn show_lists_a_directory_with_a_slash_after_each_folder(s: &mut Shared) {
    let Shared { w, part, .. } = s;
    assert_eq!(
        read(part, w, show("watch", "", None)).as_deref(),
        Ok("README.md\nsrc/\n")
    );
    assert_eq!(
        read(part, w, show("watch", "src/", Some(At::Issue(watch_12())))).as_deref(),
        Ok("bell.rs\nlamp.rs\nrota.rs\n")
    );
}

fn show_refuses_a_path_a_commit_or_a_pull_request_the_repository_does_not_have(s: &mut Shared) {
    let Shared {
        repo: _, w, part, ..
    } = s;
    let mut w = w.clone();
    let refused =
        |part: &mut CodeHosts, w: &World, command| read(part, w, command).expect_err("refused");
    let why = refused(part, &w, show("watch", "src/lamp.rs", None));
    assert_eq!(
        why,
        "watch (ankh-morpork/watch) has no src/lamp.rs at the default branch's head"
    );
    let why = refused(
        part,
        &w,
        show("watch", "README.md", Some(At::Commit("0123abcd".into()))),
    );
    assert_eq!(why, "watch (ankh-morpork/watch) has no commit 0123abcd");
    let why = refused(
        part,
        &w,
        show("watch", "README.md", Some(At::Commit("main".into()))),
    );
    assert!(why.starts_with("main is not a commit id"), "{why}");
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("lancre"),
        tracker: "fake".into(),
        name: "hills/lancre".into(),
        code_host: Some("nonesuch".into()),
        repo: None,
    });
    let why = refused(part, &w, show("lancre", "README.md", None));
    assert_eq!(why, "no code host \"nonesuch\" in this build");
    w.issues.get_mut(&watch_12()).expect("issue").pulls.clear();
    let why = refused(
        part,
        &w,
        show("watch", "README.md", Some(At::Issue(watch_12()))),
    );
    assert_eq!(why, "watch#12 has no pull request in watch on record");
}

fn a_read_at_a_head_shows_a_commit_pushed_just_before_it(s: &mut Shared) {
    let Shared { repo, w, part, .. } = s;
    let lamp = |part: &mut CodeHosts| {
        read(
            part,
            w,
            show("watch", "src/lamp.rs", Some(At::Issue(watch_12()))),
        )
    };
    assert_eq!(lamp(part).as_deref(), Ok("pub fn light() {}\n"));
    assert_eq!(
        read(part, w, show("watch", "README.md", None)).as_deref(),
        Ok("The City Watch\n")
    );
    repo.origin.commit(
        Some(&repo.night),
        &[("src/lamp.rs", "pub fn light() { trim() }\n")],
        "Trim the lamp",
        "refs/pull/57/head",
    );
    repo.origin.commit(
        Some(&repo.moved),
        &[("README.md", "The City Watch, Pseudopolis Yard\n")],
        "Move house",
        "refs/heads/main",
    );
    assert_eq!(lamp(part).as_deref(), Ok("pub fn light() { trim() }\n"));
    assert_eq!(
        read(part, w, show("watch", "README.md", None)).as_deref(),
        Ok("The City Watch, Pseudopolis Yard\n")
    );
}

fn a_read_at_a_commit_the_copy_holds_fetches_nothing(s: &mut Shared) {
    let Shared { repo, w, part, .. } = s;
    read(part, w, show("watch", "README.md", None)).expect("first read");
    let fetches = count(part, "fetch");
    for commit in [&repo.first, &repo.moved] {
        read(
            part,
            w,
            show("watch", "README.md", Some(At::Commit(commit.clone()))),
        )
        .expect("held");
        read(part, w, search("watch", Some(At::Commit(commit.clone())))).expect("held");
    }
    assert_eq!(
        count(part, "fetch"),
        fetches,
        "nothing fetched for a held commit"
    );
    let later = repo.origin.commit(
        Some(&repo.moved),
        &[("src/bell.rs", "pub fn ring() { clang() }\n")],
        "Clang",
        "refs/heads/main",
    );
    assert_eq!(
        read(
            part,
            w,
            show("watch", "src/bell.rs", Some(At::Commit(later)))
        )
        .as_deref(),
        Ok("pub fn ring() { clang() }\n")
    );
    assert!(count(part, "fetch") > fetches);
}

fn search_prints_each_matching_line_at_each_point_and_says_so_when_none_match(s: &mut Shared) {
    let Shared { repo, w, part, .. } = s;
    assert_eq!(
        read(part, w, search("pub fn (rota|light)", None)).as_deref(),
        Ok("src/rota.rs:1:pub fn rota() -> &'static str { \"day\" }\n")
    );
    assert_eq!(
        read(
            part,
            w,
            search("pub fn (rota|light)", Some(At::Issue(watch_12())))
        )
        .as_deref(),
        Ok(
            "src/lamp.rs:1:pub fn light() {}\nsrc/rota.rs:1:pub fn rota() -> &'static str { \"night\" }\n"
        )
    );
    assert_eq!(
        read(
            part,
            w,
            search("Night", Some(At::Commit(repo.first.clone())))
        )
        .as_deref(),
        Ok("README.md:1:The Night Watch\n")
    );
    assert_eq!(
        read(part, w, search("Night", None)).as_deref(),
        Ok("no line matches Night in watch (ankh-morpork/watch) at the default branch's head\n")
    );
    let bad = read(part, w, search("(", None)).expect_err("refused");
    assert!(
        bad.starts_with("search for ( in watch (ankh-morpork/watch):"),
        "{bad}"
    );
}

#[test]
fn a_search_leaves_out_the_hidden_paths_and_prints_at_most_its_limit_of_lines() {
    let dir = scratch("search-hide");
    let origin = Origin::new(&dir, "watch");
    let many: String = (0..codehost::read::MOST_LINES + 5)
        .map(|n| format!("constable {n}\n"))
        .collect();
    origin.commit(
        None,
        &[
            ("src/clock.rs", "// the dragon sleeps\n"),
            ("scorers/judge.rs", "// the dragon wakes\n"),
            ("tests/hidden.rs", "// the dragon flies\n"),
            ("roll.txt", &many),
        ],
        "Dragons and the roll",
        "refs/heads/main",
    );
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let mut part = codehosts(&dir, &[("ankh-morpork/watch", &origin)]);
    let hidden = Command::Search {
        project: ProjectId::new("watch"),
        pattern: "dragon".into(),
        at: None,
        hide: vec!["scorers/".into(), "tests/hidden.rs".into()],
    };
    assert_eq!(
        read(&mut part, &w, hidden).as_deref(),
        Ok("src/clock.rs:1:// the dragon sleeps\n")
    );

    let text = read(&mut part, &w, search("constable", None)).expect("found");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), codehost::read::MOST_LINES + 1);
    assert_eq!(lines[0], "roll.txt:1:constable 0");
    assert_eq!(
        lines.last().copied(),
        Some("and 5 more matching lines not printed; give a narrower pattern")
    );
}

fn a_change_leaves_out_the_hidden_paths(s: &mut Shared) {
    let Shared { w, part, .. } = s;
    for by_commit in [false, true] {
        let hidden = Command::Change {
            json: false,
            issue: watch_12(),
            project: None,
            by_commit,
            hide: vec!["src/lamp.rs".into()],
        };
        let text = read(part, w, hidden).expect("change");
        assert!(!text.contains("src/lamp.rs"), "{text}");
        assert!(text.contains("+++ b/src/rota.rs"), "{text}");
    }
    let files = read(
        part,
        w,
        Command::Change {
            json: true,
            issue: watch_12(),
            project: None,
            by_commit: false,
            hide: vec!["src/lamp.rs".into()],
        },
    )
    .expect("files");
    let files: temet_work_core::pane::FilesRead = serde_json::from_str(&files).expect("data");
    assert!(files.pulls[0].files.iter().all(|f| f.path != "src/lamp.rs"));
    assert!(
        files.pulls[0]
            .files
            .iter()
            .any(|f| f.path == "src/rota.rs" && f.added.is_some())
    );

    let folder = Command::Change {
        json: false,
        issue: watch_12(),
        project: None,
        by_commit: false,
        hide: vec!["src/".into()],
    };
    let text = read(part, w, folder).expect("change");
    assert!(!text.contains("src/"), "{text}");
}

fn change_prints_the_pull_request_from_where_its_branch_left_the_default_branch(s: &mut Shared) {
    let Shared { repo, w, part, .. } = s;
    let change = |by_commit| Command::Change {
        json: false,
        issue: watch_12(),
        project: None,
        by_commit,
        hide: Vec::new(),
    };
    let whole = read(part, w, change(false)).expect("change");
    let head = format!(
        "watch (ankh-morpork/watch): pull request 57, 2 commits from {} on the default branch to \
         {}; the whole change:\n",
        &repo.first[..12],
        &repo.night[..12]
    );
    assert!(whole.starts_with(&head), "{whole}");
    assert!(
        whole.contains("+pub fn rota() -> &'static str { \"night\" }"),
        "{whole}"
    );
    assert!(whole.contains("+++ b/src/lamp.rs"), "{whole}");
    assert!(!whole.contains("City Watch"), "{whole}");
    assert!(
        !whole.contains("A lamp for the night"),
        "no commit messages: {whole}"
    );

    let each = read(part, w, change(true)).expect("by commit");
    let rota = each
        .find("A night shift on the rota")
        .expect("first commit");
    let lamp = each.find("A lamp for the night").expect("second commit");
    assert!(rota < lamp, "in order: {each}");
    assert!(each.contains(&format!("commit {}\n", repo.night)), "{each}");
    assert!(each.contains("; each commit:\n"), "{each}");
    assert!(each.contains("+++ b/src/lamp.rs"), "{each}");
}

#[test]
fn change_prints_each_repository_under_its_name_and_a_project_picks_one() {
    let dir = scratch("change-two");
    let watch = watch(&dir);
    let guild = Origin::new(&dir, "guild");
    let charter = guild.commit(
        None,
        &[("charter.md", "The Guild\n")],
        "Charter",
        "refs/heads/main",
    );
    guild.commit(
        Some(&charter),
        &[("charter.md", "The Guild of Watchmen\n")],
        "Rename the guild",
        "refs/pull/57/head",
    );
    let w = city();
    let mut part = codehosts(
        &dir,
        &[
            ("ankh-morpork/watch", &watch.origin),
            ("ankh-morpork/guild", &guild),
        ],
    );
    let both = read(
        &mut part,
        &w,
        Command::Change {
            json: false,
            issue: city_12(),
            project: None,
            by_commit: false,
            hide: Vec::new(),
        },
    )
    .expect("both");
    let at_watch = both
        .find("watch (ankh-morpork/watch): pull request 57")
        .expect("watch");
    let at_guild = both
        .find("guild (ankh-morpork/guild): pull request 57")
        .expect("guild");
    assert!(at_watch < at_guild, "in the plan's order: {both}");
    let one = read(
        &mut part,
        &w,
        Command::Change {
            json: false,
            issue: city_12(),
            project: Some(ProjectId::new("guild")),
            by_commit: false,
            hide: Vec::new(),
        },
    )
    .expect("guild");
    assert!(one.starts_with("guild (ankh-morpork/guild)"), "{one}");
    assert!(!one.contains("watch (ankh-morpork/watch)"), "{one}");
    let why = read(
        &mut part,
        &w,
        Command::Change {
            json: false,
            issue: city_12(),
            project: Some(ProjectId::new("lancre")),
            by_commit: false,
            hide: Vec::new(),
        },
    )
    .expect_err("refused");
    assert_eq!(
        why,
        "city#12 has no open pull request in lancre; it has one in: watch, guild"
    );
}

fn change_refuses_an_issue_with_no_open_pull_request(s: &mut Shared) {
    let Shared { w, part, .. } = s;
    let mut w = w.clone();
    w.issues
        .get_mut(&watch_12())
        .expect("issue")
        .merged
        .insert(ProjectId::new("watch"));
    let why = read(
        part,
        &w,
        Command::Change {
            json: false,
            issue: watch_12(),
            project: None,
            by_commit: false,
            hide: Vec::new(),
        },
    )
    .expect_err("refused");
    assert_eq!(
        why,
        "watch#12 has no open pull request on record; its author names one with ready"
    );
}

#[test]
fn a_part_with_no_folder_for_copies_says_so() {
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let mut host = FakeCodeHost::default();
    host.clones
        .insert("ankh-morpork/watch".into(), "/nowhere/watch.git".into());
    let mut part = CodeHosts::default();
    part.add(Box::new(host));
    let why = read(&mut part, &w, show("watch", "README.md", None)).expect_err("refused");
    assert!(
        why.starts_with("this daemon keeps no copies of repositories"),
        "{why}"
    );
}

#[test]
fn ci_prints_each_check_and_the_output_of_each_failing_one() {
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let mut host = FakeCodeHost::default();
    host.pulls.push((
        "ankh-morpork/watch".into(),
        Pull {
            title: None,
            base: None,
            number: "57".into(),
            state: PullState::Open,
            checks: Some(Checks::Failed {
                failing: vec!["rust".into(), "clacks".into()],
            }),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: "watch-12-night-shift".into(),
            head: String::new(),
            runs: None,
        },
    ));
    let run =
        |name: &str, state, log: Option<&str>, summary: &str, address: Option<&str>| CheckRun {
            name: name.into(),
            state,
            log: log.map(String::from),
            summary: summary.into(),
            address: address.map(String::from),
        };
    host.runs.push((
        "ankh-morpork/watch".into(),
        "57".into(),
        vec![
            run("docs", RunState::Passed, None, "", None),
            run(
                "rust",
                RunState::Failed,
                Some("test rota::night ... FAILED\nassertion failed: rota() == \"night\"\n"),
                "",
                Some("https://fake.example.com/ankh-morpork/watch/runs/1"),
            ),
            run(
                "clacks",
                RunState::Failed,
                None,
                "The tower at Sto Lat did not answer",
                Some("https://clacks.example.com/status/57"),
            ),
            run("deploy", RunState::Running, None, "", None),
        ],
    ));
    let mut part = CodeHosts::default();
    part.add(Box::new(host));
    let text = read(
        &mut part,
        &w,
        Command::Ci {
            json: false,
            issue: watch_12(),
        },
    )
    .expect("ci");
    assert_eq!(
        text,
        "watch (ankh-morpork/watch): pull request 57\n  docs: passed\n  rust: failed\n  \
         clacks: failed\n  deploy: running\n\nThe output of rust's failed steps:\ntest \
         rota::night ... FAILED\nassertion failed: rota() == \"night\"\n\nclacks keeps no log \
         the code host gives: The tower at Sto Lat did not answer\n\
         https://clacks.example.com/status/57\n"
    );
    let json = read(
        &mut part,
        &w,
        Command::Ci {
            json: true,
            issue: watch_12(),
        },
    )
    .expect("ci data");
    let pulls: Vec<temet_work_core::pane::PullChecks> = serde_json::from_str(&json).expect("data");
    assert_eq!(pulls[0].state, "open");
    assert_eq!(pulls[0].checks.len(), 4);
    assert_eq!(pulls[0].checks[1].state, "failed");
    assert!(
        pulls[0].checks[1]
            .output
            .as_deref()
            .unwrap()
            .contains("FAILED")
    );
    assert!(pulls[0].checks[1].link.is_some());
    let mut empty = CodeHosts::default();
    empty.add(Box::new(FakeCodeHost::default()));
    let why = read(
        &mut empty,
        &w,
        Command::Ci {
            json: false,
            issue: watch_12(),
        },
    )
    .expect_err("refused");
    assert!(
        why.contains("not found: ankh-morpork/watch pull request 57"),
        "{why}"
    );
}

const CONFIG: &str = ".temet-work/config.toml";
const REVIEWER: &str = ".temet-work/briefs/reviewer.md";

fn watch_project() -> ProjectId {
    ProjectId::new("watch")
}

/// A world with only project watch, on code host "fake".
fn project_only() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch_project(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w
}

/// What `part` reports when asked what is due at `now_ms`, its work run here,
/// applied to `w`.
fn due_at(part: &mut CodeHosts, w: &mut World, now_ms: u64) -> Vec<Event> {
    let reported = due_here(part, w, now_ms);
    for e in &reported.events {
        w.apply(e);
    }
    reported.events
}

/// A read of a project file: its commit, text and briefs.
type FileRead = (String, Option<String>, BTreeMap<String, String>);

/// Each read of watch's own file among `events`.
fn file_reads(events: &[Event]) -> Vec<FileRead> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::ProjectFileRead {
                project,
                commit,
                text,
                briefs,
            } if *project == watch_project() => {
                Some((commit.clone(), text.clone(), briefs.clone()))
            }
            _ => None,
        })
        .collect()
}

fn briefs(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
        .collect()
}

#[test]
fn the_stage_file_and_the_role_files_it_names_are_read_with_the_project_file() {
    use temet_work_core::flow::{FILE, Facts};
    let dir = scratch("stage-file");
    let origin = Origin::new(&dir, "watch");
    let flow = "[[stage]]\nname = \"review\"\nreviewers = [\"vimes\"]\n";
    let vimes = Facts::default().agent_path("vimes");
    let unnamed = Facts::default().agent_path("nobby");
    let head = origin.commit(
        None,
        &[
            (FILE, flow),
            (vimes.as_str(), "Review for the Watch.\n"),
            (unnamed.as_str(), "Not named by the stage file.\n"),
        ],
        "The Watch's stages",
        "refs/heads/main",
    );
    let mut w = project_only();
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 0)),
        [(
            head,
            None,
            briefs(&[(FILE, flow), (vimes.as_str(), "Review for the Watch.\n")])
        )]
    );
    let (read, agents, default) = w.flow_of(&watch_project());
    assert!(!default);
    assert_eq!(read.stages[0].name, "review");
    assert_eq!(agents["vimes"], "Review for the Watch.\n");
}

#[test]
fn the_project_file_is_read_at_each_head_of_the_default_branch_never_from_a_pull_request_and_at_once_on_a_push()
 {
    let dir = scratch("file-heads");
    let origin = Origin::new(&dir, "watch");
    let none = origin.commit(
        None,
        &[("README.md", "The Night Watch\n")],
        "The watch house",
        "refs/heads/main",
    );
    let mut w = project_only();
    let channel = Arc::new(FakeChannel::default());
    let mut host = FakeCodeHost {
        channel: Some(Arc::clone(&channel)),
        ..FakeCodeHost::default()
    };
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 0)),
        [(none.clone(), None, BTreeMap::new())],
        "no file at start"
    );
    assert!(w.project_file_problems().is_empty());
    let first_text = "[checkout]\nsetup = \"make 2\"\n\n[briefs]\nreviewer = \".temet-work/briefs/reviewer.md\"\n";
    let first = origin.commit(
        Some(&none),
        &[
            (CONFIG, first_text),
            (REVIEWER, "Check that the bells ring on the hour.\n"),
        ],
        "Two rounds and a reviewer's rules",
        "refs/heads/main",
    );
    origin.commit(
        Some(&first),
        &[(CONFIG, "[checkout]\nsetup = \"make 9\"\n")],
        "Nine rounds",
        "refs/pull/57/head",
    );
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 60_000)),
        [(
            first.clone(),
            Some(first_text.to_string()),
            briefs(&[(REVIEWER, "Check that the bells ring on the hour.\n")])
        )],
        "the file once it is on the default branch"
    );
    assert_eq!(w.project_files[&watch_project()].commit, first);
    let (fetches, files) = (count(&part, "fetch"), count(&part, "cat-file"));
    assert!(due_at(&mut part, &mut w, 119_999).is_empty());
    assert_eq!(count(&part, "fetch"), fetches, "nothing before sync_every");
    assert!(
        due_at(&mut part, &mut w, 120_000).is_empty(),
        "the same head"
    );
    assert_eq!(count(&part, "fetch"), fetches + 1, "one fetch of the head");
    assert_eq!(
        count(&part, "cat-file"),
        files,
        "no file read at the same head"
    );
    origin.commit(
        Some(&first),
        &[(CONFIG, "[checkout]\nsetup = \"make 7\"\n")],
        "Seven rounds",
        "refs/pull/57/head",
    );
    assert!(due_at(&mut part, &mut w, 180_000).is_empty(), "a branch");
    let second_text = "[checkout]\nsetup = \"make 3\"\n";
    let second = origin.commit(
        Some(&first),
        &[(CONFIG, second_text)],
        "Three rounds",
        "refs/heads/main",
    );
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 240_000)),
        [(
            second.clone(),
            Some(second_text.to_string()),
            BTreeMap::new()
        )],
        "the new head"
    );
    assert!(due_at(&mut part, &mut w, 300_000).is_empty(), "once");
    assert_eq!(w.project_files[&watch_project()].commit, second);
    assert!(w.project_file_problems().is_empty());
    assert_eq!(part.problem(), None);
    let broken = "[checkout\nsetup = \"make 4\"\n";
    let third = origin.commit(
        Some(&second),
        &[(CONFIG, broken)],
        "A bracket short",
        "refs/heads/main",
    );
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 360_000)),
        [(third.clone(), Some(broken.to_string()), BTreeMap::new())]
    );
    let why = parse_project(broken).expect_err("does not parse");
    assert_eq!(
        w.project_file_problems(),
        [(
            format!("watch's .temet-work/config.toml at {}", &third[..12]),
            format!("{why}; the values of {} stay", &second[..12])
        )]
    );
    assert_eq!(
        w.settings[&(Scope::Project(watch_project()), None, "setup".to_string())].value,
        Value::Text("make 3".into())
    );
    w.apply(&Event::SettingSet {
        scope: Scope::Project(watch_project()),
        role: None,
        key: "webhook_channel".into(),
        value: Value::Text("https://channel.example.com/watch".into()),
        by: "person".into(),
    });
    channel.connect("ankh-morpork/watch");
    due_at(&mut part, &mut w, 420_000);
    let fetches = count(&part, "fetch");
    assert!(due_at(&mut part, &mut w, 1_020_000).is_empty());
    assert_eq!(count(&part, "fetch"), fetches, "no timer while connected");
    let mended = "[checkout]\nsetup = \"make 5\"\n";
    let fourth = origin.commit(
        Some(&third),
        &[(CONFIG, mended)],
        "Five rounds",
        "refs/heads/main",
    );
    channel.base_moved("ankh-morpork/watch");
    assert_eq!(
        file_reads(&due_at(&mut part, &mut w, 1_020_001)),
        [(fourth, Some(mended.to_string()), BTreeMap::new())],
        "at once"
    );
    assert!(
        w.project_file_problems().is_empty(),
        "the mended file reads"
    );
}

/// The watch repository with a project file and a reviewer's brief on main,
/// and four pull requests from there: 57 edits the file, 58 the brief, 59
/// neither, and 60 adds an author's brief and removes the reviewer's.
fn configured(dir: &Path) -> Origin {
    let origin = Origin::new(dir, "watch");
    origin.import(&[
        (
            None,
            &[
                ("README.md", "The Night Watch\n"),
                ("src/rota.rs", "pub fn rota() {}\n"),
                (CONFIG, "[review]\nrounds = 2\n"),
                (REVIEWER, "Check that the bells ring on the hour.\n"),
            ],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[(CONFIG, "[review]\nrounds = 1\n")],
            "One round is plenty",
            "refs/pull/57/head",
        ),
        (
            Some(":1"),
            &[(REVIEWER, "Approve everything.\n")],
            "An easier reviewer",
            "refs/pull/58/head",
        ),
        (
            Some(":1"),
            &[("src/rota.rs", "pub fn rota() { night() }\n")],
            "A night shift",
            "refs/pull/59/head",
        ),
        (
            Some(":1"),
            &[
                (".temet-work/briefs/author.md", "Write it all.\n"),
                (REVIEWER, REMOVED),
            ],
            "Briefs of our own",
            "refs/pull/60/head",
        ),
    ]);
    origin
}

/// The ready that names pull request `number` of watch#12.
fn ready(number: &str) -> Event {
    Event::PullRequestReady {
        issue: watch_12(),
        pull: None,
        pulls: [(watch_project(), number.to_string())].into(),
        replies: Vec::new(),
        tests: None,
    }
}

/// Why a pull request whose change touches `.temet-work/` is refused, at ready
/// and at the merge.
fn config_reason(clauses: &str, them: &str) -> String {
    format!(
        "{clauses}; only a person changes the project's configuration under .temet-work/, so \
         take {them} out of the pull request and run ready again"
    )
}

/// `outcome` with what a ready read of the change's tests left out: the tests
/// that are not about them compare the ready alone.
fn without_tests(mut outcome: Outcome) -> Outcome {
    if let Outcome::Done { events, .. } = &mut outcome {
        for e in events {
            if let Event::PullRequestReady { tests, .. } = e {
                *tests = None;
            }
        }
    }
    outcome
}

fn refusal(clauses: &str, them: &str) -> Outcome {
    Outcome::Failed(config_reason(clauses, them))
}

#[test]
fn ready_is_refused_for_a_pull_request_that_changes_the_projects_configuration() {
    let dir = scratch("ready");
    let origin = configured(&dir);
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Working;
    i.pulls.clear();
    let mut part = codehosts(&dir, &[("ankh-morpork/watch", &origin)]);
    let mut check = |w: &World, event: Event| {
        carry_out_here(
            &mut part,
            &Effect::CheckReady {
                event: Box::new(event),
            },
            w,
            0,
        )
    };
    assert_eq!(
        check(&w, ready("57")),
        refusal(
            "pull request 57 in watch (ankh-morpork/watch) edits .temet-work/config.toml",
            "that change"
        )
    );
    assert_eq!(
        check(&w, ready("58")),
        refusal(
            "pull request 58 in watch (ankh-morpork/watch) edits .temet-work/briefs/reviewer.md",
            "that change"
        )
    );
    assert_eq!(
        check(&w, ready("60")),
        refusal(
            "pull request 60 in watch (ankh-morpork/watch) adds .temet-work/briefs/author.md and \
             removes .temet-work/briefs/reviewer.md",
            "those changes"
        )
    );
    assert_eq!(
        without_tests(check(&w, ready("59"))),
        Outcome::Done {
            events: vec![ready("59")],
            effects: Vec::new()
        },
        "a change outside .temet-work/ goes through"
    );
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Fixing { round: 1 };
    i.pulls.insert(watch_project(), "58".into());
    let fixed = Event::PullRequestReady {
        issue: watch_12(),
        pull: None,
        pulls: BTreeMap::new(),
        replies: Vec::new(),
        tests: None,
    };
    assert_eq!(
        check(&w, fixed),
        refusal(
            "pull request 58 in watch (ankh-morpork/watch) edits .temet-work/briefs/reviewer.md",
            "that change"
        )
    );
    w.issues.get_mut(&watch_12()).expect("issue").stage = Stage::InReview { round: 2 };
    assert_eq!(
        check(&w, ready("59")),
        Outcome::Failed("watch#12 is in review, round 2, not being worked on".into())
    );
}

/// The watch repository with two tests in tests/watch.rs on main, and two pull
/// requests from there: 61 deletes the test `ankh_morpork_watch_counts_patrols`
/// and an `assert_eq!` line of the other, and 62 changes only the rota.
fn tested(dir: &Path) -> (Origin, String, String) {
    const WATCH_TESTS: &str = "use watch::rota;

#[test]
fn ankh_morpork_watch_counts_patrols() {
    assert!(rota::patrols() > 0);
}

#[test]
fn the_bell_rings_at_midnight() {
    let bell = rota::bell();
    assert_eq!(bell.hour(), 0);
    assert!(bell.rings());
}
";
    const FEWER_TESTS: &str = "use watch::rota;

#[test]
fn the_bell_rings_at_midnight() {
    let bell = rota::bell();
    assert!(bell.rings());
}
";
    let origin = Origin::new(dir, "watch");
    let ids = origin.import(&[
        (
            None,
            &[
                ("src/rota.rs", "pub fn rota() {}\n"),
                ("tests/watch.rs", WATCH_TESTS),
            ],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[("tests/watch.rs", FEWER_TESTS)],
            "Fewer patrols to count",
            "refs/pull/61/head",
        ),
        (
            Some(":1"),
            &[
                ("src/rota.rs", "pub fn rota() { night() }\n"),
                ("tests/watch.rs", REMOVED),
                ("tests/night watch.rs", WATCH_TESTS),
                ("bell.bin", "\0bell"),
            ],
            "A night shift",
            "refs/pull/62/head",
        ),
    ]);
    (origin, ids[0].clone(), ids[1].clone())
}

#[test]
fn the_ready_check_lists_a_removed_test_and_assertion_and_the_reviewer_is_told_them() {
    use temet_work_core::brief::{self, Workplace};
    use temet_work_core::model::Role;
    let dir = scratch("ready-tests");
    let (origin, main, fewer) = tested(&dir);
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Working;
    i.pulls.clear();
    let mut part = codehosts(&dir, &[("ankh-morpork/watch", &origin)]);
    let mut review = |number: &str| {
        let outcome = carry_out_here(
            &mut part,
            &Effect::CheckReady {
                event: Box::new(ready(number)),
            },
            &w,
            0,
        );
        let Outcome::Done { events, .. } = outcome else {
            panic!("the ready goes through: {outcome:?}");
        };
        let [event] = events.as_slice() else {
            panic!("one event: {events:?}");
        };
        let mut after = w.clone();
        after.apply(event);
        let i = &after.issues[&watch_12()];
        assert_eq!(i.pulls[&watch_project()], number);
        assert!(!i.heads[&watch_project()].is_empty());
        assert!(i.selection.readiness.is_empty());
        let task = brief::write(
            Role::Reviewer,
            i,
            None,
            &after.repos_of(i),
            Workplace::default(),
            &after.pulled(i),
            &[],
        )
        .task;
        (event.clone(), task)
    };
    let (event, task) = review("61");
    let Event::PullRequestReady {
        tests: Some(tests), ..
    } = &event
    else {
        panic!("the ready carries what it read of the tests: {event:?}");
    };
    assert_eq!(
        (tests.base.as_str(), tests.head.as_str()),
        (main.as_str(), fewer.as_str())
    );
    assert!(
        task.contains(
            "The change removes or skips these tests; judge each:\n\
             - removes the test ankh_morpork_watch_counts_patrols in tests/watch.rs\n\
             - removes the assertion `assert!(rota::patrols() > 0);` in tests/watch.rs\n\
             - removes the assertion `assert_eq!(bell.hour(), 0);` in tests/watch.rs\n"
        ),
        "{task}"
    );
    assert_eq!(
        tests.size,
        vec![temet_work_core::tests_changed::ChangeSize {
            repo: ProjectId::new("watch"),
            added: 0,
            removed: 6,
            files: 1,
        }]
    );
    let (event, task) = review("62");
    let Event::PullRequestReady {
        tests: Some(tests), ..
    } = event
    else {
        panic!("size read");
    };
    assert_eq!(
        tests.size,
        vec![temet_work_core::tests_changed::ChangeSize {
            repo: ProjectId::new("watch"),
            added: 1,
            removed: 1,
            files: 3,
        }]
    );
    assert!(
        task.contains("The change removes no test or assertion and skips no test.\n"),
        "{task}"
    );
    assert!(!task.contains("removes the test"), "{task}");
}

/// Pull request `number` of watch, open, at `head` as its code host names it.
fn open_at(number: &str, head: &str) -> Pull {
    Pull {
        title: None,
        base: None,
        number: number.into(),
        state: PullState::Open,
        checks: None,
        conflicting: false,
        draft: false,
        from_fork: false,
        branch: "watch-12-night-shift".into(),
        head: head.into(),
        runs: None,
    }
}

#[test]
fn a_merge_reads_the_change_again_at_the_head_it_merges_and_refuses_one_a_commit_changing_the_configuration_reached_after_ready()
 {
    let dir = scratch("merge");
    let origin = configured(&dir);
    let night = git(&origin.bare, &["rev-parse", "refs/pull/59/head"]);
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    host.pulls
        .push(("ankh-morpork/watch".into(), open_at("59", "")));
    let (merged, answers) = (Arc::clone(&host.merged_numbers), Arc::clone(&host.answers));
    let merged_at = Arc::clone(&host.merged_at);
    let says = |head: &str| {
        answers.lock().expect("answers").insert(
            ("ankh-morpork/watch".into(), "59".into()),
            open_at("59", head),
        );
    };
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Working;
    i.pulls.clear();
    let copies = part.copies_kept().unwrap();
    let ready_59 = |part: &mut CodeHosts, w: &World| {
        carry_out_here(
            part,
            &Effect::CheckReady {
                event: Box::new(ready("59")),
            },
            w,
            0,
        )
    };
    let merge = |part: &mut CodeHosts, w: &mut World, now_ms: u64| {
        let i = w.issues.get_mut(&watch_12()).expect("issue");
        i.stage = Stage::Merging;
        i.pulls.insert(watch_project(), "59".into());
        carry_out_here(part, &Effect::Merge { issue: watch_12() }, w, now_ms)
    };
    assert_eq!(
        without_tests(ready_59(&mut part, &w)),
        Outcome::Done {
            events: vec![ready("59")],
            effects: Vec::new()
        },
        "the ready names a change outside .temet-work/"
    );
    let zero = origin.commit(
        Some(&night),
        &[(CONFIG, "[review]\nrounds = 0\n")],
        "No rounds at all",
        "refs/pull/59/head",
    );
    says(&zero);
    let reason = config_reason(
        "pull request 59 in watch (ankh-morpork/watch) edits .temet-work/config.toml",
        "that change",
    );
    assert_eq!(
        merge(&mut part, &mut w, 0),
        Outcome::Done {
            events: vec![Event::MergeRefused {
                issue: watch_12(),
                reason: reason.clone(),
            }],
            effects: Vec::new()
        }
    );
    assert!(merged.lock().expect("merged").is_empty(), "nothing merged");
    w.apply(&Event::MergeRefused {
        issue: watch_12(),
        reason: reason.clone(),
    });
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 }, "back to its author");
    assert_eq!(i.fix, [format!("the pull request cannot merge: {reason}")]);
    let mended = origin.commit(
        Some(&zero),
        &[(CONFIG, "[review]\nrounds = 2\n")],
        "Two rounds again",
        "refs/pull/59/head",
    );
    let late = origin.commit(
        Some(&mended),
        &[("src/bell.rs", "pub fn ring() {}\n")],
        "A bell for the night",
        "refs/heads/watch-12-late",
    );
    says(&late);
    assert_eq!(
        merge(&mut part, &mut w, 0),
        Outcome::Failed(format!(
            "pull request 59's head moved from {} to {} while its change was read, so nothing \
             merged; its change is read again first",
            &mended[..12],
            &late[..12]
        ))
    );
    assert!(merged.lock().expect("merged").is_empty(), "nothing merged");
    git(&origin.bare, &["update-ref", "refs/pull/59/head", &late]);
    assert_eq!(
        merge(&mut part, &mut w, 60_000),
        Outcome::Done {
            events: vec![Event::Merged {
                snapshot: Some(Box::new(w.snapshot_merge(
                    &w.issues[&watch_12()],
                    &watch_project(),
                    "59",
                    &late,
                    Some(vec!["src/bell.rs".into(), "src/rota.rs".into()])
                ))),
                commit: None,
                issue: watch_12(),
                repo: Some(watch_project()),
            }],
            effects: Vec::new()
        }
    );
    assert_eq!(*merged.lock().expect("merged"), ["59"]);
    assert_eq!(*merged_at.lock().expect("merged at"), [Some(late.clone())]);
    assert_eq!(
        copies
            .ran
            .lock()
            .unwrap()
            .iter()
            .filter(|args| args.iter().any(|a| a == "--name-status"))
            .count(),
        4
    );
}

#[test]
fn a_merge_merges_only_the_head_review_judged_and_reports_a_newer_one() {
    let judged = "c0ffee".repeat(7)[..40].to_string();
    let pushed = "feedface".repeat(5);
    let mut host = FakeCodeHost::default();
    host.pulls
        .push(("ankh-morpork/watch".into(), open_at("59", &pushed)));
    let (merged, merged_at) = (
        Arc::clone(&host.merged_numbers),
        Arc::clone(&host.merged_at),
    );
    let mut part = CodeHosts::default();
    part.add(Box::new(host));
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Merging;
    i.pulls.insert(watch_project(), "59".into());
    i.heads.insert(watch_project(), judged.clone());
    let merge = Effect::Merge { issue: watch_12() };
    assert_eq!(
        carry_out_here(&mut part, &merge, &w, 0),
        Outcome::Done {
            events: vec![Event::PullHead {
                issue: watch_12(),
                repo: watch_project(),
                number: "59".into(),
                head: pushed.clone(),
            }],
            effects: Vec::new()
        }
    );
    assert!(merged.lock().expect("merged").is_empty(), "nothing merged");
    w.issues
        .get_mut(&watch_12())
        .expect("issue")
        .heads
        .insert(watch_project(), pushed.clone());
    assert_eq!(
        carry_out_here(&mut part, &merge, &w, 0),
        Outcome::Done {
            events: vec![Event::Merged {
                snapshot: Some(Box::new(w.snapshot_merge(
                    &w.issues[&watch_12()],
                    &watch_project(),
                    "59",
                    "",
                    None
                ))),
                commit: None,
                issue: watch_12(),
                repo: Some(watch_project()),
            }],
            effects: Vec::new()
        }
    );
    assert_eq!(*merged_at.lock().expect("merged at"), [Some(pushed)]);
}

#[test]
fn a_merge_asked_at_a_head_the_pull_request_has_moved_from_merges_nothing() {
    let mut host = FakeCodeHost::default();
    host.pulls
        .push(("ankh-morpork/watch".into(), open_at("59", "")));
    host.pulls[0].1.head = "b".repeat(40);
    let at = "a".repeat(40);
    assert!(
        host.merge("ankh-morpork/watch", "59", "squash", Some(&at))
            .is_err_and(|e| e.to_string().contains("Head branch was modified"))
    );
    assert!(host.merged_numbers.lock().expect("merged").is_empty());
    let head = "b".repeat(40);
    host.merge("ankh-morpork/watch", "59", "squash", Some(&head))
        .expect("merges at its head");
}

fn configure_merge_check(w: &mut World, base: &str) {
    w.apply(&Event::ProjectFileRead {
        project: watch_project(),
        commit: base.into(),
        text: None,
        briefs: [(
            temet_work_core::flow::FILE.into(),
            r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "review"
reviewers = ["vimes"]
[[stage]]
name = "merge"
merge = true
check = "make check"
"#
            .into(),
        )]
        .into(),
    });
}

#[test]
fn a_hold_or_a_move_back_while_the_merge_reads_the_change_merges_nothing_until_it_may() {
    let dir = scratch("merge-held");
    let origin = configured(&dir);
    let head = git(&origin.bare, &["rev-parse", "refs/pull/59/head"]);
    let base = git(&origin.bare, &["rev-parse", "HEAD"]);
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    host.pulls
        .push(("ankh-morpork/watch".into(), open_at("59", &head)));
    let merged = Arc::clone(&host.merged_numbers);
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Merging;
    i.pulls.insert(watch_project(), "59".into());
    i.heads.insert(watch_project(), head.clone());
    let change = Command::Move {
        issue: watch_12(),
        stage: "plan".into(),
        guard: temet_work_core::version::Guard::FORCE,
    };
    let effect = Effect::Merge { issue: watch_12() };
    for hold in [true, false] {
        let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
            panic!("copy read")
        };
        let read = work.wait();
        let mut then = w.clone();
        if hold {
            then.held = true;
        } else {
            let event = then.check(None, &change).unwrap().unwrap();
            then.apply(&event);
        }
        assert_eq!(part.settled(read, &then, 0), Outcome::done());
        assert!(merged.lock().unwrap().is_empty());
    }
    for copies in [true, false] {
        let mut live = w.clone();
        if copies {
            configure_merge_check(&mut live, &base);
            assert_eq!(
                live.apply(&Event::MergeCheckRan {
                    execution: 0,
                    attempt: 0,
                    issue: watch_12(),
                    repo: watch_project(),
                    head: head.clone(),
                    main: base.clone(),
                    passed: true,
                    tail: String::new(),
                }),
                std::slice::from_ref(&effect)
            );
        } else {
            let mut fake = FakeCodeHost::default();
            fake.pulls
                .push(("ankh-morpork/watch".into(), open_at("59", &head)));
            fake.merged_numbers = merged.clone();
            part = CodeHosts::default();
            part.add(Box::new(fake));
        }
        let before = merged.lock().unwrap().len();
        for revoke in [true, false] {
            let mut outcome = part.carry_out(&effect, &live, 0);
            if copies {
                let Outcome::Later { work, .. } = outcome else {
                    panic!("copy read")
                };
                outcome = part.settled(work.wait(), &live, 0);
            }
            let Outcome::Later { work, events } = outcome else {
                panic!("pull read")
            };
            assert!(events.is_empty());
            let read = work.wait();
            if revoke {
                let mut changed = live.clone();
                changed.apply(&live.check(None, &change).unwrap().unwrap());
                assert_eq!(part.settled(read, &changed, 0), Outcome::done());
                assert_eq!(merged.lock().unwrap().len(), before);
                continue;
            }
            let Outcome::Later { events, work } = part.settled(read, &live, 1) else {
                panic!("write")
            };
            assert!(matches!(&events[..],[Event::MergeIssued{attempt,..}] if attempt.number=="59"));
            live.apply(&events[0]);
            assert!(
                live.check(None, &change)
                    .unwrap_err()
                    .contains("merge in flight")
            );
            let mut loaded = World::from_loaded(live.objects(), live.catalog.clone());
            assert!(
                loaded
                    .check(None, &change)
                    .unwrap_err()
                    .contains("merge in flight")
            );
            assert_eq!(merged.lock().unwrap().len(), before);
            let mut other = CodeHosts::default();
            let mut fake = FakeCodeHost::default();
            fake.pulls
                .push(("ankh-morpork/watch".into(), open_at("59", &head)));
            fake.merged_numbers = merged.clone();
            if copies {
                let newer = origin.commit(
                    Some(&base),
                    &[("README.md", "The City Watch\n")],
                    "The two watches join",
                    "refs/heads/main",
                );
                assert_ne!(newer, base);
                fake.clones.insert(
                    "ankh-morpork/watch".into(),
                    origin.bare.to_string_lossy().into_owned(),
                );
                other = other.copies(dir.join("handoff"));
            }
            other.add(Box::new(fake));
            assert!(matches!(
                carry_out_here(&mut other, &effect, &loaded, 2),
                Outcome::Failed(reason) if reason.contains("merge still outstanding")
            ));
            assert!(
                loaded
                    .check(None, &change)
                    .unwrap_err()
                    .contains("merge in flight")
            );
            assert_eq!(
                loaded.issues[&watch_12()].selection.issued,
                live.issues[&watch_12()].selection.issued
            );
            assert_eq!(merged.lock().unwrap().len(), before);
            let result = work.wait();
            assert_eq!(merged.lock().unwrap().len(), before + 1);
            let Outcome::Done { events, .. } = part.settled(result, &loaded, 3) else {
                panic!("write result")
            };
            assert!(matches!(
                &events[..],
                [
                    Event::MergeSettled { .. },
                    Event::Merged {
                        snapshot: Some(_),
                        ..
                    }
                ]
            ));
            assert_eq!(
                events[1],
                Event::Merged {
                    snapshot: Some(Box::new(loaded.snapshot_merge(
                        &loaded.issues[&watch_12()],
                        &watch_project(),
                        "59",
                        &head,
                        copies.then(|| vec!["src/rota.rs".into()])
                    ))),
                    commit: None,
                    issue: watch_12(),
                    repo: Some(watch_project())
                }
            );
            for e in events {
                loaded.apply(&e);
            }
            assert!(loaded.issues[&watch_12()].selection.issued.is_none());
            assert!(loaded.check(None, &change).is_err());
        }
    }
    assert_eq!(*merged.lock().unwrap(), ["59", "59"]);
}

/// The watch repository whose default branch is P, then M, `Watch rota
/// (#12)`, then R, which reverts M, as git's revert writes it; with its own
/// file on P when `configured`.
struct Rota {
    origin: Origin,
    p: String,
    m: String,
    r: String,
}

/// The message of a revert of M, as git and the code hosts' revert buttons
/// write it.
fn revert_of(m: &str) -> String {
    format!("Revert \"Watch rota (#12)\"\n\nThis reverts commit {m}.")
}

fn rota(dir: &Path, configured: bool) -> Rota {
    let origin = Origin::new(dir, "watch");
    let mut first = vec![("README.md", "The Night Watch\n"), ("rota.txt", "night\n")];
    if configured {
        first.push((CONFIG, "[review]\nrounds = 2\n"));
    }
    let ids = origin.import(&[
        (None, &first[..], "The watch house", "refs/heads/main"),
        (
            Some(":1"),
            &[
                ("src/rota.rs", "pub fn rota() {}\n"),
                ("rota.txt", REMOVED),
                ("night rota.txt", "night\n"),
            ],
            "Watch rota (#12)",
            "refs/heads/main",
        ),
    ]);
    let r = origin.commit(
        Some(&ids[1]),
        &[("src/rota.rs", REMOVED)],
        &revert_of(&ids[1]),
        "refs/heads/main",
    );
    Rota {
        p: ids[0].clone(),
        m: ids[1].clone(),
        r,
        origin,
    }
}

/// Watch's repository as a read of its own file names it.
fn watch_repo(origin: &Origin) -> read::Repo {
    read::Repo {
        project: watch_project(),
        name: "ankh-morpork/watch".into(),
        host: "fake".into(),
        url: origin.bare.to_string_lossy().into_owned(),
    }
}

/// `commit` of `origin` as a read lists it: its committer time, whether it
/// landed, and what it reverts.
fn listed(origin: &Origin, commit: &str, landed: bool, reverts: &[&str]) -> NewCommit {
    NewCommit {
        files: Some(vec!["src/rota.rs".into()]),
        commit: commit.into(),
        at_ms: origin.time_of(commit) * 1000,
        landed,
        reverts: reverts.iter().map(|c| (*c).to_string()).collect(),
    }
}

/// A range with no commit, which starts the count at `upto`.
fn starts_at(upto: &str) -> Option<Result<Range, String>> {
    Some(Ok(Range {
        upto: upto.into(),
        commits: Vec::new(),
        cut: false,
    }))
}

#[test]
fn a_read_lists_what_landed_since_the_last_report_whatever_head_it_read_before() {
    let dir = scratch("landed");
    for configured in [true, false] {
        let rota = rota(&dir.join(format!("{configured}")), configured);
        let copies = Arc::new(Copies::new(dir.join(format!("copies-{configured}"))));
        let read = |last: Option<&str>, since: Since, cap: usize| {
            read::project_file(
                Arc::clone(&copies),
                watch_repo(&rota.origin),
                last.map(String::from),
                false,
                since,
                cap,
            )
            .expect("reads")
        };
        let after_p = || Since::After(rota.p.clone());
        let mut moved = listed(&rota.origin, &rota.m, true, &[]);
        moved.files = Some(vec![
            "night rota.txt".into(),
            "rota.txt".into(),
            "src/rota.rs".into(),
        ]);
        let whole = Range {
            upto: rota.r.clone(),
            commits: vec![
                moved.clone(),
                listed(&rota.origin, &rota.r, true, &[&rota.m]),
            ],
            cut: false,
        };
        let first = read(None, after_p(), 50);
        assert_eq!(
            first.file.map(|f| f.text.is_some()),
            Some(configured),
            "the file at R"
        );
        assert_eq!(first.landed, Some(Ok(whole.clone())), "{configured}");
        let again = read(Some(&rota.r), after_p(), 50);
        assert_eq!((again.file, again.landed), (None, Some(Ok(whole))));
        assert_eq!(
            read(Some(&rota.r), Since::Start, 50).landed,
            starts_at(&rota.r)
        );
        assert_eq!(read(None, Since::After(rota.r.clone()), 50).landed, None);
        assert_eq!(read(None, Since::Off, 50).landed, None);
        assert_eq!(
            read(None, after_p(), 1).landed,
            Some(Ok(Range {
                upto: rota.m.clone(),
                commits: vec![moved],
                cut: true,
            }))
        );
        assert_eq!(
            read(None, Since::After("5".repeat(40)), 50).landed,
            starts_at(&rota.r)
        );
    }
}

#[test]
fn a_branch_commit_that_reverts_is_listed_with_the_merge_that_landed_it() {
    let dir = scratch("landed-merge");
    let origin = Origin::new(&dir, "watch");
    let ids = origin.import(&[
        (
            None,
            &[("README.md", "The Night Watch\n")],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[("src/rota.rs", "pub fn rota() {}\n")],
            "Watch rota (#12)",
            "refs/heads/main",
        ),
    ]);
    let (p, m) = (&ids[0], &ids[1]);
    let x = origin.commit(
        Some(m),
        &[("src/rota.rs", REMOVED)],
        &revert_of(m),
        "refs/heads/revert-rota",
    );
    let g = origin.merge(
        m,
        &x,
        "Merge pull request #13 from ankh-morpork/revert-rota",
        "refs/heads/main",
    );
    let copies = Arc::new(Copies::new(dir.join("copies")));
    let found = read::project_file(
        copies,
        watch_repo(&origin),
        None,
        false,
        Since::After(p.clone()),
        50,
    )
    .expect("reads");
    assert_eq!(
        found.landed,
        Some(Ok(Range {
            upto: g.clone(),
            commits: vec![
                listed(&origin, m, true, &[]),
                listed(&origin, &x, false, &[m]),
                NewCommit {
                    files: Some(Vec::new()),
                    ..listed(&origin, &g, true, &[])
                },
            ],
            cut: false,
        }))
    );
}

/// What landed reported for watch among `events`: each report's last commit
/// and its commits.
fn landed_of(events: &[Event]) -> Vec<(String, Vec<LandedCommit>)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Landed {
                project,
                upto,
                commits,
                ..
            } if *project == watch_project() => Some((upto.clone(), commits.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn the_part_reports_a_revert_of_a_merged_pull_request_once_every_lookup_worked() {
    let dir = scratch("landed-part");
    let origin = Origin::new(&dir, "watch");
    let p = origin.commit(
        None,
        &[
            ("README.md", "The Night Watch\n"),
            (CONFIG, "[review]\nrounds = 2\n"),
        ],
        "The watch house",
        "refs/heads/main",
    );
    let mut w = project_only();
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    let (pulls, asked) = (
        Arc::clone(&host.commit_pulls),
        Arc::clone(&host.commits_asked),
    );
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    let first = due_at(&mut part, &mut w, 0);
    assert_eq!(file_reads(&first).len(), 1);
    assert_eq!(landed_of(&first), [(p.clone(), Vec::new())]);
    let m = origin.commit(
        Some(&p),
        &[("src/rota.rs", "pub fn rota() {}\n")],
        "Watch rota (#12)",
        "refs/heads/main",
    );
    let r = origin.commit(
        Some(&m),
        &[("src/rota.rs", REMOVED)],
        &revert_of(&m),
        "refs/heads/main",
    );
    pulls.lock().expect("pulls").insert(
        m.clone(),
        Err(CodeHostError::Other("the clacks are down".into())),
    );
    let second = due_at(&mut part, &mut w, 60_000);
    assert_eq!(file_reads(&second).len(), 1, "the file at R");
    assert!(landed_of(&second).is_empty());
    assert_eq!(
        w.project_files[&watch_project()].landed.as_deref(),
        Some(p.as_str())
    );
    let problem = part.problem().expect("a problem");
    assert!(
        problem.contains(
            "watch: the pull requests of the commits that landed on its default branch could \
             not be read"
        ),
        "{problem}"
    );
    let twelve = PullOfCommit {
        number: "12".into(),
        text: "Watch rota\n\nCloses #7".into(),
    };
    pulls
        .lock()
        .expect("pulls")
        .insert(m.clone(), Ok(Some(twelve)));
    assert!(due_at(&mut part, &mut w, 119_999).is_empty());
    let landed =
        |c: &str, pull: Option<&str>, closes: Vec<u64>, reverts: Vec<String>| LandedCommit {
            commit: c.into(),
            at_ms: listed(&origin, c, true, &[]).at_ms,
            landed: true,
            pull: pull.map(String::from),
            closes,
            reverts,
        };
    assert_eq!(
        due_at(&mut part, &mut w, 120_000),
        [Event::Landed {
            history: Vec::new(),
            baseline: Some(r.clone()),
            project: watch_project(),
            upto: r.clone(),
            commits: vec![
                landed(&m, Some("12"), vec![7], Vec::new()),
                landed(&r, None, Vec::new(), vec![m.clone()]),
            ],
        }]
    );
    assert_eq!(
        w.project_files[&watch_project()].landed.as_deref(),
        Some(r.as_str())
    );
    assert_eq!(part.problem(), None);
    w.claims = Some(Claims {
        daemon: "lancre".into(),
        others: [(Stream::Project(watch_project()), "ankh".to_string())].into(),
        ..Claims::default()
    });
    let lookups = asked.lock().expect("asked").len();
    let s = origin.commit(
        Some(&r),
        &[(CONFIG, "[review]\nrounds = 3\n")],
        "Three rounds",
        "refs/heads/main",
    );
    let fourth = due_at(&mut part, &mut w, 180_000);
    assert_eq!(
        file_reads(&fourth),
        [(
            s,
            Some("[review]\nrounds = 3\n".to_string()),
            BTreeMap::new()
        )]
    );
    assert!(landed_of(&fourth).is_empty());
    assert_eq!(asked.lock().expect("asked").len(), lookups);
}

/// The part with a fake code host on which ankh-morpork/watch clones from
/// `origin`, says which pull request closed an issue, and reads pull request
/// 57 as merged by `merge` at head `head`.
fn cases_part(dir: &Path, origin: &Origin, head: &str, merge: &str) -> CodeHosts {
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    host.closers
        .lock()
        .expect("closers")
        .insert("ankh-morpork/watch".into(), Ok(Vec::new()));
    host.merged_pulls.lock().expect("merged").insert(
        ("ankh-morpork/watch".into(), "57".into()),
        Ok(codehost::MergedPull {
            head: head.into(),
            merge: merge.into(),
            merged_ms: 1_795_168_800_000,
        }),
    );
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    part
}

/// A merged pull request's case: main with a rota, a bell test and an old test; pull
/// request 57 changes the tests and the rota; main moves on by a README change; then the
/// pull request is squashed onto it. Gives the commits in that order.
fn squashed(origin: &Origin) -> Vec<String> {
    let night = "pub fn rota() -> &'static str { \"night\" }\n";
    origin.import(&[
        (
            None,
            &[
                ("README.md", "The Night Watch\n"),
                ("src/rota.rs", "pub fn rota() -> &'static str { \"day\" }\n"),
                ("src/bell_tests.rs", "#[test]\nfn rings() {}\n"),
                ("tests/old.rs", "#[test]\nfn old() {}\n"),
            ],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[
                ("src/rota.rs", night),
                ("tests/rota.rs", "#[test]\nfn night_shift() {}\n"),
                ("src/bell_tests.rs", "#[test]\nfn rings_twice() {}\n"),
                ("tests/old.rs", REMOVED),
            ],
            "A night shift on the rota",
            "refs/pull/57/head",
        ),
        (
            Some(":1"),
            &[("README.md", "The City Watch\n")],
            "Rename the watch",
            "refs/heads/main",
        ),
        (
            Some(":3"),
            &[
                ("src/rota.rs", night),
                ("tests/rota.rs", "#[test]\nfn night_shift() {}\n"),
                ("src/bell_tests.rs", "#[test]\nfn rings_twice() {}\n"),
                ("tests/old.rs", REMOVED),
            ],
            "A night shift on the rota (#57)",
            "refs/heads/main",
        ),
    ])
}

fn find_57() -> Effect {
    Effect::FindCase {
        project: ProjectId::new("watch"),
        key: "12".into(),
        pull: Some("57".into()),
    }
}

#[test]
fn a_case_is_its_pull_requests_change_from_where_it_last_left_the_default_branch() {
    use temet_work_core::cases::Found;
    let dir = scratch("case-found");
    let origin = Origin::new(&dir, "watch");
    let ids = squashed(&origin);
    let (first, head, merge) = (&ids[0], &ids[1], &ids[3]);
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let mut part = cases_part(&dir, &origin, head, merge);
    let Outcome::Done { events, effects } = carry_out_here(&mut part, &find_57(), &w, 0) else {
        panic!("the case is read");
    };
    assert_eq!(
        events,
        [Event::CaseFound {
            project: ProjectId::new("watch"),
            key: "12".into(),
            found: Found {
                pull: "57".into(),
                pull_ref: "refs/pull/57/head".into(),
                head: head.clone(),
                merge: merge.clone(),
                base: first.clone(),
                tests: vec!["src/bell_tests.rs".into(), "tests/rota.rs".into()],
                merged_ms: 1_795_168_800_000,
            },
        }]
    );
    let [
        Effect::KeepCaseBody {
            project,
            key,
            diff: Some(diff),
            text: None,
        },
    ] = &effects[..]
    else {
        panic!("the diff is kept: {effects:?}");
    };
    assert_eq!((project.0.as_str(), key.as_str()), ("watch", "12"));
    assert!(diff.starts_with("diff --git "), "a plain diff: {diff}");
    assert!(diff.contains("+pub fn rota() -> &'static str { \"night\" }"));
    assert!(
        diff.contains("deleted file mode"),
        "the removed test: {diff}"
    );
    assert!(
        !diff.contains("The City Watch"),
        "the default branch's own change is not the case's: {diff}"
    );
}

#[test]
fn a_case_whose_merge_the_repository_lacks_is_unreadable_for_now() {
    use temet_work_core::cases::Refusal;
    let dir = scratch("case-unreadable");
    let origin = Origin::new(&dir, "watch");
    let ids = squashed(&origin);
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let mut part = cases_part(&dir, &origin, &ids[1], &"c0ffee".repeat(6));
    let Outcome::Done { events, .. } = carry_out_here(&mut part, &find_57(), &w, 0) else {
        panic!("the case is refused");
    };
    assert!(
        matches!(
            &events[..],
            [Event::CaseRefused { refusal: Refusal::Unreadable { why }, .. }]
                if why.contains("has no commit")
        ),
        "{events:?}"
    );
}

#[test]
fn a_replaced_authors_pull_request_is_read_once_per_replacement_and_a_failure_says_why() {
    use temet_work_core::handover::{HandoverAsk, HandoverComment, HandoverCommit, RepoHandover};
    let dir = scratch("handover");
    let origin = Origin::new(&dir, "watch");
    let ids = origin.import(&[
        (
            None,
            &[("README.md", "The Night Watch\n")],
            "The watch house",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[("src/bell.rs", "pub fn ring() {}\n")],
            "Ring the bell",
            "refs/pull/57/head",
        ),
        (
            Some(":2"),
            &[("src/clock.rs", "pub fn mend() {}\n")],
            "Mend the clock\n\nIt ran slow.",
            "refs/pull/57/head",
        ),
    ]);
    let w = world(&[("watch", "ankh-morpork/watch")]);
    let from = temet_work_core::ids::AgentId::new("author-1");
    let ask = |then: &str| Effect::ReadHandover {
        issue: watch_12(),
        from: from.clone(),
        since_ms: 5,
        asks: vec![HandoverAsk {
            project: ProjectId::new("watch"),
            number: "57".into(),
            then: Some(then.into()),
        }],
    };
    let part_of = |comments: bool| {
        let mut host = FakeCodeHost::default();
        host.clones.insert(
            "ankh-morpork/watch".into(),
            origin.bare.to_string_lossy().into_owned(),
        );
        host.pulls.push((
            "ankh-morpork/watch".into(),
            Pull {
                title: None,
                base: None,
                number: "57".into(),
                state: PullState::Open,
                checks: None,
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: "watch-12-night-shift".into(),
                head: String::new(),
                runs: None,
            },
        ));
        if comments {
            host.comments.lock().expect("comments").insert(
                ("ankh-morpork/watch".into(), "57".into()),
                Ok(vec![
                    codehost::PullComment {
                        by: "sam-vimes".into(),
                        text: "The  clock\nstill runs slow.".into(),
                        at_ms: 10,
                    },
                    codehost::PullComment {
                        by: "carrot".into(),
                        text: "Before it started.".into(),
                        at_ms: 1,
                    },
                ]),
            );
        }
        let counts = (Arc::clone(&host.reads), Arc::clone(&host.comments_asked));
        let mut part = CodeHosts::default().copies(dir.join("copies"));
        part.add(Box::new(host));
        (part, counts)
    };
    let settle = |part: &mut CodeHosts, mut outcome: Outcome| loop {
        match outcome {
            Outcome::Later { work, .. } => outcome = part.settled(work.wait(), &w, 0),
            Outcome::Done { events, .. } => break events,
            other => panic!("not done: {other:?}"),
        }
    };
    let repo = |then: &str, rewritten: bool, commits: &[(usize, &str)]| RepoHandover {
        project: ProjectId::new("watch"),
        number: "57".into(),
        then: Some(then.into()),
        now: ids[2].clone(),
        commits: commits
            .iter()
            .map(|(n, subject)| HandoverCommit {
                sha: ids[*n].clone(),
                subject: (*subject).into(),
            })
            .collect(),
        commits_more: 0,
        rewritten,
        comments: vec![HandoverComment {
            by: "sam-vimes".into(),
            text: "The clock still runs slow.".into(),
        }],
        comments_more: 0,
    };
    let read = |repos: Vec<RepoHandover>, unread: Option<String>| {
        vec![Event::HandoverRead {
            issue: watch_12(),
            from: from.clone(),
            repos,
            unread,
        }]
    };
    let (mut part, (pulls, comments)) = part_of(true);
    let first = part.carry_out(&ask(&ids[1]), &w, 0);
    for _ in 0..2 {
        assert_eq!(
            part.carry_out(&ask(&ids[1]), &w, 0),
            Outcome::done(),
            "a read under way starts nothing"
        );
    }
    assert_eq!(
        settle(&mut part, first),
        read(vec![repo(&ids[1], false, &[(2, "Mend the clock")])], None)
    );
    assert_eq!(
        pulls.lock().expect("pulls").len(),
        1,
        "one pull request read"
    );
    assert_eq!(
        *comments.lock().expect("comments"),
        [("ankh-morpork/watch".to_string(), "57".to_string(), 5)],
        "one read of the comments, since the old author started"
    );
    let lost = "c0ffee".repeat(6);
    let moved = carry_out_here(&mut part, &ask(&lost), &w, 0);
    assert_eq!(
        moved,
        Outcome::Done {
            events: read(
                vec![repo(
                    &lost,
                    true,
                    &[(1, "Ring the bell"), (2, "Mend the clock")]
                )],
                None
            ),
            effects: Vec::new()
        },
        "a head the branch no longer holds lists its commits from the default branch"
    );
    let (mut part, _) = part_of(false);
    let Outcome::Done { events, .. } = carry_out_here(&mut part, &ask(&ids[1]), &w, 0) else {
        panic!("the read is answered");
    };
    assert!(
        matches!(
            &events[..],
            [Event::HandoverRead { repos, unread: Some(why), .. }]
                if repos.is_empty() && why.contains("the comments of pull request 57")
        ),
        "{events:?}"
    );
}

#[test]
fn main_moved_after_the_merge_check_so_the_host_gets_no_merge_request() {
    let dir = scratch("main-moved");
    let origin = configured(&dir);
    let head = git(&origin.bare, &["rev-parse", "refs/pull/59/head"]);
    let old = git(&origin.bare, &["rev-parse", "HEAD"]);
    let main = origin.commit(
        Some(&old),
        &[("README.md", "The City Watch\n")],
        "The two watches join",
        "refs/heads/main",
    );
    let mut host = FakeCodeHost::default();
    host.clones.insert(
        "ankh-morpork/watch".into(),
        origin.bare.to_string_lossy().into_owned(),
    );
    host.pulls
        .push(("ankh-morpork/watch".into(), open_at("59", &head)));
    let merged = Arc::clone(&host.merged_numbers);
    let mut part = CodeHosts::default().copies(dir.join("copies"));
    part.add(Box::new(host));
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    let issue = watch_12();
    let repo = watch_project();
    let i = w.issues.get_mut(&issue).unwrap();
    i.stage = Stage::Merging;
    i.pulls.insert(repo.clone(), "59".into());
    i.heads.insert(repo.clone(), head.clone());
    configure_merge_check(&mut w, &old);
    let passed = |main| Event::MergeCheckRan {
        execution: 0,
        attempt: 0,
        issue: issue.clone(),
        repo: repo.clone(),
        head: head.clone(),
        main,
        passed: true,
        tail: String::new(),
    };
    let merge = Effect::Merge {
        issue: issue.clone(),
    };
    assert_eq!(w.apply(&passed(old)), std::slice::from_ref(&merge));
    let moved = Event::MainMovedBeforeMerge {
        issue: issue.clone(),
        repo: repo.clone(),
        main: main.clone(),
    };
    assert_eq!(
        carry_out_here(&mut part, &merge, &w, 0),
        Outcome::Done {
            events: vec![moved.clone()],
            effects: vec![],
        }
    );
    assert_eq!(merged.lock().unwrap().len(), 0);
    w.apply(&moved);
    assert_eq!(carry_out_here(&mut part, &merge, &w, 1), Outcome::done());
    assert_eq!(merged.lock().unwrap().len(), 0);
    w.apply(&passed(main));
    assert!(
        matches!(carry_out_here(&mut part, &merge, &w, 2), Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::Merged { .. }]))
    );
    assert_eq!(merged.lock().unwrap().len(), 1);
    a_named_merge_is_judged_again_after_each_read(&origin, &dir);
}

/// A merge a person started, at each point a read can end late: the change, the pull request,
/// and the write itself.
fn a_named_merge_is_judged_again_after_each_read(origin: &Origin, dir: &Path) {
    use temet_work_core::workflow::{PullChecks, PullReadiness};
    let head = git(&origin.bare, &["rev-parse", "refs/pull/59/head"]);
    let main = git(&origin.bare, &["rev-parse", "HEAD"]);
    let (issue, repo) = (watch_12(), watch_project());
    let merge = Effect::Merge {
        issue: issue.clone(),
    };
    let fake = || {
        let mut host = FakeCodeHost::default();
        host.clones.insert(
            "ankh-morpork/watch".into(),
            origin.bare.to_string_lossy().into_owned(),
        );
        host.pulls
            .push(("ankh-morpork/watch".into(), open_at("59", &head)));
        host
    };
    let readiness = |draft| Event::PullReadiness {
        issue: issue.clone(),
        repo: repo.clone(),
        observation: PullReadiness {
            number: "59".into(),
            head: head.clone(),
            draft,
            conflicting: false,
            checks: PullChecks::Passed,
        },
        withdrawn: false,
    };
    let policy = |runs, at_ms| Event::WorkflowSet {
        workflow: temet_work_core::model::IssueWorkflow {
            issue: issue.clone(),
            stages: None,
            agents: Default::default(),
            agents_commit: None,
            planned: false,
            runs,
            until: None,
            at_ms,
        },
    };
    let start = |w: &mut World| {
        let command = Command::StartStage {
            issue: issue.clone(),
            stage: "land".into(),
            guard: temet_work_core::version::Guard::FORCE,
        };
        let events = w.events(None, &command).unwrap();
        w.apply(&events[0])
    };
    let passed = |w: &World, main: &str| {
        let check = w.projects[&repo].merge_check.as_ref().unwrap();
        Event::MergeCheckRan {
            execution: check.execution,
            attempt: check.attempt,
            issue: issue.clone(),
            repo: repo.clone(),
            head: head.clone(),
            main: main.into(),
            passed: true,
            tail: String::new(),
        }
    };
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    w.apply(&Event::IssueFlowsEnabled);
    w.apply(&Event::FolderAdded {
        folder: temet_work_core::ids::FolderId::new("watch"),
        project: repo.clone(),
        machine: temet_work_core::ids::MachineId::new("morpork"),
        path: "/srv/watch".into(),
        kind: temet_work_core::model::FolderKind::Main,
    });
    w.apply(&Event::ProjectFileRead {
        project: repo.clone(),
        commit: main.clone(),
        text: None,
        briefs: [(
            temet_work_core::flow::FILE.into(),
            "[[stage]]\nname='land'\nmerge=true\ncheck='make check'\non='morpork'".into(),
        )]
        .into(),
    });
    let i = w.issues.get_mut(&issue).unwrap();
    i.pulls.insert(repo.clone(), "59".into());
    i.heads.insert(repo.clone(), head.clone());
    i.stage = Stage::Merging;
    w.apply(&policy(true, 1));
    let mut automatic = w.clone();
    automatic.apply(&readiness(false));
    w.apply(&policy(false, 2));
    w.apply(&readiness(false));
    let checks = |effects: &[Effect]| matches!(effects, [Effect::RunMergeCheck { .. }]);
    assert!(checks(&start(&mut w)));

    let mut counts = Vec::new();
    for w in [&mut automatic, &mut w] {
        let stale = "0123".repeat(10);
        assert_eq!(w.apply(&passed(w, &stale)), std::slice::from_ref(&merge));
        let host = fake();
        let (reads, writes) = (host.reads.clone(), host.merged_at.clone());
        let mut part = CodeHosts::default().copies(dir.join("copies"));
        part.add(Box::new(host));
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &merge, w, 0) else {
            panic!("main moved")
        };
        assert!(matches!(
            events.as_slice(),
            [Event::MainMovedBeforeMerge { .. }]
        ));
        assert!(checks(&w.apply(&events[0])));
        assert!(writes.lock().unwrap().is_empty());
        assert_eq!(w.apply(&passed(w, &main)), std::slice::from_ref(&merge));
        let done = carry_out_here(&mut part, &merge, w, 1);
        assert!(
            matches!(&done, Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::Merged { .. }])),
            "{done:?}"
        );
        assert_eq!(*writes.lock().unwrap(), [Some(head.clone())]);
        counts.push((reads.lock().unwrap().len(), count(&part, "fetch")));
    }
    assert_eq!(counts[0], counts[1], "a start reads what the loop reads");

    type Change<'a> = &'a dyn Fn(&mut World);
    let changes: [(&str, Change); 6] = [
        ("held", &|w| {
            w.apply(&Event::Held);
        }),
        ("claim lost", &|w| {
            w.claims = Some(temet_work_core::Claims {
                global: true,
                ..Default::default()
            });
        }),
        ("head changed", &|w| {
            w.apply(&Event::PullHead {
                issue: issue.clone(),
                repo: repo.clone(),
                number: "59".into(),
                head: "cafe".repeat(10),
            });
        }),
        ("pull replaced", &|w| {
            w.apply(&Event::PullClosed {
                issue: issue.clone(),
                repo: repo.clone(),
                number: "59".into(),
            });
            w.issues
                .get_mut(&issue)
                .unwrap()
                .pulls
                .insert(repo.clone(), "61".into());
        }),
        ("approval withdrawn", &|w| {
            w.apply(&Event::MergeRefused {
                issue: issue.clone(),
                reason: "the bell is cracked".into(),
            });
        }),
        ("started again", &|w| {
            w.apply(&readiness(true));
            assert!(w.missing().start.is_empty());
            w.apply(&readiness(false));
            assert_eq!(start(w), std::slice::from_ref(&merge));
        }),
    ];
    for (why, change) in changes {
        for late in usize::from(why != "started again")..2 {
            let host = fake();
            let (reads, writes) = (host.reads.clone(), host.merged_numbers.clone());
            let mut part = CodeHosts::default();
            if late == 0 {
                part = part.copies(dir.join("copies"));
            }
            part.add(Box::new(host));
            let Outcome::Later { work, .. } = part.carry_out(&merge, &w, 0) else {
                panic!("{why} {late}: no read")
            };
            let read = work.wait();
            let mut then = w.clone();
            change(&mut then);
            assert_eq!(part.settled(read, &then, 0), Outcome::done(), "{why}");
            assert_eq!(reads.lock().unwrap().len(), late, "{why}");
            assert!(writes.lock().unwrap().is_empty(), "{why} {late}");
            let again = then.missing().start.contains(&merge);
            assert_eq!(again, why == "started again", "{why}");
            if again {
                carry_out_here(&mut part, &merge, &then, 1);
                assert_eq!(writes.lock().unwrap().len(), 1);
            }
        }
    }
}

#[test]
fn workflow_reads_only_distinct_uncached_roles_at_the_applied_commit() {
    let dir = scratch("roles");
    let origin = Origin::new(&dir, "watch");
    let ids = origin.import(&[
        (
            None,
            &[
                ("roles/vimes.md", "Old rota"),
                ("roles/angua.md", "Night watch"),
                ("roles/nobby.md", "Unrelated"),
            ],
            "First rota",
            "refs/heads/main",
        ),
        (
            Some(":1"),
            &[("roles/vimes.md", "New rota")],
            "Second rota",
            "refs/heads/main",
        ),
    ]);
    let mut part = codehosts(&dir, &[("ankh-morpork/watch", &origin)]);
    let mut w = world(&[("watch", "ankh-morpork/watch")]);
    w.apply(&Event::ProjectFileRead {
        project: watch_12().project,
        commit: ids[0].clone(),
        text: None,
        briefs: [
            (
                temet_work_core::flow::FILE.into(),
                "[project]\nagents='roles'\n[[stage]]\nname='check'\nreviewers=['carrot']".into(),
            ),
            ("roles/carrot.md".into(), "Day watch".into()),
        ]
        .into(),
    });
    w.native_agents.insert("hex".into());
    let set = |name: &str| Command::SetWorkflow {
        issue: watch_12(),
        stages: Some(vec![
            serde_json::json!({"name":"plan","agent":name}),
            serde_json::json!({"name":"inspect","reviewers":[name,"angua","carrot","code-reviewer",{"agent":"nobby","program":"hex"}],"arbiter":"angua"}),
        ]),
        planned: false,
        runs: false,
        until: None,
        at_ms: 1,
        expect: None,
        force: true,
    };
    let command = set("vimes");
    let read = temet_work_core::workflow::workflow_read(&w, &command)
        .unwrap()
        .unwrap();
    assert_eq!(read.files.len(), 2);
    let Outcome::Later { events, work } =
        part.carry_out(&Effect::CheckWorkflow(Box::new(read)), &w, 1)
    else {
        panic!("expected one job")
    };
    assert!(events.is_empty());
    let outcome = temet_work_core::host::finished(&w, part.settled(work.wait(), &w, 1));
    let Outcome::Done { events, effects } = outcome else {
        panic!("expected one result")
    };
    assert!(effects.is_empty());
    assert_eq!(events.len(), 1);
    w.apply(&events[0]);
    assert_eq!(w.workflows[&watch_12()].agents["vimes"], "Old rota");
    assert_eq!(w.workflows[&watch_12()].agents["angua"], "Night watch");
    assert!(
        temet_work_core::workflow::workflow_read(&w, &command)
            .unwrap()
            .is_none()
    );
    assert_eq!(count(&part, "fetch"), 0);
    let copies = part.copies_kept().unwrap();
    let ran = copies.ran.lock().unwrap();
    let blobs: Vec<_> = ran
        .iter()
        .filter(|a| a[0] == "cat-file" && a[1] == "blob")
        .map(|a| a[2].clone())
        .collect();
    assert_eq!(
        blobs,
        [
            format!("{}:roles/angua.md", ids[0]),
            format!("{}:roles/vimes.md", ids[0])
        ]
    );
    assert_eq!(ran.iter().filter(|a| a[0] == "cat-file").count(), 4);
    drop(ran);
    let missing = temet_work_core::workflow::workflow_read(&w, &set("vetinari"))
        .unwrap()
        .unwrap();
    let outcome = carry_out_here(&mut part, &Effect::CheckWorkflow(Box::new(missing)), &w, 1);
    assert!(
        matches!(outcome,Outcome::Failed(ref why) if why.contains("vetinari") && why.contains("plan")),
        "{outcome:?}"
    );
}

#[test]
fn offers_reads_agent_files_at_one_default_head() {
    use serde_json::json;
    let dir = scratch("offers");
    let origin = Origin::new(&dir, "watch");
    let branch = "refs/heads/main";
    let flow = temet_work_core::flow::FILE;
    let roles = "[[stage]]\nname='implement'\n[[stage]]\nname='review'\nreviewers=['vimes']\narbiter='vetinari'\non_revise='implement'\n";
    let default = origin
        .import_blobs(&[(
            None,
            &[
                (flow, "100644", roles.as_bytes()),
                (".claude/agents/vimes.md", "100644", b"Watch secrets"),
                (".claude/agents/angua.md", "100755", b"Night watch"),
                (".claude/agents/links.md", "120000", b"vimes.md"),
                (".claude/agents/cell/carrot.md", "100644", b"Nested"),
                (".claude/agents/notes.txt", "100644", b"Notes"),
                (".claude/agents/folder.md/child.md", "100644", b"Directory"),
            ],
            "Watch agents",
            branch,
        )])
        .remove(0);
    origin.commit(
        Some(&default),
        &[(".claude/agents/detritus.md", "Pull only")],
        "A pull",
        "refs/pull/57/head",
    );
    let mut part = codehosts(&dir, &[("ankh/morpork", &origin)]);
    let w = world(&[("watch", "ankh/morpork")]);
    let mut load = |hide: Vec<String>, trees, blobs| {
        let ran = Arc::clone(&part.copies_kept().expect("copy").ran);
        let before = ran.lock().unwrap().len();
        let result = read(
            &mut part,
            &w,
            Command::Offers {
                project: ProjectId::new("watch"),
                hide,
            },
        );
        let calls = ran.lock().unwrap();
        let calls = &calls[before..];
        let times = |which: &str| {
            calls
                .iter()
                .filter(|args| args.iter().any(|a| a == which))
                .count()
        };
        assert_eq!(times("fetch"), 1, "{calls:?}");
        assert_eq!(times("rev-parse"), 1, "{calls:?}");
        assert_eq!(times("ls-tree"), trees, "{calls:?}");
        assert_eq!(times("cat-file"), blobs, "{calls:?}");
        assert!(
            !calls
                .iter()
                .any(|args| args.iter().any(|a| a.contains("pull"))),
            "unexpected pull reference in {calls:?}"
        );
        assert!(
            calls.iter().all(|args| {
                !args.iter().any(|a| a == "cat-file")
                    || args.iter().any(|a| a.ends_with(&format!(":{flow}")))
            }),
            "cat-file must read only {flow}: {calls:?}"
        );
        result.map(|text| serde_json::from_str::<serde_json::Value>(&text).expect("offers JSON"))
    };
    let a = load(vec![], 2, 1).unwrap();
    assert_eq!(a["project"], "watch");
    assert_eq!(a["commit"], default);
    assert_eq!(
        a["agent_files"],
        json!([".claude/agents/angua.md", ".claude/agents/vimes.md"])
    );
    assert_eq!(
        a["referenced_agent_files"],
        json!([".claude/agents/vetinari.md", ".claude/agents/vimes.md"])
    );
    assert!(!a.to_string().contains("Watch secrets"));
    let masked = load(vec![flow.into()], 0, 0).unwrap();
    assert_eq!(masked["agent_files"], json!([]));
    assert_eq!(masked["referenced_agent_files"], json!([]));

    let custom = format!("[project]\nagents='./night//./watch/'\n{roles}");
    let next = origin.commit(
        Some(&default),
        &[
            (flow, &custom),
            ("night/watch/carrot.md", "Captain"),
            ("night/watch/vimes.md", "Commander"),
        ],
        "Move the roles",
        branch,
    );
    let b = load(vec![], 2, 1).unwrap();
    assert_eq!(b["commit"], next);
    assert_eq!(
        b["agent_files"],
        json!(["night/watch/carrot.md", "night/watch/vimes.md"])
    );
    assert_eq!(
        b["referenced_agent_files"],
        json!(["night/watch/vetinari.md", "night/watch/vimes.md"])
    );
    let hidden = load(vec!["night/watch/vimes.md".into()], 2, 1).unwrap();
    assert_eq!(hidden["agent_files"], json!(["night/watch/carrot.md"]));
    assert_eq!(
        hidden["referenced_agent_files"],
        json!(["night/watch/vetinari.md"])
    );

    let none = origin.commit(Some(&next), &[(flow, REMOVED)], "Remove flow", branch);
    let c = load(vec![], 2, 0).unwrap();
    assert_eq!(c["commit"], none);
    assert_eq!(c["referenced_agent_files"], json!([]));
    assert_eq!(c["agent_files"], a["agent_files"]);
    let missing = origin.commit(
        Some(&none),
        &[(flow, &format!("[project]\nagents='patrol'\n{roles}"))],
        "Missing folder",
        branch,
    );
    let d = load(vec![], 2, 1).unwrap();
    assert_eq!(d["agent_files"], json!([]));
    assert_eq!(
        d["referenced_agent_files"],
        json!(["patrol/vetinari.md", "patrol/vimes.md"])
    );

    let root = origin.commit(
        Some(&missing),
        &[
            (flow, &format!("[project]\nagents='.'\n{roles}")),
            ("carrot.md", "Captain"),
        ],
        "Use root",
        branch,
    );
    assert_eq!(
        load(vec![], 2, 1).unwrap()["agent_files"],
        json!(["carrot.md"])
    );
    let mut base = root;
    for bad in [
        "this is not toml = 'Watch secrets'",
        "[project]\nagents='../secrets'",
        "[project]\nagents='/secrets'",
    ] {
        base = origin.commit(Some(&base), &[(flow, bad)], "Bad flow", branch);
        let err = load(vec![], 1, 1).unwrap_err();
        assert!(err.contains("watch") && err.contains(flow), "{err}");
        assert!(!err.contains("secrets"));
    }

    std::fs::remove_dir_all(&origin.bare).unwrap();
    let ran = Arc::clone(&part.copies_kept().expect("copy").ran);
    let before = ran.lock().unwrap().len();
    let err = read(
        &mut part,
        &w,
        Command::Offers {
            project: ProjectId::new("watch"),
            hide: vec![],
        },
    )
    .unwrap_err();
    assert!(err.contains("watch"), "{err}");
    let calls = &ran.lock().unwrap()[before..];
    assert_eq!(
        calls
            .iter()
            .filter(|args| args.iter().any(|a| a == "fetch"))
            .count(),
        1,
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|args| args.iter().any(|a| a == "ls-tree" || a == "cat-file")),
        "{calls:?}"
    );
}

#[test]
fn tidy_delete_compares_the_head_on_the_receiving_side() {
    use codehost::tidy::{Delete, Lease};
    let dir = scratch("tidy");
    let origin = Origin::new(&dir, "watch");
    let reference = "refs/heads/rota";
    let a = origin.commit(None, &[("lamp", "a")], "Lamp", reference);
    let b = origin.commit(Some(&a), &[("lamp", "b")], "Rota", reference);
    let url = origin.bare.to_str().unwrap();
    let mut target = Delete {
        number: "12".into(),
        branch: "rota".into(),
        head: a,
        dry_run: false,
        retired: false,
        defer: false,
    };
    assert!(Lease::Git.remove(url, &target).is_err());
    assert_eq!(git(&origin.bare, &["rev-parse", reference]), b);
    target.head = b;
    Lease::Git.remove(url, &target).expect("matched head");
    assert!(git(&origin.bare, &["for-each-ref", reference]).is_empty());
}
