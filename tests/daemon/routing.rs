use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use temet_work::socket::{self, Reply};
use temet_work_core::Command as RequestCommand;
use temet_work_core::ids::AgentId;

use super::{
    CONFIG, FakeHarness, FakeTracker, fake_runner, host_running, person_file, socket_folder, world,
};

pub(super) fn an_agent_reaches_its_daemon_from_another_folder() {
    let daemon = socket_folder();
    let worktree = socket_folder();
    let relative = "temet-work/daemon.sock";
    let socket = daemon.path().join(relative);
    let listener = socket::bind(&socket).expect("launching listener");
    let requests = socket::listen_on(
        listener.try_clone().expect("listener"),
        &person_file(&socket),
    );
    let stale_socket = worktree.path().join(relative);
    let stale_listener = socket::bind(&stale_socket).expect("stale listener");
    let stale = socket::listen_on(stale_listener, &person_file(&stale_socket));
    let ssh = worktree.path().join("ssh");
    std::fs::write(&ssh, "#!/bin/sh\nexit 9\n").expect("a fake ssh");
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700)).expect("chmod");

    for (case, configured, inherited, passed) in [
        ("default", None, stale_socket.as_path(), None),
        ("relative", Some(relative), Path::new(relative), None),
        (
            "passed",
            Some("elsewhere.sock"),
            stale_socket.as_path(),
            Some(&listener),
        ),
    ] {
        let configured = temet_work_core::socket::path(
            configured.map(Into::into),
            Some(daemon.path().into()),
            None,
        );
        let path = socket::daemon_path(&configured, daemon.path(), passed).expect("listener path");
        assert_eq!(path, socket, "{case}: bound pathname");
        let mut runtimes = harness::Harnesses::default();
        runtimes.add(Box::new(FakeHarness));
        let (mut host, starts) = host_running(
            world(),
            runtimes,
            CONFIG,
            None,
            Box::new(FakeTracker {
                issues: vec![super::tracked("city/ankh", "1", 1)],
                ..FakeTracker::default()
            }),
            runner::Runners::default().local_socket(Some(&path)),
            fake_runner(),
        );
        host.advance(0).expect("starts an agent");
        let refiner_env = starts
            .lock()
            .expect("starts")
            .iter()
            .find(|start| start.labels.get("agent").map(String::as_str) == Some("refiner-1"))
            .unwrap_or_else(|| panic!("{case}: refiner-1 did not start"))
            .program
            .env
            .clone();
        let mut status = Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .arg("status")
            .current_dir(worktree.path())
            .env_clear()
            .env("HOME", worktree.path())
            .env("TEMET_WORK_SANDBOX", "1")
            .env("TEMET_WORK_DAEMON", "ssh://watch.invalid")
            .env("TEMET_WORK_SOCKET", inherited)
            .envs(refiner_env)
            .env("PATH", worktree.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("runs status");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reached = 0;
        let mut misrouted = 0;
        while status.try_wait().expect("status process").is_none() {
            if let Ok(pending) = stale.try_recv() {
                misrouted += 1;
                pending.answer(Reply::Done {
                    text: "stale daemon".into(),
                });
            }
            if let Ok(pending) = requests.recv_timeout(Duration::from_millis(5)) {
                let request = pending.request.clone();
                let reply = socket::answer(&mut host, 1, &request, &pending.peer).expect("answer");
                pending.answer(reply);
                assert_eq!(request.by, Some(AgentId::new("refiner-1")), "{case}");
                assert!(matches!(request.command, RequestCommand::Status), "{case}");
                reached += 1;
            }
            if Instant::now() >= deadline {
                let _ = status.kill();
                break;
            }
        }
        let out = status.wait_with_output().expect("status result");
        assert!(out.status.success(), "{case}: {out:?}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("Mend the clock"), "{case}: {text}");
        assert_eq!(reached, 1, "{case}: launching daemon");
        assert_eq!(misrouted, 0, "{case}: stale daemon");
        assert!(stale.try_recv().is_err(), "{case}: stale daemon");
    }
}
