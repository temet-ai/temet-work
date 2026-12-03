//! The daemon's two tokens, each in a file of its own that only its user can
//! read, holding 256 random bits as 64 hex digits.
//!
//! The TCP token (`$XDG_CONFIG_HOME/temet-work/token`, else
//! `~/.config/temet-work/token`) is what a client presents to reach the daemon
//! over TCP (`listen` in the machine file, `TEMET_WORK_DAEMON=tcp://HOST:PORT`).
//! It proves that a client may talk to the daemon, and nothing more: the traffic
//! is not encrypted, so a TCP listener belongs on a private network such as a
//! tailnet. `temet-work token` makes it.
//!
//! The person token (`$XDG_CONFIG_HOME/temet-work/person-token`) is what makes a
//! request a person's: a command that changes something and names no agent is
//! refused without it ([`temet_work_core::sender`]), on every transport. The
//! daemon makes it at start when it is missing and reads it again for each
//! request that carries one; `temet-work token --person` makes it too.
//!
//! The daemon and the client both refuse a file anyone else can read or change,
//! naming it.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use temet_work_core::launch::{AGENT_VAR, PERSON_VAR, SECRET_VAR};
use temet_work_core::sender::Digest;

/// The variable that gives a client the TCP token instead of the file. It wins
/// when both are there.
pub const TOKEN_VAR: &str = "TEMET_WORK_TOKEN";

/// The SHA-256 digest of a secret or a token, the form the daemon compares.
pub fn digest(secret: &str) -> Digest {
    use sha2::Digest as _;
    Digest::from_bytes(&sha2::Sha256::digest(secret.as_bytes()))
}

/// Which of the two tokens a file holds, for what its messages say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The token a TCP client presents.
    Tcp,
    /// The token that makes a request a person's.
    Person,
}

impl Kind {
    fn file(self) -> &'static str {
        match self {
            Self::Tcp => "token file",
            Self::Person => "person-token file",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Tcp => "temet-work token",
            Self::Person => "temet-work token --person",
        }
    }
}

/// The TCP token file: `$XDG_CONFIG_HOME/temet-work/token`, else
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

/// The person-token file, by the core's rule
/// ([`temet_work_core::launch::person_token_path`]) over this process's
/// environment.
pub fn person_path() -> PathBuf {
    temet_work_core::launch::person_token_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The TCP token in the file at `path`. Refused, naming the file, when it is
/// not there (run `temet-work token`), when anyone but its user can read or
/// change it, or when it holds nothing.
pub fn read(path: &Path) -> Result<String, String> {
    read_as(path, Kind::Tcp)
}

/// The token in the file at `path`, refused as [`read`] says, with messages
/// for `kind`.
pub fn read_as(path: &Path, kind: Kind) -> Result<String, String> {
    let (file, command) = (kind.file(), kind.command());
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "there is no {file} at {}: run {command} to make one",
                path.display()
            ));
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mode = meta.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "the {file} {} can be read or changed by others than its user (mode {mode:04o}): \
             chmod 600 {}",
            path.display(),
            path.display()
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let token = text.trim();
    if token.is_empty() {
        return Err(format!(
            "the {file} {} is empty: {command} --new writes a new token",
            path.display()
        ));
    }
    Ok(token.to_string())
}

/// The token a TCP client sends: [`TOKEN_VAR`] when set, else the file at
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

/// What the command line knows about where it runs, for
/// [`person_for_client`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shell {
    /// [`AGENT_VAR`] or [`SECRET_VAR`] is set and not empty, or the request
    /// names an agent.
    pub agent: bool,
    /// [`PERSON_VAR`] as set, empty included; `None` when unset.
    pub person: Option<String>,
    /// Standard input is a terminal.
    pub terminal: bool,
}

impl Shell {
    /// This process's own: its environment and standard input, for a request
    /// that names an agent or not.
    pub fn here(names_agent: bool) -> Self {
        use std::io::IsTerminal;
        let set = |name| std::env::var(name).is_ok_and(|v| !v.is_empty());
        Self {
            agent: names_agent || set(AGENT_VAR) || set(SECRET_VAR),
            person: std::env::var(PERSON_VAR).ok(),
            terminal: std::io::stdin().is_terminal(),
        }
    }
}

/// The person token the command line sends, decided without reading any other
/// process: none in an agent's shell ([`Shell::agent`]), since a request is an
/// agent's or a person's and never both; [`PERSON_VAR`] when it is set and not
/// empty; none, and no file read, when it is set and empty, as the runner
/// leaves it in every agent's environment; else the file through `read` when
/// standard input is a terminal; else none. `Err` is why the file could not be
/// read, for the command line to say when the daemon refuses the request.
pub fn person_for_client(
    shell: &Shell,
    read: impl FnOnce() -> Result<String, String>,
) -> Result<Option<String>, String> {
    if shell.agent {
        return Ok(None);
    }
    match shell.person.as_deref().map(str::trim) {
        Some("") => Ok(None),
        Some(token) => Ok(Some(token.to_string())),
        None if shell.terminal => read().map(Some),
        None => Ok(None),
    }
}

/// [`person_for_client`] for the MCP server, which reads no file: the
/// variable alone, outside an agent's shell.
pub fn person_for_mcp(shell: &Shell) -> Option<String> {
    let shell = Shell {
        terminal: false,
        ..shell.clone()
    };
    person_for_client(&shell, || Err(String::new())).unwrap_or_default()
}

/// What [`write`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wrote {
    /// The file holds a new token.
    Made,
    /// A file was already there, and was left as it is.
    There,
}

/// Writes a new token to `path`, mode 0600, making its folder. It is written
/// whole to a file of its own beside `path` first. With `replace` that file is
/// renamed over `path`; without, it is hard-linked to `path`, which fails when
/// anything is there, so of two writers at once only the first makes the file
/// and both then read the one token.
fn write(path: &Path, replace: bool) -> Result<Wrote, String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let token = random_hex()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let part = dir.join(format!(
        ".{name}.{}.{}",
        std::process::id(),
        &random_hex()?[..16]
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)
        .and_then(|mut f| {
            // The mode a umask cannot widen, set again in case one narrowed it.
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            writeln!(f, "{token}")?;
            // On disk before it is placed, so a crash leaves no empty token
            // file. Under `TEMET_WORK_SANDBOX`, which the tests run with
            // (`.cargo/config.toml`), it is not flushed: no test checks what
            // a crash leaves, and the flushes were much of their time.
            if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
                Ok(())
            } else {
                f.sync_all()
            }
        });
    let placed = written.and_then(|()| {
        if replace {
            std::fs::rename(&part, path)
        } else {
            std::fs::hard_link(&part, path)
        }
    });
    let _ = std::fs::remove_file(&part);
    match placed {
        Ok(()) => Ok(Wrote::Made),
        Err(e) if !replace && e.kind() == std::io::ErrorKind::AlreadyExists => Ok(Wrote::There),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `temet-work token [--new]`: writes a new TCP token to `path`, mode 0600,
/// making its folder. Refuses to replace a file already there unless `new`. The
/// token never leaves the file: the answer names the path.
pub fn make(path: &Path, new: bool) -> Result<String, String> {
    if write(path, new)? == Wrote::There {
        return Err(format!(
            "{} already holds a token: temet-work token --new replaces it, after which every \
             client needs the new one",
            path.display()
        ));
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

/// `temet-work token --person [--new]`: writes a new person token to `path`
/// as [`make`] does. The daemon reads the file for each request, so a new one
/// counts from the next request.
pub fn make_person(path: &Path, new: bool) -> Result<String, String> {
    if write(path, new)? == Wrote::There {
        return Err(format!(
            "{} already holds a person token: temet-work token --person --new replaces it, \
             after which each copy of it on another machine needs the new one",
            path.display()
        ));
    }
    Ok(if new {
        format!(
            "a new person token is in {}; the old one no longer makes a request a person's, so \
             copy the file again to each machine where you run person commands",
            path.display()
        )
    } else {
        format!(
            "the person token is in {}; copy it only to machines where you, not only agents, run \
             commands",
            path.display()
        )
    })
}

/// The daemon's step at start: makes the person-token file at `path` when it
/// is missing, and never replaces one. True when it made it. `Err` when it
/// cannot make it, or when the one there cannot be used ([`read_as`]).
pub fn ensure(path: &Path) -> Result<bool, String> {
    let made = write(path, false)? == Wrote::Made;
    read_as(path, Kind::Person).map(|_| made)
}

/// 256 random bits as 64 lowercase hex digits.
fn random_hex() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(Digest::from_bytes(&bytes).0)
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

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).expect("there").mode() & 0o777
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
        assert_eq!(mode(&path), 0o600);
        let e = make(&path, false).expect_err("refused");
        assert!(e.contains("--new"), "{e}");
        assert_eq!(read(&path).expect("kept"), token);
        make(&path, true).expect("replaced");
        assert_ne!(read(&path).expect("read"), token);
        // Nothing is left beside it.
        let left: Vec<_> = std::fs::read_dir(path.parent().expect("dir"))
            .expect("dir")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, [std::ffi::OsString::from("token")]);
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

    #[test]
    fn a_person_token_is_made_once_kept_by_ensure_and_replaced_only_with_new() {
        let dir = dir("person");
        let path = dir.join("temet-work/person-token");
        let e = read_as(&path, Kind::Person).expect_err("missing");
        assert!(e.contains("temet-work token --person"), "{e}");
        assert_eq!(ensure(&path), Ok(true), "made when missing");
        let token = read_as(&path, Kind::Person).expect("read");
        assert_eq!((token.len(), mode(&path)), (64, 0o600));
        assert_eq!(ensure(&path), Ok(false), "kept when there");
        let e = make_person(&path, false).expect_err("refused");
        assert!(e.contains("--person --new"), "{e}");
        assert_eq!(read_as(&path, Kind::Person).expect("kept"), token);
        make_person(&path, true).expect("replaced");
        assert_ne!(read_as(&path, Kind::Person).expect("read"), token);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let e = ensure(&path).expect_err("open to others");
        assert!(
            e.starts_with("the person-token file") && e.contains("0644"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_daemons_making_the_person_token_at_once_end_with_one_token_both_read() {
        let dir = dir("race");
        let path = dir.join("person-token");
        let read: Vec<String> = std::thread::scope(|s| {
            let racers: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        ensure(&path).expect("ensured");
                        read_as(&path, Kind::Person).expect("read")
                    })
                })
                .collect();
            racers
                .into_iter()
                .map(|r| r.join().expect("joined"))
                .collect()
        });
        assert!(read.iter().all(|t| *t == read[0]), "{read:?}");
        assert_eq!(read_as(&path, Kind::Person).expect("read"), read[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn shell(agent: bool, person: Option<&str>, terminal: bool) -> Shell {
        Shell {
            agent,
            person: person.map(String::from),
            terminal,
        }
    }

    /// `person_for_client` with a file that must not be read.
    fn unread(shell: &Shell) -> Result<Option<String>, String> {
        person_for_client(shell, || panic!("the file was read for {shell:?}"))
    }

    #[test]
    fn the_command_line_sends_the_variable_when_set() {
        for terminal in [false, true] {
            assert_eq!(
                unread(&shell(false, Some("vimes"), terminal)),
                Ok(Some("vimes".into()))
            );
        }
    }

    #[test]
    fn an_empty_variable_or_an_agents_variables_send_none_and_read_no_file() {
        for terminal in [false, true] {
            // As the runner leaves it in every agent's environment.
            assert_eq!(unread(&shell(false, Some(""), terminal)), Ok(None));
            // An agent's shell, whatever else is set.
            for person in [None, Some(""), Some("vimes")] {
                assert_eq!(unread(&shell(true, person, terminal)), Ok(None));
            }
        }
    }

    #[test]
    fn the_file_is_read_only_when_the_variable_is_unset_on_a_terminal() {
        assert_eq!(unread(&shell(false, None, false)), Ok(None));
        assert_eq!(
            person_for_client(&shell(false, None, true), || Ok("carrot".into())),
            Ok(Some("carrot".into()))
        );
        assert_eq!(
            person_for_client(&shell(false, None, true), || Err("no file".into())),
            Err("no file".into())
        );
    }

    #[test]
    fn the_mcp_server_takes_the_variable_alone() {
        assert_eq!(
            person_for_mcp(&shell(false, Some("vimes"), true)),
            Some("vimes".into())
        );
        assert_eq!(person_for_mcp(&shell(false, None, true)), None);
        assert_eq!(person_for_mcp(&shell(false, Some(""), true)), None);
        assert_eq!(person_for_mcp(&shell(true, Some("vimes"), true)), None);
    }
}
