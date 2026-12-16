use super::*;
use std::fs;
use std::os::unix::fs::MetadataExt;

#[test]
fn database_start_provisions_once() {
    assert_eq!(settings(&[]), Ok(("temet-work-pg", 5432)));
    assert_eq!(
        settings(&[
            "--name".into(),
            "watch".into(),
            "--port".into(),
            "5544".into()
        ]),
        Ok(("watch", 5544))
    );
    std::thread::scope(|lanes| {
        for cases in [
            &["new", "conflict", "inspect", "busy", "probe"][..],
            &[
                "stopped",
                "podman",
                "timeout",
                "lost",
                "bootstrap",
                "selected",
            ],
        ] {
            lanes.spawn(move || provisions_once(cases));
        }
    });
}

/// Starts a database in a folder of its own for each of `cases`, the engines faked.
fn provisions_once(cases: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "target/tmp/database-start-{}-{}",
        std::process::id(),
        cases[0]
    ));
    let _ = fs::remove_dir_all(&root);
    for &case in cases {
        let dir = root.join(case);
        let path = dir.join("temet-work/database");
        let role = dir.join("temet-work/postgres/watch/temet_work");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if matches!(case, "stopped" | "conflict" | "lost") {
            fs::write(dir.join("running"), "false").unwrap();
        }
        if case == "selected" {
            token::stage(&path, b"postgres://localhost/watch\n")
                .unwrap()
                .place(false)
                .unwrap();
        }
        let calls = || fs::read_to_string(dir.join("calls")).unwrap();
        let count = |line: &str| calls().lines().filter(|call| *call == line).count();
        let mut probes = 0;
        let mut start = || {
            let mut bash = Command::new("bash");
            bash.args(["-c", include_str!("../fake.sh")])
                .current_dir(&dir)
                .env("XDG_CONFIG_HOME", &dir)
                .env("CASE", case)
                .env(
                    "AUTH",
                    if case == "conflict" {
                        "trust"
                    } else {
                        "password"
                    },
                );
            provision(&path, "watch", 5544, bash, |options| {
                probes += 1;
                assert_eq!(count("bootstrap"), probes, "{case}");
                assert_eq!(options.get_username(), "temet_work");
                assert_eq!(options.get_port(), 5544);
                assert_eq!(path.exists(), case == "selected" || probes > 1, "{case}");
                case != "probe"
            })
        };
        let result = start();
        let success = matches!(case, "new" | "stopped" | "podman" | "selected");
        assert_eq!(result.is_ok(), success, "{case} {result:?} {}", calls());
        assert!(!format!("{result:?}").contains("WatchSecret"));
        assert_eq!(path.exists(), success, "{case}");
        let engine = if case == "podman" { "podman" } else { "docker" };
        let n = |call: &str| count(&format!("{engine} {call}"));
        let inspected = !matches!(case, "inspect" | "conflict");
        assert_eq!(n("container"), 1, "{case}");
        assert_eq!(count("docker info"), 1, "{case}");
        assert_eq!(
            count("podman info"),
            usize::from(case == "podman"),
            "{case}"
        );
        assert_eq!(
            n("start"),
            usize::from(matches!(case, "stopped" | "lost")),
            "{case}"
        );
        assert_eq!(
            n("run"),
            usize::from(inspected && !matches!(case, "stopped" | "lost")),
            "{case}"
        );
        assert_eq!(n("rm"), usize::from(case == "busy"), "{case}");
        let reached = inspected && case != "busy";
        let waits = if case == "timeout" {
            119
        } else {
            usize::from(reached)
        };
        assert_eq!(count("sleep 0.25"), waits, "{case}");
        assert_eq!(
            n("exec watch pg_isready -q -t 1 -U postgres -h 127.0.0.1"),
            waits + usize::from(reached),
            "{case}"
        );
        assert_eq!(
            count("bootstrap"),
            usize::from(success || matches!(case, "bootstrap" | "probe")),
            "{case}"
        );
        if matches!(case, "busy" | "timeout" | "lost" | "conflict") {
            assert!(!role.exists(), "{case}");
            assert_eq!(dir.join("running").exists(), case != "busy", "{case}");
        }
        if case == "selected" {
            assert!(result.unwrap().contains("Kept"));
            assert_eq!(fs::read(&path).unwrap(), b"postgres://localhost/watch\n");
        }
        if case == "new" {
            assert!(calls().contains("docker run -d --name watch --restart unless-stopped -p 127.0.0.1:5544:5432 -v watch-data:/var/lib/postgresql -e POSTGRES_PASSWORD postgres:19@sha256:4ea94de574c17f0372722806c949757050fbb1cd7648410fe45d6bba275cc00e -c shared_preload_libraries=pg_stat_statements -c max_connections=300"));
            for file in [&path, &role, &role.with_file_name("temet_work_read")] {
                assert_eq!(fs::metadata(file).unwrap().mode() & 0o777, 0o600);
            }
            let inode = fs::metadata(&path).unwrap().ino();
            let password = fs::read_to_string(&role).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                format!(
                    "postgres://temet_work:{}@127.0.0.1:5544/temet_work\n",
                    password.trim()
                )
            );
            assert!(start().unwrap().contains("Kept"));
            assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
            assert_eq!(fs::read_to_string(&role).unwrap(), password);
            assert_eq!(
                (n("info"), n("container"), n("run"), n("start")),
                (2, 2, 1, 0)
            );
            assert_eq!(
                (count("roles"), count("bootstrap"), count("sleep 0.25")),
                (1, 2, 1)
            );
            assert_eq!(n("exec"), 6);
        }
        assert_eq!(
            probes,
            usize::from(success || case == "probe") + usize::from(case == "new"),
            "{case}"
        );
    }
    fs::remove_dir_all(root).unwrap();
}
