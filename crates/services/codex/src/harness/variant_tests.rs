//! Codex under a corpus variant (#393): the `CODEX_HOME` a variant builds, which
//! of the global files it writes, the refusals of what Codex cannot carry, and
//! the folder each program names.

use std::path::{Path, PathBuf};
use std::process::Command;

use ::harness::corpus::{Base, Layout, build};
use ::harness::{Corpus, Do, Effect, Harness, Launch, Piece, Place, Resume, ResumeRun, run};

use super::{Codex, variant_edits};

fn temp(name: &str) -> PathBuf {
    // Under the build folder, which belongs to the person running the tests.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/tw-test")
        .join(format!("codex-variant-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test dir");
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
    std::fs::write(path, text).expect("file");
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn piece(place: Place, path: &str, action: Do, text: Option<&str>) -> Piece {
    Piece {
        place,
        path: path.into(),
        action,
        text: text.map(String::from),
    }
}

const CONFIG: &str = "# Vimes' own settings\nmodel = \"gpt-5\"\n";

/// A `CODEX_HOME` of the person's: a sign-in, the global instructions and a
/// config file with a comment and a key.
fn codex_home(dir: &Path) -> PathBuf {
    let base = dir.join("codex-account");
    write(&base.join("auth.json"), "{\"token\": \"spent\"}");
    write(&base.join("AGENTS.md"), "Lord Vetinari's rules");
    write(&base.join("config.toml"), CONFIG);
    write(&base.join("sessions/2026/12/05/rollout.jsonl"), "{}");
    base
}

fn layout(base: &Path) -> Layout {
    Codex
        .corpus_layout(&Base {
            folder: Some(base.to_path_buf()),
            home: base.join("../home"),
        })
        .expect("a layout")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Sam Vimes",
            "-c",
            "user.email=vimes@example.com",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_variant_replacing_agents_md_builds_a_codex_home_without_touching_the_work_folder() {
    let dir = temp("replace");
    let base = codex_home(&dir);
    let work = dir.join("work");
    write(&work.join("AGENTS.md"), "Sam Vimes' rules");
    git(&dir, &["init", "-q", "work"]);
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "seed"]);

    let layout = layout(&base);
    let pieces = [piece(
        Place::Work,
        "AGENTS.md",
        Do::Replace,
        Some("Marker sentence."),
    )];
    let edits = variant_edits(&layout, Some(&work), &pieces).expect("edits");
    let dest = dir.join("variants/author-2");
    build(&layout, &dest, &edits).expect("built");

    let config = read(&dest.join("config.toml"));
    assert!(config.contains("project_doc_max_bytes = 0"), "{config}");
    assert!(
        config.contains("cli_auth_credentials_store = \"file\""),
        "{config}"
    );
    assert!(config.contains("# Vimes' own settings"), "{config}");
    assert!(config.contains("model = \"gpt-5\""), "{config}");
    assert_eq!(
        read(&dest.join("AGENTS.override.md")),
        "Lord Vetinari's rules\n\nMarker sentence."
    );
    assert_eq!(
        std::fs::read_link(dest.join("auth.json")).expect("a link"),
        base.join("auth.json")
    );
    assert_eq!(
        std::fs::read_link(dest.join("sessions")).expect("a link"),
        base.join("sessions")
    );

    // An agent works in the work folder and commits: no AGENTS.md change.
    write(&work.join("clock.rs"), "fn tick() {}");
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "work"]);
    let changed = git(&work, &["diff", "--name-only", "HEAD~1", "HEAD"]);
    assert_eq!(changed.trim(), "clock.rs");
    assert_eq!(read(&work.join("AGENTS.md")), "Sam Vimes' rules");
    assert!(git(&work, &["status", "--porcelain"]).trim().is_empty());

    // The login folder is as it was.
    assert_eq!(read(&base.join("config.toml")), CONFIG);
    assert_eq!(read(&base.join("AGENTS.md")), "Lord Vetinari's rules");
    assert!(!base.join("AGENTS.override.md").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_base_override_takes_the_variant_text() {
    let dir = temp("override");
    let base = codex_home(&dir);
    write(&base.join("AGENTS.override.md"), "The Patrician's override");
    let layout = layout(&base);
    let pieces = [piece(
        Place::Work,
        "AGENTS.md",
        Do::Add,
        Some("Marker sentence."),
    )];
    let edits = variant_edits(&layout, Some(&dir), &pieces).expect("edits");
    let dest = dir.join("variants/author-2");
    build(&layout, &dest, &edits).expect("built");
    assert_eq!(
        read(&dest.join("AGENTS.override.md")),
        "The Patrician's override\n\nMarker sentence."
    );
    let config = read(&dest.join("config.toml"));
    assert!(
        !config.contains("project_doc_max_bytes"),
        "an add keeps the project docs: {config}"
    );
    // The base's own AGENTS.md stays a link.
    assert!(
        std::fs::symlink_metadata(dest.join("AGENTS.md"))
            .expect("AGENTS.md")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        read(&base.join("AGENTS.override.md")),
        "The Patrician's override"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_config_piece_on_agents_md_under_a_base_override_is_refused() {
    let dir = temp("under-override");
    let base = codex_home(&dir);
    write(&base.join("AGENTS.override.md"), "The Patrician's override");
    let layout = layout(&base);
    for action in [Do::Add, Do::Replace] {
        let p = piece(Place::Config, "AGENTS.md", action, Some("More rules."));
        let why = variant_edits(&layout, None, &[p]).expect_err("refused");
        assert!(why.contains("AGENTS.override.md"), "{why}");
    }
    // Withholding it, or changing the override itself, is fine.
    let withheld = piece(Place::Config, "AGENTS.md", Do::Withhold, None);
    assert!(variant_edits(&layout, None, &[withheld]).is_ok());
    let own = piece(
        Place::Config,
        "AGENTS.override.md",
        Do::Replace,
        Some("Mine."),
    );
    assert!(variant_edits(&layout, None, &[own]).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_withheld_global_agents_md_with_a_work_replace_is_refused() {
    let dir = temp("withheld-global");
    let layout = layout(&codex_home(&dir));
    let work = [piece(
        Place::Work,
        "AGENTS.md",
        Do::Replace,
        Some("Marker."),
    )];
    let config = piece(Place::Config, "AGENTS.md", Do::Withhold, None);
    let why = variant_edits(&layout, Some(&dir), &[config.clone(), work[0].clone()])
        .expect_err("refused");
    assert!(why.contains("two variants"), "{why}");
    // Each piece alone builds.
    for alone in [vec![config], work.to_vec()] {
        let edits = variant_edits(&layout, Some(&dir), &alone).expect("alone it builds");
        build(&layout, &dir.join("variants/alone"), &edits).expect("built");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_config_override_piece_with_a_work_add_is_refused() {
    let dir = temp("override-piece");
    let layout = layout(&codex_home(&dir));
    let config = piece(
        Place::Config,
        "AGENTS.override.md",
        Do::Replace,
        Some("Mine."),
    );
    let work = piece(Place::Work, "AGENTS.md", Do::Add, Some("Marker."));
    let why =
        variant_edits(&layout, Some(&dir), &[config.clone(), work.clone()]).expect_err("refused");
    assert!(why.contains("AGENTS.override.md"), "{why}");
    for alone in [config, work] {
        let edits = variant_edits(&layout, Some(&dir), &[alone]).expect("alone it builds");
        build(&layout, &dir.join("variants/alone"), &edits).expect("built");
    }
    let other = piece(Place::Work, "src/lib.rs", Do::Replace, Some("x"));
    assert!(variant_edits(&layout, Some(&dir), &[other]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_account_without_auth_json_is_refused_naming_the_keyring() {
    let dir = temp("keyring");
    let base = codex_home(&dir);
    std::fs::remove_file(base.join("auth.json")).expect("removed");
    let layout = layout(&base);
    let why = build(&layout, &dir.join("variants/author-2"), &[]).expect_err("refused");
    assert!(
        why.contains("keyring") && why.contains("auth.json"),
        "{why}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_an_account_the_base_is_dot_codex_under_home() {
    let dir = temp("no-account");
    let home = dir.join("home");
    let layout = Codex
        .corpus_layout(&Base {
            folder: None,
            home: home.clone(),
        })
        .expect("a layout");
    assert_eq!(layout.base, home.join(".codex"));
    assert_eq!(
        layout.copy,
        [("config.toml".to_string(), home.join(".codex/config.toml"))]
    );
    assert_eq!(layout.credentials, ["auth.json"]);
    assert_eq!(layout.sessions, ["sessions"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A launch of an author of watch#1 in `/work/a` that runs the variant folder
/// `dest` under the account whose folder is `account`.
fn launch(account: &str, dest: &Path, resume: bool) -> Launch {
    let resume = resume.then(|| Resume {
        from: ::harness::AgentId::new("author-1"),
        session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
        message: "carry on".into(),
        messages: Vec::new(),
    });
    serde_json::from_value(serde_json::json!({
        "agent": "author-2",
        "group": "watch",
        "machine": "local",
        "folder": "f1",
        "brief": {
            "role": "Author",
            "issue": {"project": "watch", "key": "1"},
            "task": "Work on watch#1.",
            "runtime": "codex",
            "model": null,
            "effort": null,
            "permission": "auto",
            "folder": "/work/a",
            "session_id": null,
            "compact_at": null,
            "subagent_model": null,
        },
        "resume": resume,
        "account": {"name": "work", "folder": account},
        "variant": {"id": "lamp", "pieces": [piece(Place::Work, "AGENTS.md", Do::Replace, Some("Marker."))]},
        "variant_folder": dest,
    }))
    .expect("a launch")
}

fn var<'a>(program: &'a ::harness::Program, name: &str) -> Vec<&'a str> {
    program
        .env
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

#[test]
fn the_codex_program_names_the_variant_folder_in_codex_home() {
    let account = "/home/vimes/.codex-work";
    let dest = Path::new("/srv/state/variants/author-2");
    let launch = launch(account, dest, true);
    let Effect::Run {
        program,
        before,
        resume,
        ..
    } = run(
        &Codex,
        Some(&Codex),
        Codex.program(&launch.brief),
        launch.clone(),
    )
    else {
        panic!("not a run");
    };
    let dest_text = dest.to_string_lossy().into_owned();
    assert_eq!(var(&program, "CODEX_HOME"), [dest_text.as_str()]);

    // The build, then the trust step, which is under the variant's folder.
    let before = before.expect("the build and the trust step");
    assert_eq!(
        before.argv[..4],
        [
            "sh",
            "-c",
            "temet-work corpus-folder \"$1\" \"$2\" && shift 2 && { [ $# -eq 0 ] || exec \"$@\"; }",
            "sh"
        ]
    );
    assert_eq!(before.argv[4..6], ["codex", dest_text.as_str()]);
    assert_eq!(
        before.argv[6..10],
        [
            "env",
            &format!("CODEX_HOME={dest_text}"),
            "temet-work",
            "trust-folder"
        ]
    );
    // The build's base is the account's folder, and it never names the
    // variant's folder in CODEX_HOME.
    assert_eq!(var(&before, "TEMET_WORK_CORPUS_BASE"), [account]);
    assert_eq!(var(&before, "CODEX_HOME"), [account]);
    assert_eq!(var(&before, "TEMET_WORK_CORPUS_WORK"), ["/work/a"]);

    // A resume starts in the variant's folder and checks the account's.
    let ResumeRun::Try {
        check,
        program: resumed,
        ..
    } = *resume.expect("a resume")
    else {
        panic!("not a try");
    };
    assert_eq!(var(&resumed, "CODEX_HOME"), [dest_text.as_str()]);
    assert_eq!(var(&check, "CODEX_HOME"), [account]);

    // Codex reads its sign-in from its own folder: no other variable.
    for p in [&program, &before, &resumed, &check] {
        assert_eq!(
            var(p, "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
            Vec::<&str>::new()
        );
    }
}
