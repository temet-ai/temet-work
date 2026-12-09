//! Runtimes, runners and trackers from outside the repository, as the machine file's
//! `[[extension]]` entries start them from the examples in `tests/ext/`; one the
//! build cannot speak is refused before anything runs.

#![cfg(all(feature = "harness-bridge", feature = "runner-bridge"))]

mod each;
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
        secret: None,
    }
}

fn runner(id: &str) -> ExtensionConf {
    ExtensionConf {
        family: "runner".into(),
        id: id.into(),
        command: example("runner/colon", &[]),
        secret: None,
    }
}

#[cfg(feature = "tracker-bridge")]
fn tracker(id: &str) -> ExtensionConf {
    ExtensionConf {
        family: "tracker".into(),
        id: id.into(),
        command: example("tracker/clacks", &[]),
        secret: None,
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
            secret: None,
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
        an_account_of_a_runtime_from_an_extension_is_refused,
    );
}
