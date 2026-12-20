//! Plumbing that draws nothing: the daemons a person added by name and socket, kept in one file
//! of the app's. It never connects to one; a window does when the person opens it.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the daemon at this user's usual socket is called.
pub const DEFAULT: &str = "Default";

/// The longest a name may be, in characters.
const NAME_LIMIT: usize = 40;

/// A daemon a person added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    pub name: String,
    pub socket: PathBuf,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    daemons: Vec<Added>,
}

/// The file beside temet-work's other configuration; none in the sandbox, which reads nothing
/// of the person's.
pub fn file(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name| var(name).filter(|v| !v.is_empty());
    if set("TEMET_WORK_SANDBOX").is_some() {
        return None;
    }
    set("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".config")))
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join("temet-work").join("app-daemons.json"))
}

/// Whether two paths name one socket, through any links on the way to it. It looks at folders
/// and links alone, so the socket need not be there yet and nothing connects to it.
pub fn same(one: &Path, other: &Path) -> bool {
    one == other || resolved(one) == resolved(other)
}

/// `path` with its links followed as far as it is there.
fn resolved(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        let parts = path.parent().zip(path.file_name());
        parts.map_or_else(|| path.into(), |(folder, name)| resolved(folder).join(name))
    })
}

/// The daemons the file at `path` lists, none when there is no file yet.
pub fn list(path: &Path) -> Result<Vec<Added>, String> {
    let failed = |why: String| format!("{}: {why}", path.display());
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Kept>(&text)
            .map(|kept| kept.daemons)
            .map_err(|e| failed(e.to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(failed(e.to_string())),
    }
}

/// Adds the daemon at `socket` as `name` to the file at `path`, unless a daemon in `known`, or
/// one added already, has that name or is at that socket ([`same`]). The path is kept as typed.
pub fn add(path: &Path, name: &str, socket: &str, known: &[Added]) -> Result<(), String> {
    let (name, socket) = (name.trim(), socket.trim());
    if name.is_empty() {
        return Err("Give it a name.".into());
    }
    if name.chars().count() > NAME_LIMIT || name.chars().any(char::is_control) {
        return Err(format!(
            "A name is one line of at most {NAME_LIMIT} characters."
        ));
    }
    if !Path::new(socket).is_absolute() {
        return Err("The socket is a path that starts with /.".into());
    }
    let added = Added {
        name: name.into(),
        socket: socket.into(),
    };
    let mut daemons = list(path)?;
    for other in known.iter().chain(&daemons) {
        if other.name.to_lowercase() == added.name.to_lowercase() {
            return Err(format!("There is a daemon called {} already.", other.name));
        }
        if same(&other.socket, &added.socket) {
            return Err(format!("{} is at that socket already.", other.name));
        }
    }
    daemons.push(added);
    write(path, daemons)
}

/// Takes the daemon `name` off the list in the file at `path`. The daemon goes on as it was.
pub fn remove(path: &Path, name: &str) -> Result<(), String> {
    let mut daemons = list(path)?;
    daemons.retain(|added| added.name != name);
    write(path, daemons)
}

/// Writes the list to the file at `path`.
fn write(path: &Path, daemons: Vec<Added>) -> Result<(), String> {
    write_private(path, &Kept { daemons }).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes `kept` as JSON to the file at `path` in one step, readable by its user alone.
pub(crate) fn write_private(path: &Path, kept: &impl Serialize) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = path.with_extension(format!("{}.part", std::process::id()));
    let _ = std::fs::remove_file(&part);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)
        .and_then(|mut file| {
            serde_json::to_writer_pretty(&mut file, kept)?;
            writeln!(file)?;
            std::fs::rename(&part, path)
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_daemon_is_kept_once_by_name_and_socket_and_nothing_is_made_at_the_socket() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("temet-work/app-daemons.json");
        let socket = folder.path().join("readers.sock");
        let at = socket.to_str().expect("a path");
        let known = [Added {
            name: DEFAULT.into(),
            socket: "/run/watch/daemon.sock".into(),
        }];
        assert_eq!(list(&path), Ok(Vec::new()), "no file yet");
        add(&path, " Readers ", at, &known).expect("added");
        let kept = [Added {
            name: "Readers".into(),
            socket: socket.clone(),
        }];
        assert_eq!(list(&path).as_deref(), Ok(&kept[..]));
        let mode = std::fs::metadata(&path).expect("the file").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        for (name, socket, why) in [
            ("", "/run/clacks.sock", "name"),
            ("a\nb", "/run/clacks.sock", "one line"),
            ("Clacks", "clacks.sock", "starts with /"),
            ("readers", "/run/clacks.sock", "called Readers"),
            ("default", "/run/clacks.sock", "called Default"),
            ("Clacks", at, "Readers is at"),
            ("Clacks", "/run/watch/daemon.sock", "Default is at"),
        ] {
            let said = add(&path, name, socket, &known).expect_err(name);
            assert!(said.contains(why), "{name} {socket}: {said}");
        }
        let alias = folder.path().join("alias");
        std::os::unix::fs::symlink(folder.path(), &alias).expect("a link");
        for there in [false, true] {
            if there {
                std::fs::write(&socket, "").expect("a file in the socket's place");
            }
            let by_alias = alias.join("readers.sock");
            let said = add(&path, "Clacks", by_alias.to_str().expect("a path"), &known)
                .expect_err("one socket by two paths");
            assert!(said.contains("Readers is at"), "there {there}: {said}");
        }
        std::fs::remove_file(&socket).expect("removed");
        assert!(!same(&socket, &alias.join("clacks.sock")));
        assert_eq!(list(&path).as_deref(), Ok(&kept[..]), "nothing else kept");
        assert!(!socket.exists(), "the socket is only named");

        remove(&path, "Readers").expect("removed");
        assert_eq!(list(&path), Ok(Vec::new()));
        std::fs::write(&path, "clacks").expect("write");
        assert!(add(&path, "Clacks", "/run/clacks.sock", &known).is_err());
        let left = std::fs::read_to_string(&path).expect("read");
        assert_eq!(left, "clacks", "a file it can't read is left as it is");
    }

    #[test]
    fn the_file_is_beside_the_configuration_and_the_sandbox_has_none() {
        let of = |sets: &[(&str, &str)]| {
            file(|name| {
                let found = sets.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| value.into())
            })
        };
        let home = ("HOME", "/home/vimes");
        let at = |folder: &str| Some(PathBuf::from(folder).join("temet-work/app-daemons.json"));
        assert_eq!(of(&[home]), at("/home/vimes/.config"));
        assert_eq!(of(&[home, ("XDG_CONFIG_HOME", "/srv/c")]), at("/srv/c"));
        assert_eq!(of(&[home, ("TEMET_WORK_SANDBOX", "1")]), None);
        assert_eq!(of(&[]), None);
    }
}
