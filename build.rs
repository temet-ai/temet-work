//! Gives the binaries a build id: the full hash of the checkout's commit, with
//! `-dirty` when a file the binaries are built from differs from that commit.
//! The daemon's socket answers with it, and a relay to another machine passes
//! it on, so two checkouts of one commit give the same id: a short hash can be
//! longer in one clone, and a changed file the build never reads, such as
//! `.temet/flow.toml`, is no reason to refuse a client.

/// What the binaries are built from: a change here makes the build dirty and
/// runs this script again.
const INPUTS: [&str; 6] = [
    "src",
    "crates",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo",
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
    println!("cargo:rustc-env=TEMET_WORK_BUILD={id}");
    // Without a rerun-if line, cargo reruns this when any file in the package
    // changes; a commit that changes no file moves a ref, which is caught below.
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs");
    println!("cargo:rerun-if-changed=.git/packed-refs");
    for path in INPUTS {
        println!("cargo:rerun-if-changed={path}");
    }
}
