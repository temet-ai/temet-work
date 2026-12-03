//! Runtimes and runners from outside the repository, as the machine file's
//! `[[extension]]` entries start them: their ids become values of the
//! `runtime` and `runner` settings, and one the build cannot speak is refused
//! before anything runs. The examples are `tests/ext/runtime/nobby` and
//! `tests/ext/runner/colon`.

#![cfg(all(feature = "harness-bridge", feature = "runner-bridge"))]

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
    }
}

fn runner(id: &str) -> ExtensionConf {
    ExtensionConf {
        family: "runner".into(),
        id: id.into(),
        command: example("runner/colon", &[]),
    }
}

#[test]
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

#[test]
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
#[test]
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

#[test]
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
        }]
    );
    let refused = |text: &str| {
        Config::parse(text)
            .err()
            .unwrap_or_else(|| panic!("not refused: {text}"))
    };
    assert_eq!(
        refused("[[extension]]\nfamily = \"tracker\"\nid = \"nobby\"\ncommand = [\"nobby\"]\n"),
        "[[extension]] nobby family is runtime or runner, not \"tracker\""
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
#[test]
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
