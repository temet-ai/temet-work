//! The tracker bridge against the example tracker in `tests/ext/tracker`:
//! `clacks`, Python 3 with the standard library only, which serves its
//! projects from a JSON file. The tracker contract through the bridge is run
//! by the conformance crate (`crates/conformance/tests/bridge.rs`).

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use tracker::{Call, Tracker, TrackerError};

fn example(path: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/ext")
        .join(path)
        .to_string_lossy()
        .into_owned()
}

fn clacks(flags: &[&str]) -> Vec<String> {
    let mut command = vec![example("tracker/clacks")];
    command.extend(flags.iter().map(|f| f.to_string()));
    command
}

/// A bridged tracker's call, to its end: each does its work when first
/// polled, so one poll gives the answer.
fn now<T>(call: Call<'_, T>) -> Result<T, TrackerError> {
    match pin!(call).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(answer) => answer,
        Poll::Pending => panic!("a bridged call answers when first polled"),
    }
}

/// A folder of this test's own, empty.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("clacks-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// A copy of the example's `watch.json` in `dir`, which `clacks --file`
/// writes back to.
fn watch_json(dir: &Path) -> PathBuf {
    let copy = dir.join("watch.json");
    std::fs::copy(example("tracker/watch.json"), &copy).expect("copied");
    copy
}

/// A file only its owner may read, holding `token`.
fn token_file(dir: &Path, token: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("clacks-token");
    std::fs::write(&path, format!("{token}\n")).expect("written");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
    path
}

#[test]
fn a_bridged_tracker_lists_issues_and_closes_one() {
    let dir = folder("close");
    let file = watch_json(&dir);
    let clacks =
        bridge::tracker::start("clacks", clacks(&["--file", &file.to_string_lossy()]), None)
            .expect("clacks starts");
    assert_eq!(clacks.id(), "clacks");
    assert!(clacks.blocks());
    let open = now(clacks.issues("night-watch")).expect("issues");
    let listed: Vec<(&str, &str)> = open
        .iter()
        .map(|i| (i.key.as_str(), i.title.as_str()))
        .collect();
    assert_eq!(listed, [("1", "Mend the clock"), ("2", "Feed Errol")]);
    assert_eq!(open[1].depends_on, ["1"]);
    let milestones = now(clacks.milestones("night-watch")).expect("milestones");
    assert_eq!(milestones[0].title, "Hogswatch");
    assert_eq!(milestones[0].due.as_deref(), Some("2026-12-24"));
    now(clacks.close("night-watch", "1")).expect("closed");
    assert_eq!(now(clacks.closed("night-watch", "1")), Ok(true));
    let written = std::fs::read_to_string(&file).expect("the file");
    let data: serde_json::Value = serde_json::from_str(&written).expect("JSON");
    assert_eq!(data["projects"]["night-watch"]["issues"][0]["closed"], true);
    assert_eq!(
        now(clacks.closed("night-watch", "999")),
        Err(TrackerError::NotFound("no issue 999".into()))
    );
}

#[test]
fn a_bridged_tracker_reads_one_issue_and_asks_none_of_a_program_before_tracker_1_1() {
    let current = bridge::tracker::start("clacks", clacks(&[]), None).expect("clacks starts");
    let closed = now(current.issue("night-watch", "3"))
        .expect("read")
        .expect("an issue");
    assert_eq!((closed.key.as_str(), closed.closed), ("3", true));
    assert_eq!(now(current.issue("night-watch", "999")), Ok(None));
    let older = bridge::tracker::start("clacks", clacks(&["--protocol", "tracker/1.0"]), None)
        .expect("clacks starts");
    assert_eq!(
        now(older.issue("night-watch", "3")),
        Err(TrackerError::Other(
            "extension clacks speaks tracker/1.0, which reads no single issue; tracker/1.1 \
             added it"
                .into()
        ))
    );
}

#[test]
fn a_bridged_tracker_links_a_blocker_and_asks_none_of_a_program_before_tracker_1_2() {
    let current = bridge::tracker::start("clacks", clacks(&[]), None).expect("clacks starts");
    assert!(current.links());
    now(current.block("night-watch", "1", "3")).expect("linked");
    let one = now(current.issue("night-watch", "1"))
        .expect("read")
        .expect("an issue");
    assert_eq!(one.depends_on, ["3"]);
    assert_eq!(
        now(current.block("night-watch", "999", "1")),
        Err(TrackerError::NotFound("no issue 999".into()))
    );
    let older = bridge::tracker::start("clacks", clacks(&["--protocol", "tracker/1.1"]), None)
        .expect("clacks starts");
    assert!(!older.links());
    assert_eq!(
        now(older.block("night-watch", "1", "3")),
        Err(TrackerError::Other(
            "extension clacks speaks tracker/1.1, which cannot link an issue as blocked by \
             another; tracker/1.2 added it"
                .into()
        ))
    );
}

#[test]
fn addresses_never_call_the_program() {
    let clacks = bridge::tracker::start("clacks", clacks(&[]), None).expect("clacks starts");
    clacks.rpc().record();
    assert_eq!(clacks.address("night-watch"), None);
    assert_eq!(clacks.issue_address("night-watch"), None);
    assert!(clacks.rpc().recorded().is_empty(), "no call before a read");
    now(clacks.issues("night-watch")).expect("issues");
    let after_read = clacks.rpc().recorded().len();
    assert_eq!(
        clacks.address("night-watch").as_deref(),
        Some("https://clacks.invalid/night-watch")
    );
    assert_eq!(
        clacks.issue_address("night-watch").as_deref(),
        Some("https://clacks.invalid/night-watch/issues/{}")
    );
    assert_eq!(
        clacks.rpc().recorded().len(),
        after_read,
        "the addresses were kept"
    );
    now(clacks.milestones("night-watch")).expect("milestones");
    let methods: Vec<String> = clacks
        .rpc()
        .recorded()
        .iter()
        .map(|c| c["method"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        methods,
        ["address", "issue_address", "issues", "milestones"]
    );
}

#[test]
fn a_tracker_call_after_the_program_exits_starts_it_again() {
    // discover, then it exits.
    let clacks =
        bridge::tracker::start("clacks", clacks(&["--exit-after", "1"]), None).expect("starts");
    let deadline = Instant::now() + Duration::from_secs(5);
    while clacks.rpc().running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!clacks.rpc().running(), "clacks exited");
    assert_eq!(clacks.rpc().exits(), 1);
    assert_eq!(now(clacks.closed("night-watch", "1")), Ok(false));
    assert_eq!(clacks.rpc().generation(), 2, "a second child answered");
}

#[test]
fn another_family_is_refused() {
    let refused = bridge::tracker::start("nobby", vec![example("runtime/nobby")], None)
        .err()
        .expect("refused");
    assert!(
        refused.contains("extension nobby is a harness extension speaking harness/1.0")
            && refused.contains("configured as a tracker extension"),
        "{refused}"
    );
}

#[test]
fn the_secret_is_sent_with_each_call_and_read_again() {
    let dir = folder("secret");
    let token = token_file(&dir, "octarine", 0o600);
    let reference = format!("file:{}", token.display());
    let clacks = bridge::tracker::start(
        "clacks",
        clacks(&["--secret", "octarine"]),
        Some(reference.clone()),
    )
    .expect("clacks starts");
    clacks.rpc().record();
    assert_eq!(now(clacks.closed("night-watch", "1")), Ok(false));
    std::fs::write(&token, "octavo\n").expect("a new token");
    assert_eq!(
        now(clacks.closed("night-watch", "1")),
        Err(TrackerError::Denied("the token was refused".into())),
        "the file is read again at the next call"
    );
    let recorded = serde_json::to_string(&clacks.rpc().recorded()).expect("JSON");
    assert!(
        !recorded.contains("octarine") && !recorded.contains("octavo"),
        "a recording holds no secret: {recorded}"
    );
}

#[test]
fn a_secret_file_others_may_read_is_refused() {
    let dir = folder("open-secret");
    let token = token_file(&dir, "octarine", 0o644);
    let clacks = bridge::tracker::start(
        "clacks",
        clacks(&["--secret", "octarine"]),
        Some(format!("file:{}", token.display())),
    )
    .expect("clacks starts");
    let Err(TrackerError::Denied(why)) = now(clacks.closed("night-watch", "1")) else {
        panic!("not refused");
    };
    assert!(
        why.contains(&token.display().to_string())
            && why.contains("others than its owner")
            && !why.contains("octarine"),
        "{why}"
    );
}

#[test]
fn the_child_has_no_secret_in_its_environment() {
    // A variable cargo sets for this test, which the bridge does not pass on.
    assert_eq!(std::env::var("CARGO_PKG_NAME").as_deref(), Ok("bridge"));
    let clacks = bridge::tracker::start(
        "clacks",
        clacks(&["--secret", "bridge", "--print-env"]),
        Some("env:CARGO_PKG_NAME".into()),
    )
    .expect("clacks starts");
    // clacks answers only when the value reached it in _meta.secret.
    let open = now(clacks.issues("night-watch")).expect("the secret reached clacks");
    let names: Vec<&str> = open[0].title.split(' ').collect();
    assert!(names.contains(&"PATH"), "{names:?}");
    assert!(!names.contains(&"CARGO_PKG_NAME"), "{names:?}");
    assert!(!names.iter().any(|n| n.starts_with("CARGO")), "{names:?}");
}

#[test]
fn what_the_extension_sends_back_has_no_secret() {
    let dir = folder("leak");
    let token = token_file(&dir, "octarine", 0o600);
    let reference = format!("file:{}", token.display());
    let clacks = bridge::tracker::start(
        "clacks",
        clacks(&["--secret", "octarine", "--leak"]),
        Some(reference),
    )
    .expect("clacks starts");
    let open = now(clacks.issues("night-watch")).expect("issues");
    assert_eq!(open[0].title, "Mend the clock ([secret])");
    std::fs::write(&token, "octavo\n").expect("a new token");
    assert_eq!(
        now(clacks.issues("night-watch")),
        Err(TrackerError::Denied(
            "the token [secret] was refused".into()
        ))
    );
}
