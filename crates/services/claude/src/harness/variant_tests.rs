//! Claude Code under a corpus variant (#393): where each piece goes, and which
//! folder each program and each reader names, with and without an account.

use std::path::{Path, PathBuf};

use ::harness::corpus::{Base, Edit, build};
use ::harness::{Corpus, Do, Effect, Harness, Launch, Piece, Place, Resume, run};

use super::{Claude, status_folder, variant_edits};

fn temp(name: &str) -> PathBuf {
    // Under the build folder, which belongs to the person running the tests.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/tw-test")
        .join(format!("claude-variant-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test dir");
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
    std::fs::write(path, text).expect("file");
}

fn piece(place: Place, path: &str, action: Do, text: Option<&str>) -> Piece {
    Piece {
        place,
        path: path.into(),
        action,
        text: text.map(String::from),
    }
}

/// A launch of an author of watch#1 in `/work/a` that runs the variant folder
/// `dest` with `pieces`, under `account` when one is given.
fn launch(account: Option<&str>, dest: &Path, pieces: &[Piece], resume: bool) -> Launch {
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
            "runtime": "claude",
            "model": null,
            "effort": null,
            "permission": "auto",
            "folder": "/work/a",
            "session_id": null,
            "compact_at": null,
            "subagent_model": null,
        },
        "resume": resume,
        "account": account.map(|folder| serde_json::json!({"name": "work", "folder": folder})),
        "variant": {"id": "lamp", "pieces": pieces},
        "variant_folder": dest,
    }))
    .expect("a launch")
}

/// The start program, whose environment carries `config` as the daemon's
/// `CLAUDE_CONFIG_DIR` when it is given and none otherwise, whatever this
/// process has.
fn start(launch: &Launch, config: Option<&Path>) -> ::harness::Program {
    let mut program = Claude.program(&launch.brief);
    program.env.retain(|(k, _)| k != "CLAUDE_CONFIG_DIR");
    if let Some(config) = config {
        program
            .env
            .push(("CLAUDE_CONFIG_DIR".into(), config.to_string_lossy().into()));
    }
    program
}

fn var<'a>(program: &'a ::harness::Program, name: &str) -> Vec<&'a str> {
    program
        .env
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

fn get(map: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: Vec<(String, String)> = map
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| map.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

#[test]
fn the_status_line_reads_the_folder_the_login_lives_in() {
    // Set to a folder: that folder, though CLAUDE_CONFIG_DIR names the variant's.
    let set = get(&[
        (
            "CLAUDE_SECURESTORAGE_CONFIG_DIR",
            "/home/vimes/.claude-work",
        ),
        ("CLAUDE_CONFIG_DIR", "/srv/variants/author-2"),
        ("HOME", "/home/vimes"),
    ]);
    assert_eq!(
        status_folder(set),
        Some(PathBuf::from("/home/vimes/.claude-work"))
    );
    // Set to empty: the home folder's own, from the same lookup.
    let empty = get(&[
        ("CLAUDE_SECURESTORAGE_CONFIG_DIR", ""),
        ("CLAUDE_CONFIG_DIR", "/srv/variants/author-2"),
        ("HOME", "/home/vimes"),
    ]);
    assert_eq!(
        status_folder(empty),
        Some(PathBuf::from("/home/vimes/.claude"))
    );
    // Not set: CLAUDE_CONFIG_DIR, as before; else the home folder's.
    let own = get(&[
        ("CLAUDE_CONFIG_DIR", "/home/vimes/.claude-home"),
        ("HOME", "/home/vimes"),
    ]);
    assert_eq!(
        status_folder(own),
        Some(PathBuf::from("/home/vimes/.claude-home"))
    );
    let none = get(&[("HOME", "/home/vimes")]);
    assert_eq!(
        status_folder(none),
        Some(PathBuf::from("/home/vimes/.claude"))
    );
}

#[test]
fn without_an_account_the_login_base_and_readings_are_one_folder() {
    let dir = temp("no-account");
    let dest = dir.join("variants/author-2");
    let pieces = [piece(
        Place::Config,
        "CLAUDE.md",
        Do::Add,
        Some("Say please."),
    )];
    let launch = launch(None, &dest, &pieces, true);

    // The daemon's CLAUDE_CONFIG_DIR is the login folder, the build's base and
    // the readings' folder; the variant folder replaces it for the session.
    let login = dir.join("daemon-claude");
    let Effect::Run {
        program,
        before,
        resume,
        ..
    } = run(
        &Claude,
        Some(&Claude),
        start(&launch, Some(&login)),
        launch.clone(),
    )
    else {
        panic!("not a run");
    };
    let login = login.to_string_lossy().into_owned();
    let dest_text = dest.to_string_lossy().into_owned();
    assert_eq!(var(&program, "CLAUDE_CONFIG_DIR"), [dest_text.as_str()]);
    assert_eq!(
        var(&program, "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
        [login.as_str()]
    );
    let before = before.expect("the build");
    assert_eq!(var(&before, "TEMET_WORK_CORPUS_BASE"), [login.as_str()]);
    assert_eq!(
        var(&before, "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
        [login.as_str()]
    );
    assert_eq!(
        var(&before, "CLAUDE_CONFIG_DIR"),
        Vec::<&str>::new(),
        "never the variant's"
    );
    let ::harness::ResumeRun::Try {
        program: resumed, ..
    } = *resume.expect("a resume")
    else {
        panic!("not a try");
    };
    assert_eq!(var(&resumed, "CLAUDE_CONFIG_DIR"), [dest_text.as_str()]);
    assert_eq!(
        var(&resumed, "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
        [login.as_str()]
    );

    // With no CLAUDE_CONFIG_DIR in the program, both are empty: Claude Code
    // reads ~/.claude, and the build takes it from HOME.
    let Effect::Run {
        program, before, ..
    } = run(&Claude, Some(&Claude), start(&launch, None), launch.clone())
    else {
        panic!("not a run");
    };
    assert_eq!(var(&program, "CLAUDE_SECURESTORAGE_CONFIG_DIR"), [""]);
    assert_eq!(
        var(&before.expect("the build"), "TEMET_WORK_CORPUS_BASE"),
        [""]
    );
    let home = dir.join("home");
    let layout = Claude
        .corpus_layout(&Base {
            folder: None,
            home: home.clone(),
        })
        .expect("a layout");
    assert_eq!(layout.base, home.join(".claude"));
    assert!(
        layout
            .copy
            .contains(&(".claude.json".to_string(), home.join(".claude.json"))),
        "{:?}",
        layout.copy
    );
    assert_eq!(layout.sessions, ["projects"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_withheld_project_rules_file_lands_in_claude_md_excludes_with_the_base_settings_kept() {
    let dir = temp("excludes");
    let base = dir.join("account");
    write(
        &base.join("settings.json"),
        r#"{"model":"opus","claudeMdExcludes":["/old/one.md"]}"#,
    );
    write(&base.join("rules/vimes.md"), "Sam Vimes' rules");
    let work = dir.join("work");
    write(&work.join("AGENTS.md"), "Sam Vimes' rules");
    write(&work.join(".claude/rules/carrot.md"), "Carrot's rules");
    let layout = Claude
        .corpus_layout(&Base {
            folder: Some(base.clone()),
            home: dir.join("home"),
        })
        .expect("a layout");
    let pieces = [
        piece(
            Place::Work,
            "AGENTS.md",
            Do::Replace,
            Some("Marker sentence."),
        ),
        piece(Place::Work, ".claude/rules/carrot.md", Do::Withhold, None),
        piece(
            Place::Work,
            ".claude/skills/lamp/SKILL.md",
            Do::Add,
            Some("A skill."),
        ),
    ];
    let edits = variant_edits(&layout, Some(&work), &pieces).expect("edits");
    let dest = dir.join("variants/author-2");
    build(&layout, &dest, &edits).expect("built");

    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dest.join("settings.json")).expect("read"))
            .expect("json");
    assert_eq!(settings["model"], "opus", "the base's keys are kept");
    let excludes: Vec<&str> = settings["claudeMdExcludes"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(excludes.contains(&"/old/one.md"), "{excludes:?}");
    let agents = work.join("AGENTS.md");
    assert!(
        excludes.contains(&agents.to_string_lossy().as_ref()),
        "{excludes:?}"
    );
    let carrot = work.join(".claude/rules/carrot.md");
    assert!(
        excludes.contains(&carrot.to_string_lossy().as_ref()),
        "{excludes:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("rules/temet-variant/AGENTS.md.md")).expect("rule"),
        "Marker sentence."
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("skills/lamp/SKILL.md")).expect("skill"),
        "A skill."
    );
    assert!(
        dest.join("rules/vimes.md").exists(),
        "the account's rules stay linked"
    );
    // The work folder and the account's settings are as they were.
    assert_eq!(
        std::fs::read_to_string(work.join("AGENTS.md")).expect("read"),
        "Sam Vimes' rules"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("settings.json")).expect("read"),
        r#"{"model":"opus","claudeMdExcludes":["/old/one.md"]}"#
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_project_agent_cannot_be_withheld_or_replaced_and_a_project_skill_cannot_be_withheld() {
    let layout = ::harness::corpus::Layout::default();
    let work = Path::new("/work/a");
    for (path, action, text) in [
        (".claude/agents/sam.md", Do::Withhold, None),
        (".claude/agents/sam.md", Do::Replace, Some("x")),
        (".claude/skills/lamp/SKILL.md", Do::Withhold, None),
        ("src/main.rs", Do::Replace, Some("x")),
    ] {
        let p = piece(Place::Work, path, action, text);
        let why = variant_edits(&layout, Some(work), &[p]).expect_err(path);
        assert!(why.contains(path), "{why}");
    }
    let added = piece(Place::Work, ".claude/agents/sam.md", Do::Add, Some("x"));
    let edits = variant_edits(&layout, Some(work), &[added]).expect("an added agent");
    assert_eq!(
        edits,
        [Edit::Write {
            path: "agents/sam.md".into(),
            text: "x".into()
        }]
    );
    let none = piece(Place::Work, "AGENTS.md", Do::Withhold, None);
    let why = variant_edits(&layout, None, &[none]).expect_err("no work folder");
    assert!(why.contains("work folder"), "{why}");
}
