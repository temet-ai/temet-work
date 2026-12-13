use rustix::fs::{Mode, OFlags, openat};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FILE_BYTES: usize = 128 * 1024;

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("git")
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.fsmonitor=false", "--literal-pathspecs"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "cannot start git")?;
    let mut out = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut out);
    if read.is_err() || out.len() > 1024 * 1024 {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Git listing failed or exceeded 1 MiB".into());
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err("cannot read checkout metadata".into());
    }
    Ok(out)
}

pub(super) fn allowed(path: &str) -> bool {
    matches!(path, "CLAUDE.md" | "CLAUDE.local.md")
        || (path.starts_with(".claude/rules/")
            && path.split('/').all(|s| !matches!(s, "" | "." | "..")))
}

fn open_text(root: &File, path: &str) -> Result<Option<String>, String> {
    if !allowed(path) {
        return Ok(None);
    }
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let mut dir = root.try_clone().map_err(|e| e.to_string())?;
    let mut parts = path.split('/').peekable();
    while let Some(name) = parts.next() {
        let mode = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        match openat(&dir, name, mode, Mode::empty()) {
            Ok(fd) => dir = File::from(fd),
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        }
    }
    let meta = dir.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > FILE_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    dir.take(FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8(bytes)
        .ok()
        .filter(|s| s.len() <= FILE_BYTES && !s.contains('\0')))
}

fn ignored(root: &Path) -> Result<BTreeSet<String>, String> {
    if git(root, &["rev-parse", "--show-prefix"])? != b"\n" {
        return Err("configured folder is not a checkout root".into());
    }
    let names = git(
        root,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--",
            "CLAUDE.md",
            "CLAUDE.local.md",
            ".claude/rules/",
        ],
    )?;
    names
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|name| {
            String::from_utf8(name.into()).map_err(|_| "invalid instruction path".to_owned())
        })
        .filter(|p| p.as_ref().is_ok_and(|p| allowed(p)) || p.is_err())
        .collect()
}

pub(super) fn documents(root: &Path, requested: Option<&str>) -> Result<super::Files, String> {
    let mut files = super::Files::default();
    let unavailable = "expected a listed ignored, untracked text instruction";
    if requested.is_some_and(|p| !allowed(p)) {
        return Err(unavailable.into());
    }
    if requested.is_none() && !root.try_exists().map_err(|e| e.to_string())? {
        return Ok(files);
    }
    let dir = File::from(
        rustix::fs::open(
            root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| "cannot open project checkout")?,
    );
    let names = ignored(root)?;
    if let Some(path) = requested {
        if !names.iter().take(256).any(|p| p == path) {
            return Err(unavailable.into());
        }
        let content = open_text(&dir, path)?.ok_or(unavailable)?;
        if !ignored(root)?.contains(path) {
            return Err(unavailable.into());
        }
        files.content = Some(content);
    } else {
        for (index, path) in names.into_iter().enumerate() {
            if index >= 256 {
                files.errors.push("instruction list truncated".into());
                break;
            }
            match open_text(&dir, &path) {
                Ok(Some(_)) => files.paths.push(path),
                Ok(None) => (),
                Err(_) => files.errors.push(format!("could not read {path}")),
            }
        }
        if files.paths.is_empty() && !files.errors.is_empty() {
            return Err(files.errors.join(", "));
        }
    }
    Ok(files)
}

pub(super) fn roots(checkouts: &[PathBuf], paths: &mut BTreeSet<PathBuf>) -> Vec<String> {
    let mut errors = Vec::new();
    for root in checkouts {
        if matches!(root.try_exists(), Ok(false)) {
            continue;
        }
        if !git(root, &["rev-parse", "--show-prefix"]).is_ok_and(|prefix| prefix == b"\n") {
            errors.push(format!("cannot identify checkout {}", root.display()));
            continue;
        }
        let Ok(list) = git(root, &["worktree", "list", "--porcelain", "-z"]) else {
            errors.push(format!("cannot list worktrees of {}", root.display()));
            continue;
        };
        for entry in list.split(|b| *b == 0) {
            if let Some(path) = entry.strip_prefix(b"worktree ") {
                match std::str::from_utf8(path) {
                    Ok(s) if paths.len() < 2048 => {
                        paths.insert(s.into());
                    }
                    _ => {
                        errors.push("worktree list incomplete".into());
                        break;
                    }
                }
            }
        }
    }
    errors
}
