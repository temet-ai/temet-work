//! `temet-work add` and `temet-work new` on fixture repositories, against a fake code
//! host: a Rust project with Cargo.lock and a GitHub workflow, a Python one with
//! uv.lock and a workflow, and one with neither.

mod each;
#[path = "common/git_history.rs"]
mod git_history;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use temet_work::onboard::{self, Added, Ask, Host};
use temet_work_core::files::{self, AddAnswers, Question};
use temet_work_core::model::Step;

/// A test's own folder, removed when the test ends, on tmpfs (`/dev/shm`) where the
/// machine has it.
struct Folder(PathBuf);

impl std::ops::Deref for Folder {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl AsRef<Path> for Folder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(name: &str) -> Folder {
    let shm = Path::new("/dev/shm");
    let dir = if shm.is_dir() {
        shm.join(format!("temet-work-onboard-{}-{name}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("onboard")
            .join(name)
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("folder");
    Folder(dir)
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What a clone address of the fake host is: `https://github.com/<name>.git`.
fn address(name: &str) -> String {
    format!("https://github.com/{name}.git")
}

/// A repository `ankh-morpork/<repo>` whose default branch, main, holds `files`, as a
/// bare origin and the person's checkout of it, whose code host address its git
/// config sends to the bare one.
fn fixture(dir: &Path, repo: &str, files: &[(&str, &str)]) -> PathBuf {
    let bare = dir.join(format!("{repo}.git"));
    let mut files = files.to_vec();
    files.push(("README.md", "# Rota\n"));
    let mut stream = String::new();
    git_history::commit(&mut stream, 1, "refs/heads/main", None, "Start", &files);
    git_history::bare(&bare, &stream);
    let checkout = dir.join(repo);
    git(
        dir,
        &[
            "clone",
            "--quiet",
            bare.to_str().unwrap(),
            checkout.to_str().unwrap(),
        ],
    );
    let config = checkout.join(".git/config");
    let text = std::fs::read_to_string(&config).unwrap().replace(
        &format!("url = {}", bare.display()),
        &format!("url = {}", address(&format!("ankh-morpork/{repo}"))),
    );
    std::fs::write(
        &config,
        format!(
            "{text}[user]\n\tname = Sam Vimes\n\temail = vimes@example.com\n\
             [url \"{}\"]\n\tinsteadOf = {}\n",
            bare.display(),
            address(&format!("ankh-morpork/{repo}"))
        ),
    )
    .unwrap();
    checkout
}

/// A code host that opens pull requests and makes repositories in folders.
#[derive(Default)]
struct Fake {
    dir: PathBuf,
    opened: RefCell<Vec<(String, String)>>,
    created: RefCell<Vec<String>>,
}

impl Host for Fake {
    fn create(&self, repo: &str, public: bool) -> Result<String, String> {
        let bare = self
            .dir
            .join(format!("{}.git", repo.replace([':', '/'], "-")));
        git(
            &self.dir,
            &[
                "init",
                "--quiet",
                "--bare",
                "-b",
                "main",
                bare.to_str().unwrap(),
            ],
        );
        let kind = if public { "public" } else { "private" };
        self.created.borrow_mut().push(format!("{repo} {kind}"));
        Ok(bare.to_string_lossy().into_owned())
    }
    fn address(&self, repo: &str) -> String {
        self.dir
            .join(format!(
                "{}.git",
                repo.split_once('/').map_or(repo, |(_, r)| r)
            ))
            .to_string_lossy()
            .into_owned()
    }
    fn open_pull(&self, repo: &str, branch: &str, _: &str, _: &str) -> Result<String, String> {
        self.opened.borrow_mut().push((repo.into(), branch.into()));
        Ok(format!(
            "https://github.com/{}/pull/1",
            repo.trim_start_matches("github:")
        ))
    }
}

/// The machine file before: one agent and a group that takes `watch`'s issues.
const MACHINE: &str = r#"[[project]]
id = "watch"
repo = "github:ankh-morpork/watch"
path = "/srv/vimes/watch"
authors = 1

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[group]]
id = "night"
projects = ["watch"]  # the projects it takes issues from
does = ["refine", "author", "review", "arbitrate"]
agent = "deep"
"#;

fn answers(source: &Path, rest: &[&str]) -> AddAnswers {
    let mut args = vec![source.to_string_lossy().into_owned()];
    args.extend(rest.iter().map(|s| (*s).to_string()));
    onboard::answers(&args).expect("flags").0
}

fn add(dir: &Path, a: AddAnswers, host: &Fake, print: bool) -> Result<Added, String> {
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    onboard::add(a, &machine, MACHINE, host, None, print)
}

/// One `rota` repository with Cargo.lock and a workflow serves add from its checkout,
/// then add given its address and a path to clone into.
fn a_rust_project_with_ci_gets_ci_and_no_setup_and_a_pull_request_adds_its_file_and_given_a_repository_add_clones_it_where_the_answer_says()
 {
    let dir = folder("rust");
    let rota = fixture(
        &dir,
        "rota",
        &[
            ("Cargo.lock", "# lock\n"),
            (".github/workflows/ci.yml", "on: push\n"),
        ],
    );
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let added = add(
        &dir,
        answers(&rota, &["--authors", "2", "--group", "night"]),
        &host,
        false,
    )
    .expect("added");
    let file = added.project_file.clone().expect("proposed");
    let read = files::parse_project(&file).expect("reads");
    assert!(
        read.settings.contains(&(
            None,
            "ci".into(),
            temet_work_core::settings::Value::Flag(true)
        )),
        "{file}"
    );
    assert!(
        !read.settings.iter().any(|(_, k, _)| k == "setup"),
        "{file}"
    );
    assert_eq!(
        *host.opened.borrow(),
        [(
            "github:ankh-morpork/rota".to_string(),
            onboard::BRANCH.to_string()
        )]
    );
    let bare = dir.join("rota.git");
    let shown = Command::new("git")
        .arg("-C")
        .arg(&bare)
        .args([
            "show",
            &format!("{}:.temet-work/config.toml", onboard::BRANCH),
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&shown.stdout), file);
    assert!(!rota.join(".temet-work").exists());
    let machine = std::fs::read_to_string(dir.join("config.toml")).unwrap();
    assert_eq!(machine, added.machine_file);
    let config = temet_work::config::Config::parse(&machine).expect("reads");
    let p = config
        .projects
        .iter()
        .find(|p| p.id == "rota")
        .expect("listed");
    assert_eq!(p.path, rota.to_string_lossy());
    assert!(config.groups[0].projects.contains(&"rota".to_string()));

    let cloner = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let into = dir.join("elsewhere").join("rota");
    let a = onboard::answers(&[
        "github:ankh-morpork/rota".into(),
        "--path".into(),
        into.to_string_lossy().into_owned(),
        "--authors".into(),
        "1".into(),
        "--group".into(),
        "night".into(),
    ])
    .unwrap()
    .0;
    let cloned = add(&dir, a, &cloner, false).expect("added from the address");
    assert!(into.join("Cargo.lock").is_file());
    assert!(
        cloned
            .said
            .iter()
            .any(|s| s.starts_with("cloned github:ankh-morpork/rota"))
    );
}

/// One `ledger` repository with uv.lock and a workflow serves `add --print` from its
/// checkout, `add --print` from its address alone, and the window's add project.
fn a_python_project_with_uv_lock_gets_uv_sync_as_its_setup_print_reads_a_repository_with_no_checkout_here_and_the_windows_add_project_writes_what_add_writes()
 {
    let dir = folder("python");
    let ledger = fixture(
        &dir,
        "ledger",
        &[
            ("uv.lock", "version = 1\n"),
            (".github/workflows/test.yaml", "on: push\n"),
        ],
    );
    let says = onboard::read_folder(&ledger).expect("reads");
    assert_eq!(
        (
            says.repo.as_str(),
            says.ci,
            says.setup.as_deref(),
            says.lock_file.as_deref()
        ),
        (
            "github:ankh-morpork/ledger",
            true,
            Some("uv sync"),
            Some("uv.lock")
        )
    );
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let added = add(
        &dir,
        answers(&ledger, &["--authors", "main", "--group", "night"]),
        &host,
        true,
    )
    .expect("printed");
    let file = added.project_file.expect("proposed");
    assert!(file.contains("setup = \"uv sync\"  # "), "{file}");
    assert!(added.machine_file.contains("authors = \"main\"  # "));
    assert!(host.opened.borrow().is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.join("config.toml")).unwrap(),
        MACHINE
    );

    let into = dir.join("elsewhere").join("ledger");
    let a = onboard::answers(&[
        "github:ankh-morpork/ledger".into(),
        "--path".into(),
        into.to_string_lossy().into_owned(),
        "--authors".into(),
        "1".into(),
        "--group".into(),
        "night".into(),
    ])
    .unwrap()
    .0;
    let added = add(&dir, a, &host, true).expect("printed from the address");
    let file = added.project_file.expect("proposed");
    assert!(file.contains("ci = true  # "), "{file}");
    assert!(file.contains("setup = \"uv sync\"  # "), "{file}");
    assert!(!into.exists(), "nothing is cloned where the person works");
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".temet-work-read")
        })
        .collect();
    assert!(left.is_empty(), "the shallow copy is removed");
    assert!(host.opened.borrow().is_empty());

    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    temet_work::config::set_machine_file(machine.clone());
    let a = answers(&ledger, &["--authors", "3", "--group", "night"]);
    let printed = onboard::add(a.clone(), &machine, MACHINE, &host, None, true).expect("printed");
    assert!(onboard::printed(&printed, true).contains(&printed.machine_file));
    let said = onboard::answer(
        &temet_work_core::Command::AddProject {
            answers: a,
            print: false,
        },
        &host,
    )
    .expect("added");
    assert!(said.contains("added project ledger"), "{said}");
    assert_eq!(
        std::fs::read_to_string(&machine).unwrap(),
        printed.machine_file
    );
    assert_eq!(host.opened.borrow().len(), 1, "one pull request");
    let shown = Command::new("git")
        .arg("-C")
        .arg(dir.join("ledger.git"))
        .args([
            "show",
            &format!("{}:.temet-work/config.toml", onboard::BRANCH),
        ])
        .output()
        .unwrap();
    assert_eq!(
        Some(String::from_utf8_lossy(&shown.stdout).into_owned()),
        printed.project_file,
        "its pull request adds the file add printed"
    );
}

fn a_project_with_neither_gets_no_ci_and_no_setup() {
    let dir = folder("neither");
    let clocks = fixture(&dir, "clocks", &[("notes.txt", "tick\n")]);
    let says = onboard::read_folder(&clocks).expect("reads");
    assert!(!says.ci && says.setup.is_none() && !says.has_file);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let added = add(
        &dir,
        answers(&clocks, &["--authors", "1", "--group", "night"]),
        &host,
        true,
    )
    .expect("added");
    let file = added.project_file.expect("proposed");
    assert!(file.contains("ci = false  # "), "{file}");
    assert!(file.contains("# setup = "), "setup is left out: {file}");
    let read = files::parse_project(&file).expect("reads");
    assert!(read.settings.iter().all(|(_, k, _)| k != "setup"), "{file}");
    for (lock, setup) in [
        ("poetry.lock", Some("poetry install")),
        ("pnpm-lock.yaml", Some("pnpm install --frozen-lockfile")),
        ("package-lock.json", Some("npm ci")),
        ("yarn.lock", Some("yarn install --frozen-lockfile")),
        ("Cargo.lock", None),
    ] {
        assert_eq!(
            onboard::setup_of(&[lock.to_string()]).0.as_deref(),
            setup,
            "{lock}"
        );
    }
    assert!(onboard::says("gitlab:guild/clocks", &[".gitlab-ci.yml".into()]).ci);
}

/// Answers each question from a list, recording the questions asked.
struct Scripted {
    answers: Vec<&'static str>,
    asked: Vec<(&'static str, &'static str)>,
}

impl Ask for Scripted {
    fn ask(&mut self, q: &Question, _: Option<&str>) -> Result<String, String> {
        self.asked.push((q.flag, q.help()));
        Ok(self.answers.remove(0).to_string())
    }
}

fn a_repository_whose_default_branch_has_its_file_gets_no_pull_request() {
    let dir = folder("has-file");
    let rota = fixture(
        &dir,
        "rota",
        &[(".temet-work/config.toml", "[checks]\nci = true\n")],
    );
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let added = add(
        &dir,
        answers(&rota, &["--authors", "1", "--group", "night"]),
        &host,
        false,
    )
    .expect("added");
    assert_eq!(added.project_file, None);
    assert!(host.opened.borrow().is_empty());
}

fn new_creates_the_repository_with_its_file_as_the_first_commit() {
    let dir = folder("new");
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let path = dir.join("bells");
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    let a = onboard::answers(&[
        "github:ankh-morpork/bells".into(),
        "--path".into(),
        path.to_string_lossy().into_owned(),
        "--authors".into(),
        "2".into(),
        "--group".into(),
        "night".into(),
    ])
    .unwrap()
    .0;
    let added = onboard::new(a, &machine, MACHINE, &host, None, false).expect("made");
    assert_eq!(
        *host.created.borrow(),
        ["github:ankh-morpork/bells private"]
    );
    let log = Command::new("git")
        .arg("-C")
        .arg(&path)
        .args(["log", "--format=%s", "--name-only"])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&log.stdout);
    assert_eq!(
        log.trim(),
        "Add temet-work's project file\n\n.temet-work/config.toml"
    );
    let written = std::fs::read_to_string(&machine).unwrap();
    assert_eq!(written, added.machine_file);
    assert!(written.contains("repo = \"github:ankh-morpork/bells\"  # "));
}

/// One `lilac` repository with no lock file and no workflow serves the refused new agent,
/// `--no-group`, and `--no-group` refused beside a group flag.
fn a_new_agent_the_build_would_refuse_is_refused_before_anything_is_written_and_no_group_writes_no_group_or_is_refused_beside_a_group_flag()
 {
    let dir = folder("no-effort");
    let rota = fixture(&dir, "lilac", &[]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let flags = [
        "--authors",
        "1",
        "--group",
        "guards",
        "--does",
        "refine",
        "--agent",
        "wide",
        "--runtime",
        "claude",
        "--model",
        "sonnet",
    ];
    let high = add(&dir, answers(&rota, &flags), &host, true).expect("the effort has a default");
    assert!(
        high.machine_file.contains("effort = \"high\""),
        "{}",
        high.machine_file
    );
    let flags = [&flags[..], &["--effort", "minimal"]].concat();
    let why = add(&dir, answers(&rota, &flags), &host, false).expect_err("not claude's");
    assert!(
        why.contains("agent wide: minimal is not an effort claude takes"),
        "{why}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("config.toml")).unwrap(),
        MACHINE
    );
    assert!(host.opened.borrow().is_empty());
    let gemini = [
        "--authors",
        "1",
        "--group",
        "guards",
        "--does",
        "refine",
        "--agent",
        "wide",
        "--runtime",
        "gemini",
        "--model",
        "gemini-2.5-pro",
    ];
    let added = add(&dir, answers(&rota, &gemini), &host, true).expect("printed");
    let wide = added
        .machine_file
        .split("[[agent]]")
        .find(|a| a.contains("id = \"wide\""))
        .expect("the new agent");
    assert!(wide.contains("runtime = \"gemini\""), "{wide}");
    assert!(!wide.contains("effort = "), "{wide}");

    let watch = rota;
    let added = add(
        &dir,
        answers(&watch, &["--authors", "1", "--no-group", "--print"]),
        &host,
        true,
    )
    .expect("added with no terminal and no group flag");
    assert!(
        added.machine_file.contains("id = \"lilac\""),
        "{}",
        added.machine_file
    );
    assert_eq!(
        added.machine_file.matches("[[group]]").count(),
        MACHINE.matches("[[group]]").count(),
        "no group written"
    );
    assert!(
        added.machine_file.contains("projects = [\"watch\"]"),
        "the existing group's projects are unchanged"
    );
    assert_eq!(
        added.machine_file.matches("[[agent]]").count(),
        MACHINE.matches("[[agent]]").count()
    );
    let config = temet_work::config::Config::parse(&added.machine_file).expect("reads");
    assert!(
        config
            .groups
            .iter()
            .all(|g| !g.projects.contains(&"lilac".to_string()))
    );

    let why = add(
        &dir,
        answers(
            &watch,
            &[
                "--authors",
                "1",
                "--no-group",
                "--group",
                "night",
                "--model",
                "opus",
            ],
        ),
        &host,
        true,
    )
    .expect_err("refused");
    assert_eq!(
        why,
        "--no-group adds a project no group takes, so --group, --model cannot go with it: \
         leave them out, or leave --no-group out"
    );

    let on: AddAnswers =
        serde_json::from_str(r#"{"source":"github:ankh-morpork/watch","no_group":true}"#).unwrap();
    assert!(
        on.no_group,
        "no_group is a field of the daemon's add answers"
    );
    let off: AddAnswers =
        serde_json::from_str(r#"{"source":"github:ankh-morpork/watch"}"#).unwrap();
    assert!(!off.no_group, "no_group is false when left out");
}

/// One `rota` checkout serves add with no answer given: from a folder inside it and from a
/// worktree of it, then again once it is enrolled.
fn add_enrolls_a_folder_with_no_question_in_a_group_of_its_own_that_begins_paused_and_once_only() {
    let dir = folder("enroll");
    let rota = fixture(&dir, "rota", &[("docs/shifts.md", "Night\n")]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let tree = dir.join("rota-tree");
    git(
        &rota,
        &["worktree", "add", "--quiet", tree.to_str().unwrap()],
    );
    let real = rota.canonicalize().expect("a checkout");
    let mut written = Vec::new();
    for from in [rota.join("docs"), tree] {
        let added = add(&dir, answers(&from, &[]), &host, true).expect("no question");
        let config = temet_work::config::Config::parse(&added.machine_file).expect("reads");
        let p = config.projects.iter().find(|p| p.id == "rota");
        let p = p.expect("listed");
        assert_eq!(Path::new(&p.path).canonicalize().unwrap(), real, "{from:?}");
        assert!(p.start_paused, "nothing starts before a person says so");
        let group = config.groups.iter().find(|g| g.id == "rota");
        let group = group.expect("a group of its own");
        assert_eq!(
            (&group.projects[..], group.agent.as_deref()),
            (&["rota".to_string()][..], Some("deep"))
        );
        assert!(group.milestones.is_empty(), "it takes every milestone");
        written.push(added.machine_file);
    }

    let bare = onboard::add(
        answers(&rota, &["--start"]),
        &dir.join("none.toml"),
        "",
        &SignedIn("gemini"),
        None,
        true,
    )
    .expect("no agent is listed");
    let config = temet_work::config::Config::parse(&bare.machine_file).expect("reads");
    assert!(!config.projects[0].start_paused);
    assert_eq!(config.agents[0].runtime, "gemini", "the one signed in");

    for (text, source) in [
        (written[0].replace("\"rota\"", "\"shifts\""), rota.clone()),
        (
            written[0].replace("github:ankh-morpork/rota", "github:ankh-morpork/old-rota"),
            rota.join("docs"),
        ),
    ] {
        let again = onboard::add(
            answers(&source, &[]),
            &dir.join("none.toml"),
            &text,
            &host,
            None,
            false,
        )
        .expect("said");
        assert!(
            again.said[0].contains("is enrolled already"),
            "{:?}",
            again.said
        );
        assert_eq!(again.machine_file, text);
        assert!(!dir.join("none.toml").exists(), "nothing is written");
    }
    assert!(host.opened.borrow().is_empty());
}

/// One folder at a time that lacks git, a commit, an origin or a pushed branch.
fn add_makes_a_private_repository_for_a_folder_that_has_none_only_when_told_to_and_never_with_a_secret()
 {
    let dir = folder("create");
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let machine = dir.join("config.toml");
    let outside = std::env::temp_dir().join(format!("tw-create-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    let place = Folder(outside);
    let bare = |name: &str, steps: &[&[&str]]| {
        let at = place.join(name);
        std::fs::create_dir_all(at.join("docs")).unwrap();
        std::fs::write(at.join("docs/shifts.md"), "Night\n").unwrap();
        std::fs::write(at.join("notes.txt"), "Count the spoons\n").unwrap();
        std::fs::write(at.join(".gitignore"), "notes.txt\n").unwrap();
        for step in steps {
            git(&at, step);
        }
        at
    };
    let enroll = |at: &Path, flags: &[&str], print: bool| {
        onboard::add(answers(at, flags), &machine, "", &host, None, print)
    };
    let who = [
        "-c",
        "user.name=Sam Vimes",
        "-c",
        "user.email=vimes@example.com",
    ];
    let start = [&who[..], &["commit", "--quiet", "-m", "Start"]].concat();
    let init: &[&str] = &["init", "--quiet", "--initial-branch", "main"];
    let all: &[&str] = &["add", "--all"];
    for (name, steps) in [
        ("no-git", vec![]),
        ("no-commit", vec![init]),
        ("no-origin", vec![init, all, &start[..]]),
    ] {
        let at = bare(name, &steps);
        let before = std::fs::read_dir(&at).unwrap().count();
        let why = enroll(&at, &[], false).expect_err(name);
        assert!(why.contains("--create OWNER/NAME"), "{name}: {why}");
        assert!(why.contains("pushes 2 files"), "{name}: {why}");
        let repo = format!("ankh-morpork/{name}");
        let plan = enroll(&at, &["--create", &repo], true).expect("says what it would do");
        assert!(onboard::printed(&plan, true).contains("private"), "{name}");
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), before, "{name}");
        assert!(
            host.created.borrow().is_empty(),
            "{name}: nothing is made yet"
        );

        std::fs::write(at.join("docs/id_ed25519"), "KEY=1\n").unwrap();
        if name != "no-origin" {
            let why = enroll(&at, &["--create", &repo], false).expect_err("a secret");
            assert!(why.contains("docs/id_ed25519"), "{why}");
            assert!(host.created.borrow().is_empty());
        }
        std::fs::remove_file(at.join("docs/id_ed25519")).unwrap();

        let made = enroll(&at, &["--create", &repo], false).expect(name);
        assert_eq!(made.id, name);
        assert_eq!(
            host.created.borrow_mut().split_off(0),
            [format!("github:{repo} private")]
        );
        let files = Command::new("git")
            .arg("-C")
            .arg(dir.join(format!("github-ankh-morpork-{name}.git")))
            .args(["ls-tree", "-r", "--name-only", "main"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&files.stdout),
            ".gitignore\ndocs/shifts.md\n",
            "{name}: what git ignores stays here"
        );
        std::fs::remove_file(&machine).unwrap();
    }

    let half = bare("half", &[init, all, &start[..]]);
    let origin = dir.join("half.git");
    git(
        &dir,
        &[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    let address = address("ankh-morpork/half");
    git(&half, &["remote", "add", "origin", &address]);
    let instead = format!("url.{}.insteadOf", origin.display());
    git(&half, &["config", &instead, &address]);
    let on = enroll(&half, &["--create", "ankh-morpork/half"], false).expect("it goes on");
    assert_eq!(on.said[0], "pushed its branch");
    assert!(host.created.borrow().is_empty(), "it is not made twice");
}

/// A machine where one runtime is signed in.
struct SignedIn(&'static str);

impl Host for SignedIn {
    fn create(&self, _: &str, _: bool) -> Result<String, String> {
        Err("no repository is made".into())
    }
    fn address(&self, repo: &str) -> String {
        repo.into()
    }
    fn open_pull(&self, _: &str, _: &str, _: &str, _: &str) -> Result<String, String> {
        Err("no pull request is opened".into())
    }
    fn signed_in(&self, runtime: &str) -> bool {
        runtime == self.0
    }
}

/// One `rota` repository with uv.lock serves the questions add asks at a terminal, add
/// given only the repository's address, and the daemon's read repo answer.
fn at_a_terminal_add_asks_in_order_with_each_keys_comment_given_a_repository_and_no_path_asks_for_the_checkout_and_the_daemons_read_repo_answer_carries_the_group_and_agent_ids()
 {
    let dir = folder("asked");
    let rota = fixture(&dir, "rota", &[("uv.lock", "")]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    let mut ask = Scripted {
        answers: vec![
            "3",
            "guards",
            "refine author",
            "wide",
            "opencode",
            "openrouter/google/gemini-2.5-pro",
            "high",
        ],
        asked: Vec::new(),
    };
    let added = onboard::add(
        answers(&rota, &[]),
        &machine,
        MACHINE,
        &host,
        Some(&mut ask),
        true,
    )
    .expect("asked");
    let flags: Vec<&str> = ask.asked.iter().map(|(f, _)| *f).collect();
    assert_eq!(
        flags,
        [
            "authors", "group", "does", "agent", "runtime", "model", "effort"
        ]
    );
    for (flag, help) in &ask.asked {
        let q = files::QUESTIONS.iter().find(|q| q.flag == *flag).unwrap();
        assert_eq!(*help, files::comment(q.file, q.table, q.key));
    }
    let config = temet_work::config::Config::parse(&added.machine_file).expect("reads");
    let g = config
        .groups
        .iter()
        .find(|g| g.id == "guards")
        .expect("new group");
    assert_eq!(g.does, [Step::Refine, Step::Author]);
    assert_eq!(
        config
            .agents
            .iter()
            .find(|a| a.id == "wide")
            .unwrap()
            .effort
            .as_deref(),
        Some("high")
    );

    let repo = || {
        onboard::answers(&[
            "github:ankh-morpork/rota".into(),
            "--authors".into(),
            "1".into(),
            "--group".into(),
            "night".into(),
        ])
        .unwrap()
        .0
    };
    let why = onboard::add(repo(), &machine, MACHINE, &host, None, true).expect_err("no path");
    assert!(why.contains("give the flag: --path"), "{why}");
    let mut ask = Scripted {
        answers: vec!["/home/vimes/src/rota"],
        asked: Vec::new(),
    };
    let added =
        onboard::add(repo(), &machine, MACHINE, &host, Some(&mut ask), true).expect("printed");
    assert_eq!(
        ask.asked,
        [(
            "path",
            files::comment(files::File::Machine, "project", "path")
        )]
    );
    assert!(
        added
            .machine_file
            .contains("path = \"/home/vimes/src/rota\"")
    );
    assert!(
        added
            .project_file
            .is_some_and(|f| f.contains("setup = \"uv sync\""))
    );

    let text = format!(
        "{MACHINE}\n[[agent]]\nid = \"steady\"\nruntime = \"claude\"\nmodel = \"sonnet\"\n\
         effort = \"medium\"\n\n[[group]]\nid = \"day\"\nprojects = [\"watch\"]\n\
         milestones = [\"Later\"]\ndoes = [\"investigate\"]\nagent = \"steady\"\n"
    );
    std::fs::write(&machine, &text).unwrap();
    temet_work::config::set_machine_file(machine);
    let said = onboard::answer(
        &temet_work_core::Command::ReadRepo {
            source: rota.to_string_lossy().into_owned(),
            path: None,
        },
        &Fake::default(),
    )
    .expect("read");
    let says: files::RepoSays = serde_json::from_str(&said).expect("json");
    assert_eq!(
        says.groups,
        ["night", "day"],
        "the window's Existing groups"
    );
    assert_eq!(
        says.agents,
        ["deep", "steady"],
        "the agents it asks nothing about"
    );
    assert_eq!(
        says.setup.as_deref(),
        Some("uv sync"),
        "and what the repository says"
    );
    let claude = says.offers.iter().find(|o| o.runtime == "claude");
    let claude = claude.expect("the build's runtimes");
    assert!(claude.models.iter().any(|m| m == "opus"), "{claude:?}");
    assert!(claude.efforts.iter().any(|e| e == "high"), "{claude:?}");
}

fn without_a_terminal_add_and_new_refuse_naming_the_flags_they_lack_and_new_asks_what_add_asks_in_order_at_a_terminal()
 {
    let dir = folder("new-asks");
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    let source = || AddAnswers {
        source: "github:ankh-morpork/bells".into(),
        ..AddAnswers::default()
    };
    let why = onboard::new(source(), &machine, MACHINE, &host, None, true).expect_err("asks");
    assert!(why.ends_with("so give the flag: --path"), "{why}");
    let path = dir.join("bells").to_string_lossy().into_owned();
    let path: &'static str = Box::leak(path.into_boxed_str());
    let mut ask = Scripted {
        answers: vec![
            path,
            "2",
            "bell-ringers",
            "refine author",
            "wide",
            "opencode",
            "openrouter/~google/gemini-pro-latest",
            "high",
        ],
        asked: Vec::new(),
    };
    let added =
        onboard::new(source(), &machine, MACHINE, &host, Some(&mut ask), true).expect("printed");
    let flags: Vec<&str> = ask.asked.iter().map(|(f, _)| *f).collect();
    assert_eq!(
        flags,
        [
            "path", "authors", "group", "does", "agent", "runtime", "model", "effort"
        ]
    );
    let order: Vec<&str> = files::QUESTIONS.iter().map(|q| q.flag).collect();
    assert_eq!(flags, order, "every question, in files::QUESTIONS order");
    for (flag, help) in &ask.asked {
        let q = files::QUESTIONS.iter().find(|q| q.flag == *flag).unwrap();
        assert_eq!(*help, files::comment(q.file, q.table, q.key));
    }
    assert!(added.machine_file.contains("id = \"bell-ringers\""));

    let rota = dir.join("rota");
    std::fs::create_dir_all(&rota).unwrap();
    git(&rota, &["init", "--quiet"]);
    std::fs::write(rota.join("README.md"), "# Rota\n").unwrap();
    let why = add(&dir, answers(&rota, &[]), &host, true).expect_err("no remote");
    assert!(
        why.contains("is not a git checkout with an origin"),
        "{why}"
    );
}

#[test]
fn project_files_follow_the_repository_contents() {
    each::cases!(
        a_rust_project_with_ci_gets_ci_and_no_setup_and_a_pull_request_adds_its_file_and_given_a_repository_add_clones_it_where_the_answer_says,
        a_python_project_with_uv_lock_gets_uv_sync_as_its_setup_print_reads_a_repository_with_no_checkout_here_and_the_windows_add_project_writes_what_add_writes,
        a_project_with_neither_gets_no_ci_and_no_setup,
        a_repository_whose_default_branch_has_its_file_gets_no_pull_request,
    );
}

#[test]
fn new_and_add_validate_the_answers_and_only_prompt_at_a_terminal() {
    each::cases!(
        new_creates_the_repository_with_its_file_as_the_first_commit,
        a_new_agent_the_build_would_refuse_is_refused_before_anything_is_written_and_no_group_writes_no_group_or_is_refused_beside_a_group_flag,
        at_a_terminal_add_asks_in_order_with_each_keys_comment_given_a_repository_and_no_path_asks_for_the_checkout_and_the_daemons_read_repo_answer_carries_the_group_and_agent_ids,
        add_enrolls_a_folder_with_no_question_in_a_group_of_its_own_that_begins_paused_and_once_only,
        add_makes_a_private_repository_for_a_folder_that_has_none_only_when_told_to_and_never_with_a_secret,
        without_a_terminal_add_and_new_refuse_naming_the_flags_they_lack_and_new_asks_what_add_asks_in_order_at_a_terminal,
    );
}
