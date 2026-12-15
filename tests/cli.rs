//! What `temet-work` answers itself, without a daemon, in every build.

use std::process::Command;

mod each;
mod short_dir;

/// The built `temet-work` with the daemon's socket pointing at nothing, and no
/// desktop, so `temet-work` alone lists the commands instead of opening a window.
fn temet_work(args: &[&str]) -> Command {
    let socket = short_dir::ShortDir::new().path().join("no-daemon.sock");
    let mut command = Command::new(env!("CARGO_BIN_EXE_temet-work"));
    command
        .args(args)
        .env("TEMET_WORK_SOCKET", socket)
        .env_remove("TEMET_WORK_DAEMON")
        .env_remove("TEMET_WORK_AGENT_TOKEN")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env("SSH_CONNECTION", "192.0.2.1 22 192.0.2.2 22");
    command
}

/// `temet-work` alone at a desktop, with `app` as the app's program, as a person.
fn at_a_desktop(app: &std::path::Path) -> Command {
    let mut command = temet_work(&[]);
    command
        .env("WAYLAND_DISPLAY", "wayland-1")
        .env_remove("SSH_CONNECTION")
        .env_remove("TEMET_WORK_AGENT")
        .env("TEMET_WORK_APP", app);
    command
}

/// A stand-in for the app that marks `ran` as it starts, then writes its own
/// process group into `opened`.
fn stand_in_app(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let app = dir.join("app");
    let opened = dir.join("opened");
    std::fs::write(
        &app,
        format!(
            "#!/bin/sh\n: > {}\nps -o pgid= -p $$ > {}.part && mv {1}.part {1}\n",
            dir.join("ran").display(),
            opened.display()
        ),
    )
    .expect("the stand-in");
    std::fs::set_permissions(&app, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("executable");
    (app, opened)
}

/// What the stand-in wrote, once it has, within a few seconds.
fn read_when_written(path: &std::path::Path) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the app was not opened"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn alone_at_a_desktop_it_opens_the_app_in_a_process_group_of_its_own() {
    let (app, opened) = stand_in_app("cli-window");
    let out = at_a_desktop(&app).output().expect("runs");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "opening the temet-work window; temet-work help lists the commands\n"
    );
    let group: u32 = read_when_written(&opened).trim().parse().expect("a group");
    let own: u32 = String::from_utf8_lossy(
        &Command::new("ps")
            .args(["-o", "pgid=", "-p", &std::process::id().to_string()])
            .output()
            .expect("ps")
            .stdout,
    )
    .trim()
    .parse()
    .expect("this test's group");
    assert_ne!(group, own, "the app left in this terminal's process group");
}

fn alone_it_lists_the_commands_to_an_agent_without_a_desktop_and_at_a_desktop_without_the_app() {
    let (app, opened) = stand_in_app("cli-no-window");
    let agent = at_a_desktop(&app)
        .env("TEMET_WORK_AGENT", "refiner-1")
        .output()
        .expect("runs");
    let no_desktop = temet_work(&[])
        .env("TEMET_WORK_APP", &app)
        .output()
        .expect("runs");
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-no-app");
    let no_app = at_a_desktop(&dir.join("nonesuch")).output().expect("runs");
    let usage = run("help").stdout;
    for (case, out) in [
        ("to an agent", agent),
        ("without a desktop", no_desktop),
        ("at a desktop without the app", no_app),
    ] {
        assert!(out.status.success(), "{case}: {out:?}");
        assert_eq!(out.stdout, usage, "{case}");
    }
    std::thread::sleep(std::time::Duration::from_millis(30));
    let ran = opened.with_file_name("ran");
    assert!(!ran.exists(), "a window was opened");
}

fn run(arg: &str) -> std::process::Output {
    temet_work(&[arg]).output().expect("runs")
}

/// Every way to make `temet-work` print without a daemon.
const PRINTING: [&[&str]; 4] = [&[], &["help"], &["parts"], &["--version"]];

fn a_gone_reader_is_a_quiet_success() {
    for args in PRINTING {
        let (reader, writer) = std::io::pipe().expect("pipe");
        drop(reader);
        let out = temet_work(args).stdout(writer).output().expect("runs");
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    }
}

#[cfg(target_os = "linux")]
fn a_full_device_is_reported_and_exits_2() {
    for args in PRINTING {
        let full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full");
        let out = temet_work(args).stdout(full).output().expect("runs");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "standard output: No space left on device (os error 28)\n",
            "{args:?}"
        );
    }
}

fn version_prints_the_version_and_build_help_lists_it_and_the_reads_and_a_wrong_command_line_exits_2()
 {
    let out = run("--version");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "temet-work {} ({})\n",
            env!("CARGO_PKG_VERSION"),
            temet_work::BUILD
        )
    );

    let out = run("help");
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines().any(|l| l.starts_with("temet-work --version")),
        "{text}"
    );
    for form in [
        "temet-work change ISSUE [PROJECT] [--by-commit|--json]",
        "temet-work docs PROJECT",
        "temet-work sessions PROJECT",
        "temet-work show PROJECT PATH --on MACHINE",
        "temet-work show PROJECT PATH [--at ISSUE|COMMIT]",
        "temet-work search PROJECT PATTERN [--at ISSUE|COMMIT]",
        "temet-work ci ISSUE",
        "temet-work database start [--port 5432] [--name temet-work-pg]",
        "temet-work database use URL",
        "temet-work database status",
    ] {
        assert!(
            text.lines().any(|l| l.starts_with(form)),
            "{form} in:\n{text}"
        );
    }
    for args in [
        &["database", "start", "--name", "../watch"][..],
        &["database", "start", "--port", "0"][..],
        &["database", "start", "--port", "65536"][..],
        &["database", "start", "--trust"][..],
        &["database", "status", "watch"][..],
        &["database", "use"][..],
        &["show"][..],
        &["ci", "watch"][..],
        &["change", "watch#12"][..],
        &["ext", "test", "--project", "night-watch"][..],
        &["ext", "test", "--project"][..],
    ] {
        let out = temet_work(args).output().expect("runs");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
    }
}

/// `temet-work ext test` on an example extension in `tests/ext/`, with the daemon's
/// socket pointing at nothing and no `hc` on `PATH`.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_test(example: &str, flags: &[&str]) -> std::process::Output {
    ext_test_with(&[], example, flags)
}

/// [`ext_test`], with `options` before the program.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_test_with(options: &[&str], example: &str, flags: &[&str]) -> std::process::Output {
    let program = format!("{}/tests/ext/{example}", env!("CARGO_MANIFEST_DIR"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let without_hc: Vec<_> = std::env::split_paths(&path)
        .filter(|dir| !dir.join("hc").exists())
        .collect();
    let mut args = vec!["ext", "test"];
    args.extend(options);
    args.push(program.as_str());
    args.extend(flags);
    temet_work(&args)
        .env("PATH", std::env::join_paths(without_hc).expect("a PATH"))
        .output()
        .expect("runs")
}

#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
#[test]
fn the_example_extensions_report_their_results_and_require_their_own_flags() {
    each::cases!(
        ext_test_passes_the_example_runtime_fails_a_broken_one_naming_the_test_and_takes_no_project_for_it,
        ext_test_passes_the_example_runner_and_takes_a_program_relative_to_the_current_folder,
        ext_test_passes_the_example_tracker_names_its_failing_check_and_needs_a_project_for_it,
    );
}

#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_test_passes_the_example_runtime_fails_a_broken_one_naming_the_test_and_takes_no_project_for_it()
 {
    let out = relative_extension("./tests/ext/runtime/nobby");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(
        said.starts_with("pass: ./tests/ext/runtime/nobby, ")
            && said.trim_end().ends_with("nobby, harness/1.0"),
        "{said}"
    );

    let out = ext_test("runtime/nobby", &["--drop-model"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim_end(),
        "fail: harness contract: the brief's model reaches the program"
    );
    let refused = ext_test("runtime/nobby", &["--protocol", "harness/2.0"]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr).trim_end(),
        "fail: extension nobby speaks harness/2.0; this build speaks harness/1"
    );

    let out = ext_test_with(&["--project", "night-watch"], "runtime/nobby", &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.starts_with("fail: --project, --writable and --secret are for a tracker; ")
            && said
                .trim_end()
                .ends_with("tests/ext/runtime/nobby is a harness extension"),
        "{said}"
    );
}

#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn relative_extension(relative: &str) -> std::process::Output {
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ext-test-home");
    std::fs::create_dir_all(&home).expect("a home folder");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let without_hc: Vec<_> = std::env::split_paths(&path)
        .filter(|dir| !dir.join("hc").exists())
        .collect();
    temet_work(&["ext", "test", relative])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("HOME", &home)
        .env("PATH", std::env::join_paths(without_hc).expect("a PATH"))
        .output()
        .expect("runs")
}

/// A program given as a path relative to the current folder is found there,
/// though the bridge starts it in the home folder, which is elsewhere here.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_test_passes_the_example_runner_and_takes_a_program_relative_to_the_current_folder() {
    let out = relative_extension("tests/ext/runner/colon");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(said.starts_with("pass: tests/ext/runner/colon, "), "{said}");
    assert!(said.trim_end().ends_with("colon, runner/1.0"), "{said}");
}

#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_test_passes_the_example_tracker_names_its_failing_check_and_needs_a_project_for_it() {
    let out = ext_test_with(
        &["--project", "night-watch", "--writable", "2"],
        "tracker/clacks",
        &[],
    );
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(
        said.starts_with("pass: ") && said.trim_end().ends_with("clacks, tracker/1.13"),
        "{said}"
    );
    let out = ext_test_with(
        &["--project", "night-watch", "--secret", "env:CARGO_PKG_NAME"],
        "tracker/clacks",
        &["--secret", env!("CARGO_PKG_NAME")],
    );
    assert!(out.status.success(), "{out:?}");

    let out = ext_test_with(
        &["--project", "night-watch"],
        "tracker/clacks",
        &["--drop-milestones"],
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim_end(),
        "fail: tracker contract: a project with open milestones lists them"
    );

    let out = ext_test("tracker/clacks", &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim_end(),
        "fail: a tracker is checked in a project: give --project NAME"
    );
}

#[test]
fn the_command_line_selects_the_desktop_or_prints_help_and_reports_io_errors() {
    each::cases!(
        alone_at_a_desktop_it_opens_the_app_in_a_process_group_of_its_own,
        alone_it_lists_the_commands_to_an_agent_without_a_desktop_and_at_a_desktop_without_the_app,
        a_gone_reader_is_a_quiet_success,
        #[cfg(target_os = "linux")]
        a_full_device_is_reported_and_exits_2,
        version_prints_the_version_and_build_help_lists_it_and_the_reads_and_a_wrong_command_line_exits_2,
    );
}
