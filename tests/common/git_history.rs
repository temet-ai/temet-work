use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

pub const MERGED_MS: u64 = 1_795_168_800_000;

/// One commit of a `git fast-import` stream: `mark` on `branch`, after
/// `from`'s mark when it has one, writing `files` with `message`.
pub fn commit(
    stream: &mut String,
    mark: usize,
    branch: &str,
    from: Option<usize>,
    message: &str,
    files: &[(&str, &str)],
) {
    let at = MERGED_MS / 1_000 + mark as u64;
    stream.push_str(&format!(
        "commit {branch}\nmark :{mark}\n\
         committer Sam Vimes <vimes@example.com> {at} +0000\n\
         data {}\n{message}\n",
        message.len() + 1
    ));
    if let Some(from) = from {
        stream.push_str(&format!("from :{from}\n"));
    }
    for (path, text) in files {
        stream.push_str(&format!(
            "M 100644 inline {path}\ndata {}\n{text}\n",
            text.len()
        ));
    }
}

/// A bare repository with the stream's refs, returning the commit id for each mark.
pub fn bare(origin: &Path, stream: &str) -> BTreeMap<usize, String> {
    let init = Command::new("git")
        .args(["init", "--quiet", "--bare", "-b", "main"])
        .arg(origin)
        .output()
        .expect("git init runs");
    assert!(init.status.success(), "{init:?}");
    let exported = origin.join("marks");
    let mut import = Command::new("git")
        .arg("-C")
        .arg(origin)
        .args(["fast-import", "--quiet"])
        .arg(format!("--export-marks={}", exported.display()))
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("git fast-import runs");
    std::io::Write::write_all(
        &mut import.stdin.take().expect("its input"),
        stream.as_bytes(),
    )
    .expect("the stream");
    assert!(import.wait().expect("it ends").success(), "git fast-import");
    std::fs::read_to_string(&exported)
        .expect("the marks")
        .lines()
        .filter_map(|l| {
            let (mark, id) = l.split_once(' ')?;
            Some((mark.trim_start_matches(':').parse().ok()?, id.to_string()))
        })
        .collect()
}
