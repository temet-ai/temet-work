//! `temet-work add` and `temet-work new` on fixture repositories, against a
//! fake code host: a Rust project with Cargo.lock and a GitHub workflow, a
//! Python one with uv.lock and a workflow, and one with neither (#271).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use temet_work::onboard::{self, Added, Ask, Host};
use temet_work_core::files::{self, AddAnswers, Question};
use temet_work_core::model::Step;

/// A fresh folder for one test.
/// A test's own folder, removed when the test ends. Its git repositories live
/// on tmpfs (`/dev/shm`) where the machine has it: on a disk other tests are
/// writing to, as on CI, each git command can wait seconds, and the suite's
/// time with it.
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

/// A repository `ankh-morpork/<repo>` whose default branch, main, holds
/// `files`, as a bare origin and the person's checkout of it. The checkout's
/// origin is the code host's address, which its own git config sends to the
/// bare one.
fn fixture(dir: &Path, repo: &str, files: &[(&str, &str)]) -> PathBuf {
    // Four git programs in all: each one costs a few milliseconds.
    let seed = dir.join(format!("{repo}-seed"));
    git(
        dir,
        &["init", "--quiet", "-b", "main", seed.to_str().unwrap()],
    );
    for (path, text) in files {
        let at = seed.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    std::fs::write(seed.join("README.md"), "# Rota\n").unwrap();
    let who = [
        "-c",
        "user.name=Sam Vimes",
        "-c",
        "user.email=vimes@example.com",
    ];
    git(&seed, &[&who[..], &["add", "-A"]].concat());
    git(
        &seed,
        &[&who[..], &["commit", "--quiet", "-m", "Start"]].concat(),
    );
    let bare = dir.join(format!("{repo}.git"));
    git(
        dir,
        &[
            "clone",
            "--quiet",
            "--bare",
            seed.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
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
    // The person's identity, the code host's address as origin, and the
    // address sent to the bare repository, written straight into its config.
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
    fn create(&self, repo: &str) -> Result<String, String> {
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
        self.created.borrow_mut().push(repo.into());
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

#[test]
fn a_rust_project_with_ci_gets_ci_and_no_setup_and_a_pull_request_adds_its_file() {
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
    // The branch holds the file, and the person's checkout is as it was.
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
    // The machine file lists it, in the group named.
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
}

#[test]
fn a_python_project_with_uv_lock_gets_uv_sync_as_its_setup() {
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
    // --print writes nothing.
    assert!(host.opened.borrow().is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.join("config.toml")).unwrap(),
        MACHINE
    );
}

#[test]
fn a_project_with_neither_gets_no_ci_and_no_setup() {
    let dir = folder("neither");
    let clocks = fixture(&dir, "clocks", &[("notes.txt", "tick\n")]);
    let says = onboard::read_folder(&clocks).expect("reads");
    assert!(!says.ci && says.setup.is_none() && !says.has_file);
    // add against the fake code host gives it a project file that says no CI
    // and names no setup. It prints what it would write, as add --print does:
    // the rust project's test shows the pull request that adds it.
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
    // Every lock file the issue names gives its setup.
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

#[test]
fn without_a_terminal_add_refuses_naming_the_flags_it_lacks() {
    // Refused before the repository is read: a folder needs no git here.
    let dir = folder("flags");
    let rota = dir.join("rota");
    std::fs::create_dir_all(&rota).unwrap();
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let why = add(&dir, answers(&rota, &[]), &host, true).expect_err("asks");
    assert!(why.contains("--authors, --group"), "{why}");
    let why = add(
        &dir,
        answers(&rota, &["--authors", "1", "--group", "guards"]),
        &host,
        true,
    )
    .expect_err("a new group");
    assert!(why.contains("--does, --agent"), "{why}");
    let why = add(
        &dir,
        answers(
            &rota,
            &[
                "--authors",
                "1",
                "--group",
                "guards",
                "--does",
                "refine",
                "--agent",
                "wide",
            ],
        ),
        &host,
        true,
    )
    .expect_err("a new agent");
    assert!(why.contains("--runtime, --model"), "{why}");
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

#[test]
fn at_a_terminal_add_asks_what_the_repository_does_not_say_in_order_with_each_keys_comment() {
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
}

#[test]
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

#[test]
fn given_a_repository_add_clones_it_where_the_answer_says() {
    let dir = folder("clone");
    fixture(&dir, "rota", &[("Cargo.lock", "")]);
    let host = Fake {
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
    let added = add(&dir, a, &host, false).expect("added");
    assert!(into.join("Cargo.lock").is_file());
    assert!(
        added
            .said
            .iter()
            .any(|s| s.starts_with("cloned github:ankh-morpork/rota"))
    );
}

#[test]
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
    assert_eq!(*host.created.borrow(), ["github:ankh-morpork/bells"]);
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

#[test]
fn the_windows_add_project_writes_what_temet_work_add_writes_for_the_same_answers() {
    let dir = folder("window");
    let rota = fixture(
        &dir,
        "rota",
        &[("uv.lock", ""), (".github/workflows/ci.yml", "")],
    );
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
    temet_work::config::set_machine_file(machine.clone());
    let a = answers(&rota, &["--authors", "3", "--group", "night"]);
    // What `temet-work add --print` prints for these answers...
    let printed = onboard::add(a.clone(), &machine, MACHINE, &host, None, true).expect("printed");
    assert!(onboard::printed(&printed, true).contains(&printed.machine_file));
    // ...is what the window's command writes, run as the daemon runs it.
    let said = onboard::answer(
        &temet_work_core::Command::AddProject {
            answers: a,
            print: false,
        },
        &host,
    )
    .expect("added");
    assert!(said.contains("added project rota"), "{said}");
    assert_eq!(
        std::fs::read_to_string(&machine).unwrap(),
        printed.machine_file
    );
    assert_eq!(host.opened.borrow().len(), 1, "one pull request");
    // The project file that pull request adds is the one add printed.
    let shown = Command::new("git")
        .arg("-C")
        .arg(dir.join("rota.git"))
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

#[test]
fn a_new_agent_the_build_would_refuse_is_refused_before_anything_is_written() {
    let dir = folder("no-effort");
    let rota = fixture(&dir, "rota", &[]);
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
    // A new agent on a runtime that takes an effort needs one, as the other
    // answers: without a terminal its flag is named.
    let why = add(&dir, answers(&rota, &flags), &host, false).expect_err("no effort");
    assert!(
        why.ends_with("there is no terminal to ask at, so give the flag: --effort"),
        "{why}"
    );
    // One the runtime does not take is refused by the build's own check.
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
    // A runtime that takes no effort is not asked one.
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
}

#[test]
fn print_reads_a_repository_with_no_checkout_here_as_add_will_and_writes_nothing() {
    let dir = folder("print-repository");
    fixture(
        &dir,
        "ledger",
        &[("uv.lock", ""), (".github/workflows/ci.yml", "")],
    );
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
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
    let added = add(&dir, a, &host, true).expect("printed");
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
}

#[test]
fn given_a_repository_and_no_path_add_asks_for_the_checkout_or_refuses_naming_path() {
    let dir = folder("no-path");
    fixture(&dir, "rota", &[("uv.lock", "")]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
    let machine = dir.join("config.toml");
    std::fs::write(&machine, MACHINE).unwrap();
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
    // Asked for the checkout, with its key's comment, and nothing else.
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
}

#[test]
fn new_asks_what_add_asks_in_order_at_a_terminal_and_refuses_naming_the_flags_without_one() {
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
    assert!(why.contains("--path, --authors, --group"), "{why}");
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
}

#[test]
fn the_daemons_read_repo_answer_carries_the_machine_files_group_and_agent_ids() {
    let dir = folder("read-repo");
    let rota = fixture(&dir, "rota", &[("uv.lock", "")]);
    let machine = dir.join("config.toml");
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
}

#[test]
fn no_group_asks_no_group_question_and_writes_the_project_and_no_group() {
    let dir = folder("no-group");
    let watch = fixture(&dir, "lilac", &[]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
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
}

#[test]
fn no_group_with_a_group_flag_is_refused_naming_the_conflict() {
    let dir = folder("no-group-conflict");
    let watch = fixture(&dir, "lilac", &[]);
    let host = Fake {
        dir: dir.clone(),
        ..Fake::default()
    };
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
}

#[test]
fn no_group_is_a_field_of_the_daemons_add_answers_that_is_false_when_left_out() {
    let on: AddAnswers =
        serde_json::from_str(r#"{"source":"github:ankh-morpork/watch","no_group":true}"#).unwrap();
    assert!(on.no_group);
    let off: AddAnswers =
        serde_json::from_str(r#"{"source":"github:ankh-morpork/watch"}"#).unwrap();
    assert!(!off.no_group);
}
