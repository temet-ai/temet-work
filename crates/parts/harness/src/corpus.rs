//! The config folder a session that runs a corpus variant starts with
//! (temet-work#393): the login folder with the variant applied, built for that
//! session alone, so the person's own files and every other session's stay as
//! they are.
//!
//! A runtime's service says what it keeps where ([`Layout`]): which files are
//! copied as real files, since the runtime or the trust step writes them,
//! which folders are made empty, which are left out, which hold the sign-in,
//! and which hold the session's transcripts. [`build`] makes the folder from
//! that and the edits the variant's pieces came to ([`Edit`]): everything
//! else at the top level is a link to the login folder's entry.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use temet_work_core::variants::{Do, Piece, Place};

/// How long a variant folder is kept: a build removes its siblings older than
/// this.
pub const KEPT_DAYS: u64 = 30;

/// Where the folders a runtime reads are, as the command line finds them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    /// The login folder: the account's folder, or without an account the one
    /// the session's start program names. None when there is none, which means
    /// the runtime's own folder under `home`.
    pub folder: Option<PathBuf>,
    /// The person's home folder on the machine the session runs on.
    pub home: PathBuf,
}

impl Base {
    /// The folder `dot` (`.claude`, `.codex`) names: the login folder when
    /// there is one, else `dot` under home.
    pub fn folder_or(&self, dot: &str) -> PathBuf {
        self.folder.clone().unwrap_or_else(|| self.home.join(dot))
    }
}

/// Where each thing of a runtime's config folder goes in a variant's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The login folder, whose entries the variant folder links.
    pub base: PathBuf,
    /// Files copied as real files, by their name in the folder and where they
    /// are copied from. Every write the runtime or the trust step makes to
    /// them lands in the copy. One that is missing is left out.
    pub copy: Vec<(String, PathBuf)>,
    /// Folders made new and empty: the runtime writes into them.
    pub own: Vec<String>,
    /// Entries never in the folder. The sign-in of a runtime that reads it
    /// from the login folder itself is one of them.
    pub leave_out: Vec<String>,
    /// Files that hold the sign-in and are linked, for a runtime that follows
    /// a link. One missing in the login folder refuses the build with
    /// `credentials_missing`.
    pub credentials: Vec<String>,
    /// What to say when a credentials file is missing.
    pub credentials_missing: String,
    /// The folders the session's transcripts go in. They are always links to
    /// the login folder's, which the build makes empty there when it has none.
    pub sessions: Vec<String>,
}

/// One change to the folder, after it is laid out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// A real file with this text, in place of a link or a copy.
    Write {
        /// Its path in the folder.
        path: String,
        /// Its text.
        text: String,
    },
    /// The entry left out.
    Withhold {
        /// Its path in the folder.
        path: String,
    },
}

impl Edit {
    /// The path it changes.
    pub fn path(&self) -> &str {
        match self {
            Self::Write { path, .. } | Self::Withhold { path } => path,
        }
    }
}

/// The edits the config pieces of a variant come to, before a runtime's own:
/// a replace writes the piece's text, an add appends it to what the login
/// folder holds there (a file the folder lacks gets just the text), and a
/// withhold leaves the entry out.
pub fn config_edits(layout: &Layout, pieces: &[Piece]) -> Result<Vec<Edit>, String> {
    pieces
        .iter()
        .filter(|p| p.place == Place::Config)
        .map(|p| {
            let text = p.text.clone().unwrap_or_default();
            Ok(match p.action {
                Do::Withhold => Edit::Withhold {
                    path: p.path.clone(),
                },
                Do::Replace => Edit::Write {
                    path: p.path.clone(),
                    text,
                },
                Do::Add => {
                    let held = read_optional(&layout.base.join(&p.path))?;
                    let text = if held.is_empty() {
                        text
                    } else if held.ends_with('\n') {
                        format!("{held}\n{text}")
                    } else {
                        format!("{held}\n\n{text}")
                    };
                    Edit::Write {
                        path: p.path.clone(),
                        text,
                    }
                }
            })
        })
        .collect()
}

/// Reads an optional corpus file. Only a missing file is empty; other read
/// failures refuse the variant rather than discard instructions or settings.
pub fn read_optional(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

/// Builds the folder `dest` from `layout` with `edits` applied.
///
/// A folder `dest` already there is removed first. Then the build removes the
/// folders beside `dest` that nothing has changed in for [`KEPT_DAYS`] days,
/// never following a link. The login folder is changed in one way only: a
/// session folder it lacks is made there, empty, since the session's
/// transcripts must land where the readers of usage, limits and resumes look.
pub fn build(layout: &Layout, dest: &Path, edits: &[Edit]) -> Result<(), String> {
    let at = |what: &str, e: io::Error| format!("{what}: {e}");
    if !layout.base.is_dir() {
        return Err(format!(
            "the login folder {} is not there, so there is nothing to build a variant folder from",
            layout.base.display()
        ));
    }
    for edit in edits {
        check_edit(layout, edit)?;
    }
    for name in &layout.credentials {
        if !layout.base.join(name).exists() {
            return Err(layout.credentials_missing.clone());
        }
    }
    if fs::symlink_metadata(dest).is_ok() {
        remove(dest).map_err(|e| at(&format!("removing the earlier {}", dest.display()), e))?;
    }
    if let Some(parent) = dest.parent() {
        sweep(parent, dest);
    }
    private_dir(dest).map_err(|e| at(&format!("making {}", dest.display()), e))?;

    for name in &layout.sessions {
        let login = layout.base.join(name);
        if fs::symlink_metadata(&login).is_err() {
            private_dir(&login).map_err(|e| at(&format!("making {}", login.display()), e))?;
        }
    }

    let own = |n: &str| layout.own.iter().any(|o| o == n);
    let copied = |n: &str| layout.copy.iter().any(|(c, _)| c == n);
    let left = |n: &str| layout.leave_out.iter().any(|l| l == n);
    let sessions = |n: &str| layout.sessions.iter().any(|s| s == n);
    let entries = fs::read_dir(&layout.base)
        .map_err(|e| at(&format!("reading {}", layout.base.display()), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| at("reading the login folder", e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if own(&name) || copied(&name) || left(&name) || sessions(&name) {
            continue;
        }
        link(&entry.path(), &dest.join(&name))?;
    }
    for name in &layout.sessions {
        link(&layout.base.join(name), &dest.join(name))?;
    }
    for name in &layout.own {
        private_dir(&dest.join(name))
            .map_err(|e| at(&format!("making {}", dest.join(name).display()), e))?;
    }
    for (name, from) in &layout.copy {
        if from.is_file() {
            fs::copy(from, dest.join(name))
                .map_err(|e| at(&format!("copying {}", from.display()), e))?;
        }
    }
    for edit in edits {
        apply(dest, edit)?;
    }
    Ok(())
}

/// Refuses an edit that would reach into a session folder or change a file that
/// holds the sign-in.
fn check_edit(layout: &Layout, edit: &Edit) -> Result<(), String> {
    let path = edit.path();
    let first = Path::new(path)
        .components()
        .find_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .unwrap_or_default();
    if Path::new(path)
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("{path} is not a path inside the folder"));
    }
    if layout.sessions.contains(&first) {
        return Err(format!(
            "{path} is inside {first}, where the session's transcripts live; a variant folder \
             always links it to the login folder's, and no edit reaches into it"
        ));
    }
    if layout.credentials.contains(&first) || layout.leave_out.contains(&first) {
        return Err(format!("{path} is a sign-in, which an edit never changes"));
    }
    Ok(())
}

/// Applies one edit to the folder.
fn apply(dest: &Path, edit: &Edit) -> Result<(), String> {
    let path = Path::new(edit.path());
    let parts: Vec<&std::ffi::OsStr> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let Some((last, folders)) = parts.split_last() else {
        return Err(format!("{} names no file", edit.path()));
    };
    let mut at = dest.to_path_buf();
    for part in folders {
        at.push(part);
        realize(&at).map_err(|e| format!("making {} a real folder: {e}", at.display()))?;
    }
    let target = at.join(last);
    match edit {
        Edit::Withhold { .. } => {
            if fs::symlink_metadata(&target).is_ok() {
                remove(&target).map_err(|e| format!("leaving {} out: {e}", target.display()))?;
            }
        }
        Edit::Write { text, .. } => {
            if fs::symlink_metadata(&target).is_ok() {
                remove(&target).map_err(|e| format!("replacing {}: {e}", target.display()))?;
            }
            fs::write(&target, text).map_err(|e| format!("writing {}: {e}", target.display()))?;
        }
    }
    Ok(())
}

/// Makes `folder` a real folder: one that is a link to a folder becomes a real
/// folder whose children are links to the linked folder's; a missing one is
/// made.
fn realize(folder: &Path) -> io::Result<()> {
    match fs::symlink_metadata(folder) {
        Err(_) => fs::create_dir_all(folder),
        Ok(m) if m.file_type().is_symlink() => {
            let target = fs::read_link(folder)?;
            let target = if target.is_absolute() {
                target
            } else {
                folder.parent().unwrap_or(Path::new("")).join(target)
            };
            fs::remove_file(folder)?;
            fs::create_dir(folder)?;
            for child in fs::read_dir(&target)? {
                let child = child?;
                symlink(&child.path(), &folder.join(child.file_name()))?;
            }
            Ok(())
        }
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::other("it is a file, not a folder")),
    }
}

/// Removes a file, a link or a folder, never following a link.
fn remove(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if m.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

fn symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

fn link(from: &Path, to: &Path) -> Result<(), String> {
    symlink(from, to).map_err(|e| format!("linking {}: {e}", to.display()))
}

/// Removes the folders in `parent`, but `keep`, that nothing has changed in
/// for [`KEPT_DAYS`] days: the newest modification time of the folder and of
/// its entries, links counted as themselves. A failure to remove one is left;
/// the build does not depend on it.
fn sweep(parent: &Path, keep: &Path) {
    sweep_before(parent, keep, SystemTime::now());
}

fn sweep_before(parent: &Path, keep: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let limit = Duration::from_secs(KEPT_DAYS * 24 * 60 * 60);
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        let Ok(m) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !m.is_dir() {
            continue;
        }
        let mut newest = m.modified().ok();
        if let Ok(children) = fs::read_dir(&path) {
            for child in children.flatten() {
                let time = fs::symlink_metadata(child.path())
                    .and_then(|m| m.modified())
                    .ok();
                newest = newest.max(time);
            }
        }
        let old = newest.is_some_and(|t| now.duration_since(t).is_ok_and(|age| age > limit));
        if old {
            let _ = remove(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink as link_to;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("temet-work-corpus-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch folder");
        Scratch(dir)
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn claude_shaped(base: &Path) -> Layout {
        Layout {
            base: base.to_path_buf(),
            copy: vec![
                ("settings.json".into(), base.join("settings.json")),
                (".claude.json".into(), base.join(".claude.json")),
            ],
            own: vec!["backups".into()],
            leave_out: vec![".credentials.json".into()],
            credentials: Vec::new(),
            credentials_missing: String::new(),
            sessions: vec!["projects".into()],
        }
    }

    fn account(s: &Scratch) -> PathBuf {
        let base = s.0.join("account");
        write(&base.join("rules/vimes.md"), "Sam Vimes' rules");
        write(&base.join("rules/carrot.md"), "Carrot's rules");
        write(&base.join("settings.json"), "{\"model\": \"opus\"}");
        write(&base.join(".claude.json"), "{\"userID\": \"vimes\"}");
        write(&base.join(".credentials.json"), "{\"token\": \"spent\"}");
        write(&base.join("projects/k/session.jsonl"), "{}");
        base
    }

    #[test]
    fn a_withheld_rules_file_is_missing_from_the_variant_folder_and_stays_in_the_account() {
        let s = scratch("withhold");
        let base = account(&s);
        let dest = s.0.join("variants/author-1");
        let edits = [Edit::Withhold {
            path: "rules/vimes.md".into(),
        }];
        build(&claude_shaped(&base), &dest, &edits).expect("built");

        assert!(!dest.join("rules/vimes.md").exists(), "it is withheld");
        assert!(
            fs::symlink_metadata(dest.join("rules/carrot.md"))
                .expect("carrot.md")
                .file_type()
                .is_symlink(),
            "its sibling is a link"
        );
        assert_eq!(
            fs::read_to_string(dest.join("rules/carrot.md")).expect("read"),
            "Carrot's rules"
        );
        // The settings are real copies: a write to the copy leaves the account's alone.
        for name in ["settings.json", ".claude.json"] {
            let m = fs::symlink_metadata(dest.join(name)).expect(name);
            assert!(
                m.is_file() && !m.file_type().is_symlink(),
                "{name} is a copy"
            );
        }
        fs::write(dest.join("settings.json"), "{\"changed\": true}").expect("write");
        assert_eq!(
            fs::read_to_string(base.join("settings.json")).expect("read"),
            "{\"model\": \"opus\"}"
        );
        assert_eq!(
            fs::read_to_string(base.join("rules/vimes.md")).expect("read"),
            "Sam Vimes' rules",
            "the account still holds it"
        );
        assert!(dest.join("backups").is_dir());
    }

    #[test]
    fn an_added_memory_file_is_in_the_variant_folder() {
        let s = scratch("add");
        let base = account(&s);
        let dest = s.0.join("variants/author-2");
        let layout = claude_shaped(&base);
        let pieces = [Piece {
            place: Place::Config,
            path: "CLAUDE.md".into(),
            action: Do::Add,
            text: Some("Always say please.".into()),
        }];
        build(
            &layout,
            &dest,
            &config_edits(&layout, &pieces).expect("edits"),
        )
        .expect("built");
        let m = fs::symlink_metadata(dest.join("CLAUDE.md")).expect("CLAUDE.md");
        assert!(m.is_file() && !m.file_type().is_symlink(), "a real file");
        assert_eq!(
            fs::read_to_string(dest.join("CLAUDE.md")).expect("read"),
            "Always say please."
        );
        assert!(!base.join("CLAUDE.md").exists(), "the account gains none");
    }

    #[test]
    fn an_added_piece_follows_the_text_the_account_already_holds() {
        let s = scratch("append");
        let base = account(&s);
        write(&base.join("CLAUDE.md"), "Mind the dragons.\n");
        let layout = claude_shaped(&base);
        let pieces = [Piece {
            place: Place::Config,
            path: "CLAUDE.md".into(),
            action: Do::Add,
            text: Some("Always say please.".into()),
        }];
        let dest = s.0.join("variants/author-3");
        build(
            &layout,
            &dest,
            &config_edits(&layout, &pieces).expect("edits"),
        )
        .expect("built");
        assert_eq!(
            fs::read_to_string(dest.join("CLAUDE.md")).expect("read"),
            "Mind the dragons.\n\nAlways say please."
        );
        assert_eq!(
            fs::read_to_string(base.join("CLAUDE.md")).expect("read"),
            "Mind the dragons.\n"
        );
    }

    #[test]
    fn adding_to_an_unreadable_corpus_refuses_instead_of_replacing_it() {
        let s = scratch("unreadable");
        let base = account(&s);
        fs::write(base.join("CLAUDE.md"), [0xff]).expect("write");
        let pieces = [Piece {
            place: Place::Config,
            path: "CLAUDE.md".into(),
            action: Do::Add,
            text: Some("Mind the dragons.".into()),
        }];
        let why = config_edits(&claude_shaped(&base), &pieces).expect_err("refused");
        assert!(why.contains("CLAUDE.md"), "{why}");
        assert_eq!(fs::read(base.join("CLAUDE.md")).expect("read"), [0xff]);
    }

    #[test]
    fn an_account_without_projects_gets_an_empty_one_and_the_variant_links_it() {
        let s = scratch("projects");
        let base = s.0.join("account");
        write(&base.join("settings.json"), "{}");
        assert!(!base.join("projects").exists());
        let dest = s.0.join("variants/refiner-1");
        build(&claude_shaped(&base), &dest, &[]).expect("built");
        assert!(
            base.join("projects").is_dir(),
            "made in the account's folder"
        );
        assert_eq!(
            fs::read_dir(base.join("projects")).expect("read").count(),
            0
        );
        assert_eq!(
            fs::read_link(dest.join("projects")).expect("a link"),
            base.join("projects")
        );
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(base.join("projects"))
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn the_credentials_file_is_left_out_and_a_codex_auth_link_points_at_the_account() {
        let s = scratch("credentials");
        let base = account(&s);
        let dest = s.0.join("variants/author-4");
        build(&claude_shaped(&base), &dest, &[]).expect("built");
        assert!(
            fs::symlink_metadata(dest.join(".credentials.json")).is_err(),
            "left out, never copied"
        );

        // A runtime that follows a link gets one, and refuses without a file.
        let codex = s.0.join("codex");
        write(&codex.join("auth.json"), "{\"token\": \"spent\"}");
        write(&codex.join("config.toml"), "model = \"hex\"\n");
        let layout = Layout {
            base: codex.clone(),
            copy: vec![("config.toml".into(), codex.join("config.toml"))],
            credentials: vec!["auth.json".into()],
            credentials_missing: "the account keeps its login in the keyring".into(),
            sessions: vec!["sessions".into()],
            ..Layout::default()
        };
        let dest = s.0.join("variants/author-5");
        build(&layout, &dest, &[]).expect("built");
        assert_eq!(
            fs::read_link(dest.join("auth.json")).expect("a link"),
            codex.join("auth.json")
        );
        fs::remove_file(codex.join("auth.json")).expect("removed");
        let why = build(&layout, &s.0.join("variants/author-6"), &[]).expect_err("refused");
        assert!(why.contains("keyring"), "{why}");
        assert!(!s.0.join("variants/author-6").exists(), "nothing was built");
    }

    #[test]
    fn a_build_removes_its_own_leftover_and_never_follows_a_link_when_it_sweeps() {
        let s = scratch("sweep");
        let base = account(&s);
        let variants = s.0.join("variants");
        let layout = claude_shaped(&base);

        // The leftover of an earlier build of the same id goes.
        let dest = variants.join("author-7");
        write(&dest.join("leftover.txt"), "from before");
        build(&layout, &dest, &[]).expect("built");
        assert!(!dest.join("leftover.txt").exists());

        // An old folder beside it is swept, and the account file its link names stays.
        let old = variants.join("author-1");
        fs::create_dir_all(&old).expect("old folder");
        link_to(base.join("rules/vimes.md"), old.join("vimes.md")).expect("link");
        link_to(base.join("rules"), old.join("rules")).expect("link to a folder");
        // Everything in it is new, so the sweep's clock runs 31 days on.
        let later = SystemTime::now() + Duration::from_secs(31 * 24 * 60 * 60);
        sweep_before(&variants, &dest, later);
        assert!(!old.exists(), "the 31-day-old folder is swept");
        assert_eq!(
            fs::read_to_string(base.join("rules/vimes.md")).expect("read"),
            "Sam Vimes' rules",
            "the file its link named stays"
        );
        assert!(base.join("rules/carrot.md").exists());
        assert!(dest.exists(), "the folder just built stays");

        // A recent folder stays.
        let recent = variants.join("author-8");
        fs::create_dir_all(&recent).expect("recent");
        sweep(&variants, &dest);
        assert!(recent.exists());
    }

    #[test]
    fn an_edit_under_a_session_folder_is_refused_and_the_folder_stays_a_link() {
        let s = scratch("session-edit");
        let base = account(&s);
        let dest = s.0.join("variants/author-9");
        let layout = claude_shaped(&base);
        let edit = Edit::Write {
            path: "projects/k/memory/MEMORY.md".into(),
            text: "x".into(),
        };
        let why = build(&layout, &dest, &[edit]).expect_err("refused");
        assert!(why.contains("projects/k/memory/MEMORY.md"), "{why}");
        assert!(!base.join("projects/k/memory").exists(), "nothing written");

        build(&layout, &dest, &[]).expect("built");
        assert_eq!(
            fs::read_link(dest.join("projects")).expect("a link"),
            base.join("projects")
        );
        let sign_in = Edit::Write {
            path: ".credentials.json".into(),
            text: "x".into(),
        };
        assert!(build(&layout, &dest, &[sign_in]).is_err());
        let up = Edit::Withhold {
            path: "../rules".into(),
        };
        assert!(build(&layout, &dest, &[up]).is_err());
    }
}
