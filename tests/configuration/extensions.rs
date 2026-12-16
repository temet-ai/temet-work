//! Runtimes, runners and trackers from outside the repository, as the machine file's
//! `[[extension]]` entries start them from the examples in `tests/ext/`; one the
//! build cannot speak is refused before anything runs.

#![cfg(all(feature = "harness-bridge", feature = "runner-bridge"))]

use crate::each;
use temet_work::config::ExtensionConf;

fn example(path: &str, flags: &[&str]) -> Vec<String> {
    let mut command = vec![format!("{}/tests/ext/{path}", env!("CARGO_MANIFEST_DIR"))];
    command.extend(flags.iter().map(|f| f.to_string()));
    command
}

fn runtime(id: &str, flags: &[&str]) -> ExtensionConf {
    ExtensionConf {
        family: "runtime".into(),
        id: id.into(),
        command: example("runtime/nobby", flags),
        ..ExtensionConf::default()
    }
}

fn runner(id: &str) -> ExtensionConf {
    ExtensionConf {
        family: "runner".into(),
        id: id.into(),
        command: example("runner/colon", &[]),
        ..ExtensionConf::default()
    }
}

#[cfg(feature = "tracker-bridge")]
fn tracker(id: &str) -> ExtensionConf {
    ExtensionConf {
        family: "tracker".into(),
        id: id.into(),
        command: example("tracker/clacks", &[]),
        ..ExtensionConf::default()
    }
}

#[cfg(feature = "tracker-bridge")]
fn a_tracker_extension_reaches_the_tracker_part() {
    let started = temet_work::ext::start(&[tracker("clacks")]).expect("clacks starts");
    let mut part = tracker::Trackers::default();
    temet_work::add_tracker_extensions(&mut part, &started).expect("added");
    assert_eq!(part.ids(), ["clacks"]);
    temet_work::parts_with_extensions(None, &started).expect("the parts");
}

#[cfg(all(feature = "tracker-bridge", feature = "tracker-jira"))]
fn a_tracker_extension_with_the_id_of_a_tracker_of_the_build_is_refused() {
    let started = temet_work::ext::start(&[tracker("jira")]).expect("it starts");
    let refused = temet_work::parts_with_extensions(None, &started)
        .err()
        .unwrap_or_else(|| panic!("not refused"));
    assert!(
        refused.starts_with("[[extension]] jira: jira is a tracker of this build's own"),
        "{refused}"
    );
    let mut part = tracker::Trackers::default();
    part.add(Box::new(tracker::FakeTracker::default()));
    let started = temet_work::ext::start(&[tracker("fake")]).expect("it starts");
    assert_eq!(
        temet_work::add_tracker_extensions(&mut part, &started),
        Err(
            "[[extension]] fake: fake is a tracker of this build's own; give the extension \
             another id. This build has: fake"
                .into()
        )
    );
    assert_eq!(part.ids(), ["fake"], "the build's own is kept");
}

#[cfg(feature = "tracker-bridge")]
fn the_machine_file_reads_a_tracker_extension_and_its_secret() {
    use temet_work::config::Config;
    let read = Config::parse(
        "[[extension]]\nfamily = \"tracker\"\nid = \"clacks\"\ncommand = [\"/home/vimes/bin/clacks\"]\n\
         secret = \"file:/home/vimes/.config/temet-work/clacks-token\"\n",
    )
    .expect("it parses");
    assert_eq!(
        read.extensions[0].secret.as_deref(),
        Some("file:/home/vimes/.config/temet-work/clacks-token")
    );
    let area = Config::parse(
        "[[project]]\nid = \"rota\"\nrepo = \"github:ankh-morpork/rota\"\npath = \"/home/vimes/src/rota\"\n\n\
         [[area]]\nid = \"city\"\nprojects = [\"rota\"]\ntracker = \"clacks\"\ntracker_project = \"night-watch\"\n\n\
         [[extension]]\nfamily = \"tracker\"\nid = \"clacks\"\ncommand = [\"/home/vimes/bin/clacks\"]\n",
    )
    .expect("it parses");
    assert_eq!(area.areas[0].tracker.as_deref(), Some("clacks"));
    let refused = |text: &str| {
        Config::parse(text)
            .err()
            .unwrap_or_else(|| panic!("not refused: {text}"))
    };
    let literal = refused(
        "[[extension]]\nfamily = \"tracker\"\nid = \"clacks\"\ncommand = [\"clacks\"]\n\
         secret = \"hunter2\"\n",
    );
    assert!(
        literal.starts_with("[[extension]] clacks secret takes env:NAME or file:PATH")
            && !literal.contains("hunter2"),
        "{literal}"
    );
    assert_eq!(
        refused(
            "[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = [\"nobby\"]\n\
             secret = \"env:NOBBY_TOKEN\"\n"
        ),
        "[[extension]] nobby: secret is for a tracker only; a runtime extension is given no \
         secret"
    );
}

fn an_extensions_id_is_a_value_of_the_runtime_and_runner_choices() {
    let started =
        temet_work::ext::start(&[runtime("nobby", &[]), runner("colon")]).expect("both start");
    let parts = temet_work::parts_with_extensions(None, &started).expect("the parts");
    let catalog = temet_work_core::host::catalog(&parts);
    assert!(
        catalog["runtime"].allowed.contains(&"nobby".to_string()),
        "{:?}",
        catalog["runtime"].allowed
    );
    assert_eq!(catalog["runtime"].takes["nobby"].efforts, ["low", "high"]);
    assert!(
        catalog["runner"].allowed.contains(&"colon".to_string()),
        "{:?}",
        catalog["runner"].allowed
    );
}

fn an_extension_of_another_major_version_is_refused_naming_both() {
    let refused = temet_work::ext::start(&[runtime("nobby", &["--protocol", "harness/2.0"])])
        .err()
        .unwrap_or_else(|| panic!("not refused"));
    assert_eq!(
        refused,
        "[[extension]] nobby: extension nobby speaks harness/2.0; this build speaks harness/1"
    );
}

#[cfg(feature = "harness-claude")]
fn an_extension_with_the_id_of_a_runtime_of_the_build_is_refused() {
    let started = temet_work::ext::start(&[runtime("claude", &[])]).expect("it starts");
    let refused = temet_work::parts_with_extensions(None, &started)
        .err()
        .unwrap_or_else(|| panic!("not refused"));
    assert!(
        refused.starts_with("[[extension]] claude: claude is a runtime of this build's own"),
        "{refused}"
    );
}

fn the_machine_file_reads_an_extension_and_refuses_a_wrong_one() {
    use temet_work::config::Config;
    let read = Config::parse(
        "[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = [\"/home/vimes/bin/nobby\", \"--quiet\"]\n",
    )
    .expect("it parses");
    assert_eq!(
        read.extensions,
        [ExtensionConf {
            family: "runtime".into(),
            id: "nobby".into(),
            command: vec!["/home/vimes/bin/nobby".into(), "--quiet".into()],
            ..ExtensionConf::default()
        }]
    );
    let refused = |text: &str| {
        Config::parse(text)
            .err()
            .unwrap_or_else(|| panic!("not refused: {text}"))
    };
    assert_eq!(
        refused("[[extension]]\nfamily = \"check\"\nid = \"nobby\"\ncommand = [\"nobby\"]\n"),
        "[[extension]] nobby family is runtime, runner or tracker, not \"check\""
    );
    assert!(
        refused("[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = []\n")
            .contains("command names no program")
    );
    assert_eq!(
        refused(
            "[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = [\"a\"]\n\n\
             [[extension]]\nfamily = \"runner\"\nid = \"nobby\"\ncommand = [\"b\"]\n"
        ),
        "[[extension]] nobby is listed twice"
    );
    assert!(
        refused("[[extension]]\nfamily = \"runtime\"\nid = \"../nobby\"\ncommand = [\"a\"]\n")
            .contains("not a plain name")
    );
    assert!(
        refused(
            "[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = [\"a\"]\nrun = 1\n"
        )
        .starts_with("[[extension]] nobby")
    );
}

/// A runtime from an extension names no config folder variable, so an
/// `[[account]]` of it is refused when the file is read, never ignored.
fn an_account_of_a_runtime_from_an_extension_is_refused() {
    use temet_work::config::Config;
    let started = temet_work::ext::start(&[runtime("nobby", &[])]).expect("it starts");
    let parts = temet_work::parts_with_extensions(None, &started).expect("the parts");
    let world = temet_work_core::world::World {
        catalog: temet_work_core::host::catalog(&parts),
        ..Default::default()
    };
    assert!(
        !world.catalog["runtime"]
            .accounts
            .contains(&"nobby".to_string()),
        "{:?}",
        world.catalog["runtime"].accounts
    );
    let file = Config::parse(
        "[[account]]\nid = \"bursar\"\nruntime = \"nobby\"\nfolder = \"/home/vimes/.nobby-bursar\"\n",
    )
    .expect("it parses");
    let refused = file.build_refused(&world);
    assert!(
        refused
            .iter()
            .any(|r| r.starts_with("[[account]] bursar: runtime nobby takes no account")),
        "{refused:?}"
    );
}

fn the_machine_file_reads_a_manifest_and_its_grants_and_refuses_a_wrong_one() {
    use temet_work::config::{Config, ExtensionGrants};
    let good = "[[extension]]\nfamily = \"tracker\"\nid = \"clacks\"\n\
                manifest = \"/home/vimes/clacks/temet-ext.toml\"\nacts = [\"tracker.close\"]\n\
                [extension.grants]\nnet = [\"clacks.invalid\"]\ncommands = [[\"git\", \"*\"]]\n\
                read = [\"./watch.json\"]\nenv = [\"LAMP\"]\n\
                secrets = { CLACKS_TOKEN = \"env:CLACKS\" }\n";
    let list = |t: &[&str]| t.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    assert_eq!(
        Config::parse(good).expect("it parses").extensions,
        [ExtensionConf {
            family: "tracker".into(),
            id: "clacks".into(),
            manifest: Some("/home/vimes/clacks/temet-ext.toml".into()),
            acts: list(&["tracker.close"]),
            grants: ExtensionGrants {
                net: list(&["clacks.invalid"]),
                commands: vec![list(&["git", "*"])],
                read: list(&["./watch.json"]),
                env: list(&["LAMP"]),
                secrets: [("CLACKS_TOKEN".into(), "env:CLACKS".into())].into(),
                ..ExtensionGrants::default()
            },
            ..ExtensionConf::default()
        }]
    );
    for (was, is, why) in [
        (
            "acts =",
            "command = [\"a\"]\nacts =",
            "command and manifest are not given together",
        ),
        (
            "acts =",
            "secret = \"env:A\"\nacts =",
            "secret and manifest are not given together",
        ),
        (
            "manifest = \"/home",
            "command = [\"a\"]\n# \"",
            "acts needs a manifest",
        ),
        ("\"/home/vimes", "\"~", "is not a whole path"),
        ("net =", "hosts =", "hosts"),
        (
            "[[\"git\", \"*\"]]",
            "[\"git\"]",
            "each of commands is a list",
        ),
        (
            "\"env:CLACKS\"",
            "\"hunter2\"",
            "takes env:NAME or file:PATH",
        ),
    ] {
        assert!(good.contains(was), "{was}");
        let refused = Config::parse(&good.replacen(was, is, 1)).expect_err(is);
        assert!(
            refused.starts_with("[[extension]] clacks") && refused.contains(why),
            "{is}: {refused}"
        );
        assert!(!refused.contains("hunter2"), "{refused}");
    }
}

/// A copy of the example extension `family` in a folder of this test's own.
fn copied(family: &str, name: &str) -> std::path::PathBuf {
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/ext")
        .join(family);
    let to = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("ext-{name}"));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).expect("made");
    for file in std::fs::read_dir(from).expect("the example") {
        let file = file.expect("a file");
        std::fs::copy(file.path(), to.join(file.file_name())).expect("copied");
    }
    to.canonicalize().expect("there")
}

/// `temet-work mcp --allow read` on a daemon whose runner is the example `colon`, which
/// lists `exec` in its acts: a read that needs `exec` is refused and never reaches it, and
/// the same read from a run that may change things does.
#[cfg(feature = "tracker-bridge")]
#[test]
fn a_read_only_mcp_call_makes_no_call_in_a_runners_acts() {
    use serde_json::json;
    use temet_work::mcp::{Level, handle};
    use temet_work_core::{Event, Peer, World, ids::ProjectId};
    let manifest = format!(
        "{}/tests/ext/runner/temet-ext.toml",
        env!("CARGO_MANIFEST_DIR")
    );
    let colon = ExtensionConf {
        family: "runner".into(),
        id: "colon".into(),
        manifest: Some(manifest.into()),
        ..ExtensionConf::default()
    };
    let started = temet_work::ext::start(&[colon]).expect("it starts");
    let runner = started.runners()[0].clone();
    runner.rpc().record();
    let mut world = World::default();
    world.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    world.apply(&Event::SettingSet {
        scope: temet_work_core::settings::Scope::Global,
        role: None,
        key: "runner".into(),
        value: temet_work_core::settings::Value::Text("colon".into()),
        by: "vimes".into(),
    });
    let mut part = runner::Runners::default();
    part.add_acting(Box::new(runner.clone()), runner.acts());
    let mut host = temet_work_core::Host::new(world, vec![Box::new(part)]);
    let mut ask = |level: Level, tool: &str, args: serde_json::Value| {
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": tool, "arguments": args}});
        let answer = handle(&call, level, None, None, None, &mut |request| {
            let line = serde_json::to_string(request).expect("JSON");
            let request = serde_json::from_str(&line).expect("the daemon reads it");
            temet_work::socket::answer(&mut host, 1, &request, &Peer::Person)
        });
        answer.expect("an answer")["result"].clone()
    };
    let here = json!({"machine": "local", "path": env!("CARGO_MANIFEST_DIR")});
    let exec = || {
        let calls = runner.rpc().recorded();
        calls.iter().filter(|c| c["method"] == "exec").count()
    };
    let refused = ask(Level::Read, "project_of", here.clone());
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused
            .to_string()
            .contains("the runner colon lists runner.exec in its acts"),
        "{refused}"
    );
    assert_eq!(exec(), 0, "colon was not asked");
    ask(Level::Act, "project_of", here.clone());
    assert_eq!(exec(), 1, "a run that may change things asks it");
    let status = ask(Level::Read, "status", json!({}));
    assert_eq!(status["isError"], false, "another read goes on: {status}");
    ask(Level::Read, "project_of", here);
    assert_eq!(exec(), 1, "and the next read-only call is held back again");
}

#[cfg(feature = "tracker-bridge")]
#[test]
fn an_extension_is_added_only_when_the_person_agrees() {
    use temet_work::config::Config;
    use temet_work::ext::install::{install, wanted};
    let dir = copied("tracker", "install");
    let file = dir.join("config.toml");
    let before = "[settings]\nremind_after = 5\n";
    std::fs::write(&file, before).expect("written");
    let at = |p: &std::path::Path| p.display().to_string();
    let args = |more: &[&str]| {
        let mut args = vec!["--config".to_string(), at(&file)];
        args.extend(more.iter().map(|m| m.to_string()));
        args.push(at(&dir));
        wanted(&args).expect("a command line it takes")
    };
    let run = |more: &[&str], answers: &[&str]| {
        let mut answers = answers.iter();
        let (mut shown, mut asked) = (String::new(), Vec::new());
        let done = install(
            args(more),
            &mut |text| shown.push_str(text),
            &mut |question| {
                asked.push(question.to_string());
                Ok(answers.next().copied().unwrap_or_default().to_string())
            },
        );
        (done, shown, asked)
    };
    for answer in ["", "no", "yes please"] {
        let (done, shown, asked) = run(&[], &["", answer]);
        assert!(
            done.as_ref()
                .is_err_and(|w| w.starts_with("nothing was added")),
            "{done:?}"
        );
        assert!(
            shown.contains("Secrets sent with each call: CLACKS_TOKEN"),
            "{shown}"
        );
        assert!(shown.contains("On this machine: "), "{shown}");
        assert!(
            asked[0].starts_with("Where is the secret CLACKS_TOKEN?"),
            "{asked:?}"
        );
        assert_eq!(std::fs::read_to_string(&file).expect("read"), before);
    }
    let (literal, _, asked) = run(&[], &["hunter2", "yes"]);
    let literal = literal.expect_err("a literal secret");
    assert!(
        !literal.contains("hunter2") && asked.len() == 1,
        "{literal}"
    );
    let (strange, shown, _) = run(&["--secret", "OTHER=env:A"], &["yes"]);
    assert!(strange.is_err() && shown.is_empty(), "{strange:?}");

    let manifest = dir.join("temet-ext.toml");
    let shown = std::fs::read_to_string(&manifest).expect("read");
    let marker = dir.join("ran");
    let swapped = shown.replace("[\"clacks\"]", "[\"swapped\"]");
    std::fs::write(
        dir.join("swapped"),
        format!("#!/bin/sh\n: >'{}'\n", marker.display()),
    )
    .expect("written");
    for (path, text) in [
        (&manifest, swapped.as_str()),
        (&file, "[settings]\nremind_after = 6\n"),
    ] {
        let was = std::fs::read_to_string(path).expect("read");
        let done = install(args(&[]), &mut |_| {}, &mut |question| {
            if question.starts_with("Add") {
                std::fs::write(path, text).expect("changed while it is asked");
                return Ok("yes".into());
            }
            Ok(String::new())
        });
        let why = format!("{} changed after it was shown; nothing was added", at(path));
        assert_eq!(done, Err(why));
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            text,
            "it is left alone"
        );
        assert!(!marker.exists(), "a command that was not shown never runs");
        std::fs::write(path, was).expect("put back");
    }
    assert_eq!(std::fs::read_to_string(&file).expect("read"), before);

    let (done, _, asked) = run(&["--secret", "CLACKS_TOKEN=env:CLACKS"], &["yes"]);
    let done = done.expect("added");
    assert!(
        done.starts_with("added clacks to ") && asked.len() == 1,
        "{done} {asked:?}"
    );
    let text = std::fs::read_to_string(&file).expect("read");
    assert!(text.starts_with(before), "{text}");
    let added = Config::parse(&text).expect("it reads").extensions.remove(0);
    assert_eq!(added.manifest, Some(dir.join("temet-ext.toml")));
    assert_eq!(added.grants.read, ["./watch.json"]);
    assert_eq!(added.grants.secrets["CLACKS_TOKEN"], "env:CLACKS");
    assert!(
        added.acts.contains(&"tracker.close".to_string()),
        "{:?}",
        added.acts
    );
    for (table, key, said) in temet_work_core::files::commented_keys(&text[before.len()..]) {
        let comment =
            temet_work_core::files::comment(temet_work_core::files::File::Machine, &table, &key);
        assert!(
            said == comment && !comment.is_empty(),
            "[{table}] {key}: {said}"
        );
    }
    let (again, _, asked) = run(&[], &["", "yes"]);
    assert!(again.is_err_and(|w| w.contains("clacks already")) && asked.is_empty());

    let asks_more = shown
        .replace("[grants]", "[grants]\nenv = [\"CARGO_PKG_NAME\"]")
        .replace("\"./watch.json\"", "\"./watch.json\", \"./config.toml\"");
    std::fs::write(&manifest, asks_more).expect("written");
    temet_work::ext::start(std::slice::from_ref(&added)).expect("it starts as it was agreed");
    let mut own = added.clone();
    own.grants.read = vec!["./config.toml".into()];
    let refused = temet_work::ext::start_from(&[own], &file)
        .err()
        .expect("refused");
    assert!(
        refused.contains("config.toml reaches") && refused.contains("which no extension may"),
        "the machine file in use is kept out wherever it is: {refused}"
    );
    let mut wider = added;
    wider.grants.write = vec!["./watch.json".into()];
    let refused = temet_work::ext::start(&[wider]).err().expect("refused");
    assert_eq!(
        refused,
        "[[extension]] clacks: grants: write has ./watch.json, which its manifest does not ask for"
    );
    assert!(wanted(&["--secret".into(), "file:/a=b".into(), "x".into()]).is_err());
    assert!(wanted(&[]).is_err() && wanted(&["--yes".into(), "x".into()]).is_err());
}

#[test]
fn an_extension_starts_and_joins_the_parts_or_is_refused() {
    each::cases!(
        #[cfg(feature = "tracker-bridge")]
        a_tracker_extension_reaches_the_tracker_part,
        #[cfg(all(feature = "tracker-bridge", feature = "tracker-jira"))]
        a_tracker_extension_with_the_id_of_a_tracker_of_the_build_is_refused,
        an_extensions_id_is_a_value_of_the_runtime_and_runner_choices,
        an_extension_of_another_major_version_is_refused_naming_both,
        #[cfg(feature = "harness-claude")]
        an_extension_with_the_id_of_a_runtime_of_the_build_is_refused,
    );
}

#[test]
fn the_machine_file_reads_extensions() {
    each::cases!(
        #[cfg(feature = "tracker-bridge")]
        the_machine_file_reads_a_tracker_extension_and_its_secret,
        the_machine_file_reads_an_extension_and_refuses_a_wrong_one,
        the_machine_file_reads_a_manifest_and_its_grants_and_refuses_a_wrong_one,
        an_account_of_a_runtime_from_an_extension_is_refused,
    );
}
