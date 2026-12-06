//! A session that runs a corpus variant (#393), end to end on this machine with
//! a fake `claude`: the variant replaces the project's AGENTS.md, an author
//! commits, and neither the branch nor the work folder nor the account's folder
//! shows it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use harness::{Effect, Launch};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/tw-test")
        .join(format!("corpus-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
    std::fs::write(path, text).expect("file");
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

/// Every file under `dir`, by its path under it, with its bytes; a link is read
/// through, a folder is its entries.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(at).expect("read_dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .expect("under")
                    .to_string_lossy()
                    .into_owned();
                out.insert(name, std::fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn var<'a>(program: &'a harness::Program, name: &str) -> Vec<&'a str> {
    program
        .env
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

/// Runs `program` as the runner does: its argv and its environment, with the
/// `PATH` and `HOME` of the test, and nothing else of this process's own.
fn run(program: &harness::Program, path: &str, home: &Path, dir: &Path) -> std::process::Output {
    let mut cmd = Command::new(&program.argv[0]);
    cmd.args(&program.argv[1..])
        .current_dir(dir)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .envs(program.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    cmd.output().expect("runs")
}

#[test]
fn an_author_under_a_variant_replacing_agents_md_commits_no_agents_md_change() {
    let dir = scratch("agents-md");
    let account = dir.join("account");
    let home = dir.join("home");
    let variants = dir.join("variants");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&home).expect("home");

    // The account: a sign-in, its settings, a rules file and a session folder.
    write(&account.join(".credentials.json"), "{\"token\":\"spent\"}");
    write(&account.join(".claude.json"), "{\"userID\":\"vimes\"}");
    write(&account.join("settings.json"), "{\"model\":\"opus\"}");
    write(&account.join("rules/vimes.md"), "Sam Vimes' rules");
    std::fs::create_dir_all(account.join("projects")).expect("projects");
    let before_files = files(&account);

    // A fake `claude` that says the folder it is run in is signed in, and the
    // test's own `temet-work`, which `before` runs by name.
    write(
        &bin.join("claude"),
        "#!/bin/sh\nprintf '{\"loggedIn\":true,\"configDirectory\":\"%s\"}' \"$CLAUDE_CONFIG_DIR\"\n",
    );
    {
        use std::os::unix::fs::PermissionsExt;
        let claude = bin.join("claude");
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_temet-work"), bin.join("temet-work"))
        .expect("link");
    let path = format!("{}:/usr/bin:/bin", bin.display());

    // A seed repository, its bare origin and a worktree of it.
    let seed = dir.join("seed");
    std::fs::create_dir_all(&seed).expect("seed");
    git(&seed, &["init", "-q", "-b", "main"]);
    write(&seed.join("AGENTS.md"), "Sam Vimes' rules");
    write(&seed.join("clock.rs"), "fn tick() {}");
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    let origin = dir.join("origin.git");
    git(&dir, &["clone", "-q", "--bare", "seed", "origin.git"]);
    git(&dir, &["clone", "-q", "origin.git", "worktree"]);
    let worktree = dir.join("worktree");
    let base = git(&worktree, &["rev-parse", "HEAD"]).trim().to_string();
    assert!(origin.is_dir());

    // The author's launch, under the account, running a variant that replaces
    // the project's AGENTS.md text.
    let dest = variants.join("author-1");
    let launch: Launch = serde_json::from_value(serde_json::json!({
        "agent": "author-1",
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
            "folder": worktree,
            "session_id": null,
            "compact_at": null,
            "subagent_model": null,
        },
        "account": {"name": "work", "folder": account},
        "variant": {"id": "lamp", "pieces": [
            {"in": "work", "path": "AGENTS.md", "do": "replace", "text": "Marker sentence."}
        ]},
        "variant_folder": dest,
    }))
    .expect("a launch");
    let claude = claude::harness::Claude;
    let Effect::Run {
        program, before, ..
    } = harness::run(
        &claude,
        Some(&claude),
        harness::Harness::program(&claude, &launch.brief),
        launch,
    )
    else {
        panic!("not a run");
    };

    // The program runs under the variant's folder, and reads its sign-in in the account's.
    let account_text = account.to_string_lossy().into_owned();
    assert_eq!(
        var(&program, "CLAUDE_SECURESTORAGE_CONFIG_DIR"),
        [account_text.as_str()]
    );
    assert_eq!(
        var(&program, "CLAUDE_CONFIG_DIR"),
        [dest.to_string_lossy().as_ref()]
    );

    // `before` builds the folder, proves its sign-in and trusts the worktree.
    let built = run(&before.expect("a build"), &path, &home, &dir);
    assert!(
        built.status.success(),
        "the build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );

    // An author works in the worktree under the program's environment and commits.
    let commit = Command::new("sh")
        .arg("-c")
        .arg("echo 'fn tock() {}' > tock.rs && git add -A && git -c user.name=Vimes -c user.email=v@example.com -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q -m work")
        .current_dir(&worktree)
        .env_clear()
        .env("PATH", &path)
        .envs(program.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .output()
        .expect("commit");
    assert!(
        commit.status.success(),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );

    let changed = git(
        &worktree,
        &["diff", "--name-only", &format!("{base}..HEAD")],
    );
    assert_eq!(
        changed.trim(),
        "tock.rs",
        "the branch holds no AGENTS.md change"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("AGENTS.md")).expect("read"),
        "Sam Vimes' rules"
    );
    assert!(git(&worktree, &["status", "--porcelain"]).trim().is_empty());

    // The variant's settings leave the worktree's AGENTS.md out, and its rules
    // folder holds the replacement.
    let settings: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dest.join("settings.json")).expect("settings"),
    )
    .expect("json");
    assert_eq!(settings["model"], "opus");
    let excludes: Vec<&str> = settings["claudeMdExcludes"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    let agents = worktree.join("AGENTS.md");
    assert!(
        excludes.contains(&agents.to_string_lossy().as_ref()),
        "{excludes:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("rules/temet-variant/AGENTS.md.md")).expect("rule"),
        "Marker sentence."
    );
    // The trust step wrote into the variant's copy, not the account's.
    let trusted = std::fs::read_to_string(dest.join(".claude.json")).expect("trusted");
    assert!(trusted.contains("hasTrustDialogAccepted"), "{trusted}");
    assert!(
        !dest.join(".credentials.json").exists(),
        "no sign-in copied"
    );

    // Every file in the account's folder is as it was.
    assert_eq!(files(&account), before_files);
    let _ = std::fs::remove_dir_all(&dir);
}
