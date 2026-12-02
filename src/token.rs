//! The token a client presents to reach the daemon over TCP (`listen` in the
//! machine file, `TEMET_WORK_DAEMON=tcp://HOST:PORT`). It lives in a file of its
//! own that only its user can read, `$XDG_CONFIG_HOME/temet-work/token`, else
//! `~/.config/temet-work/token`, holding 256 random bits as 64 hex digits.
//! `temet-work token` makes it. The daemon and the client both refuse a file
//! anyone else can read or change, naming it.
//!
//! The token proves that a client may talk to the daemon, and nothing more: the
//! traffic is not encrypted, so a TCP listener belongs on a private network such
//! as a tailnet.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The variable that gives a client the token instead of the file. It wins when
/// both are there.
pub const TOKEN_VAR: &str = "TEMET_WORK_TOKEN";

/// The token file: `$XDG_CONFIG_HOME/temet-work/token`, else
/// `$HOME/.config/temet-work/token`.
pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("temet-work")
        .join("token")
}

/// The token in the file at `path`. Refused, naming the file, when it is not
/// there (run `temet-work token`), when anyone but its user can read or change
/// it, or when it holds nothing.
pub fn read(path: &Path) -> Result<String, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "there is no token file at {}: run temet-work token to make one",
                path.display()
            ));
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mode = meta.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "the token file {} can be read or changed by others than its user (mode {mode:04o}): \
             chmod 600 {}",
            path.display(),
            path.display()
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let token = text.trim();
    if token.is_empty() {
        return Err(format!(
            "the token file {} is empty: temet-work token --new writes a new token",
            path.display()
        ));
    }
    Ok(token.to_string())
}

/// The token a client sends: [`TOKEN_VAR`] when set, else the file at
/// [`path`]. Refused when there is neither, before anything connects.
pub fn for_client() -> Result<String, String> {
    if let Some(token) = std::env::var(TOKEN_VAR)
        .ok()
        .filter(|t| !t.trim().is_empty())
    {
        return Ok(token.trim().to_string());
    }
    let path = path();
    if !path.exists() {
        return Err(format!(
            "no token to reach the daemon over TCP: set {TOKEN_VAR}, or copy the daemon's token \
             file to {} (temet-work token makes one on the daemon's machine)",
            path.display()
        ));
    }
    read(&path)
}

/// `temet-work token [--new]`: writes a new token to `path`, mode 0600, making
/// its folder. Refuses to replace a file already there unless `new`. The token
/// never leaves the file: the answer names the path.
pub fn make(path: &Path, new: bool) -> Result<String, String> {
    if !new && std::fs::symlink_metadata(path).is_ok() {
        return Err(format!(
            "{} already holds a token: temet-work token --new replaces it, after which every \
             client needs the new one",
            path.display()
        ));
    }
    let dir = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let token = random_hex()?;
    // Written whole beside it, then renamed over it, so a reader never sees half
    // a token or a file open to others.
    let part = dir.join(".token.new");
    let _ = std::fs::remove_file(&part);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)
        .and_then(|mut f| {
            // The mode a umask cannot widen, set again in case one narrowed it.
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            writeln!(f, "{token}")?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&part, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(if new {
        format!(
            "a new token is in {}; the old one no longer opens a connection, so give each client \
             the new one",
            path.display()
        )
    } else {
        format!(
            "the token is in {}; give it to each client in its own token file or in {TOKEN_VAR}",
            path.display()
        )
    })
}

/// 256 random bits as 64 lowercase hex digits.
fn random_hex() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(temet_work_core::sender::Digest::from_bytes(&bytes).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/tmp/token-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_made_token_is_64_hex_digits_only_its_user_reads_and_a_second_make_is_refused() {
        let dir = dir("make");
        let path = dir.join("temet-work/token");
        let said = make(&path, false).expect("made");
        assert!(said.contains(&path.display().to_string()), "{said}");
        let token = read(&path).expect("read");
        assert!(!said.contains(&token), "the path, not the value: {said}");
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()), "{token}");
        let mode = std::fs::metadata(&path).expect("there").mode() & 0o777;
        assert_eq!(mode, 0o600);
        let e = make(&path, false).expect_err("refused");
        assert!(e.contains("--new"), "{e}");
        assert_eq!(read(&path).expect("kept"), token);
        make(&path, true).expect("replaced");
        assert_ne!(read(&path).expect("read"), token);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_others_can_read_is_refused_naming_it_and_a_missing_one_says_to_make_it() {
        let dir = dir("open");
        let path = dir.join("token");
        let e = read(&path).expect_err("missing");
        assert!(
            e.contains(&path.display().to_string()) && e.contains("run temet-work token"),
            "{e}"
        );
        make(&path, false).expect("made");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let e = read(&path).expect_err("refused");
        assert!(
            e.contains(&path.display().to_string()) && e.contains("0644"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
