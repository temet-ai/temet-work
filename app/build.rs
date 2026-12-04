//! Gives the app a build id, as the root package's build.rs gives the daemon and the CLI one:
//! the full hash of the checkout's commit, with `-dirty` when a file the app is built from
//! differs from that commit.

/// What the app is built from: a change here makes the build dirty and runs this script again.
const INPUTS: [&str; 6] = [
    "src",
    "assets",
    "Cargo.toml",
    "Cargo.lock",
    "../crates",
    "build.rs",
];

fn git(args: &[&str]) -> Option<String> {
    std::process::Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
}

fn main() {
    let id = match git(&["rev-parse", "HEAD"]).filter(|s| !s.is_empty()) {
        Some(commit) => {
            let mut status = vec!["status", "--porcelain", "--"];
            status.extend(INPUTS);
            match git(&status) {
                Some(changed) if changed.is_empty() => commit,
                _ => format!("{commit}-dirty"),
            }
        }
        None => "unknown".to_string(),
    };
    println!("cargo:rustc-env=TEMET_WORK_APP_BUILD={id}");
    for path in INPUTS {
        println!("cargo:rerun-if-changed={path}");
    }
    // A commit that changes no file still moves the checkout's head.
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]).filter(|s| !s.is_empty()) {
        println!("cargo:rerun-if-changed={head}");
    }
}
