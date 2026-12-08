//! `temet-work corpus apply GATE`: writes the text whose turn it is in a gate's config
//! folder files on this machine, once each file still holds the gate's other text.

use std::path::{Path, PathBuf};

use temet_work_core::gate::{Gate, GateChange, PieceScope, TextRef, WriteText};

/// The SHA-256 of `bytes`, as 64 lower-case hex digits.
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One file's write: the text to put in place, none to remove the file, and the hash the
/// file must hold first.
struct Planned {
    file: PathBuf,
    expect: String,
    put: String,
    text: Option<String>,
}

/// Writes `gate`'s last write in its config folder files on `machine`, `~` being `home`,
/// with `text` reading each kept text; checks every file before writing any. Returns one
/// line per file; a work folder file's line says its pull request carries it.
pub fn apply(
    gate: &Gate,
    machine: &str,
    home: &Path,
    text: impl Fn(&TextRef) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let name = gate.name();
    let turn = gate.writes.last().map(|w| w.text).ok_or_else(|| {
        format!("{name} has no text to apply: it has neither passed nor been reverted")
    })?;
    let mut planned = Vec::new();
    let mut lines = Vec::new();
    for change in &gate.changes {
        if matches!(change.piece.scope, PieceScope::Work(_)) {
            lines.push(format!(
                "{} is in a work folder, so {name}'s pull request carries it",
                change.piece.path
            ));
            continue;
        }
        let file = file_of(change, machine, home)?;
        let (put, other) = match turn {
            WriteText::After => (&change.after, &change.before),
            WriteText::Before => (&change.before, &change.after),
        };
        let text = match put {
            Some(r) => {
                let t = text(r)?;
                if sha256(t.as_bytes()) != r.hash {
                    return Err(format!(
                        "the text kept under {} is not the one {name}'s record names",
                        r.key
                    ));
                }
                Some(t)
            }
            None => None,
        };
        planned.push(Planned {
            file,
            expect: hash_ref(other),
            put: hash_ref(put),
            text,
        });
    }
    if planned.is_empty() {
        return Err(format!(
            "{name} changes no config folder file: corpus apply writes only those, and a work \
             folder's file goes in by its pull request"
        ));
    }
    let mut due = Vec::new();
    for p in planned {
        let now = held(&p.file)?;
        if now == p.put {
            lines.push(format!("{} already holds {name}'s text", p.file.display()));
        } else if now == p.expect {
            due.push(p);
        } else {
            return Err(format!(
                "{} changed since the gate's record",
                p.file.display()
            ));
        }
    }
    for p in due {
        lines.push(write(&p, &name)?);
    }
    Ok(lines)
}

/// The file of `change`'s piece in its config folder, or why it is not one of `machine`'s.
fn file_of(change: &GateChange, machine: &str, home: &Path) -> Result<PathBuf, String> {
    let path = &change.piece.path;
    let PieceScope::Config(on, folder) = &change.piece.scope else {
        return Err(format!(
            "{path} is not in a config folder: corpus apply writes only those, and a work \
             folder's file goes in by its pull request"
        ));
    };
    if on.0 != machine {
        return Err(format!(
            "{path} is in a config folder of the machine {on}: run corpus apply there"
        ));
    }
    let inside = Path::new(path)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if path.is_empty() || !inside {
        return Err(format!(
            "{path} is not a path inside its config folder {folder}"
        ));
    }
    let folder = match folder.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(folder),
    };
    Ok(folder.join(path))
}

/// A text's hash, or `""` for an absent file.
fn hash_ref(r: &Option<TextRef>) -> String {
    r.as_ref().map(|r| r.hash.clone()).unwrap_or_default()
}

/// The hash of what `file` holds, or `""` when there is no file.
fn held(file: &Path) -> Result<String, String> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(sha256(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Puts `p`'s text in place through a temporary file beside the file a link points to,
/// keeping its mode, or removes the file.
fn write(p: &Planned, name: &str) -> Result<String, String> {
    let shown = p.file.display();
    let Some(text) = &p.text else {
        std::fs::remove_file(&p.file).map_err(|e| format!("{shown}: {e}"))?;
        return Ok(format!("{shown} removed, as {name} says"));
    };
    let target = std::fs::canonicalize(&p.file).unwrap_or_else(|_| p.file.clone());
    let mode = std::fs::metadata(&target).ok().map(|m| m.permissions());
    let folder = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = folder.join(format!(".{file_name}.{name}"));
    std::fs::write(&temporary, text).map_err(|e| format!("{}: {e}", temporary.display()))?;
    if let Some(mode) = mode {
        std::fs::set_permissions(&temporary, mode)
            .map_err(|e| format!("{}: {e}", temporary.display()))?;
    }
    std::fs::rename(&temporary, &target).map_err(|e| format!("{shown}: {e}"))?;
    Ok(format!("{shown} written with {name}'s text"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use temet_work_core::gate::{
        GateCost, GateReplay, GateState, GateWrite, PieceKey, Proposer, ReplayState, ReviewCheck,
        ReviewState,
    };
    use temet_work_core::ids::{AgentId, GateId, MachineId, ProjectId};

    pub(crate) const BEFORE: &str = "Patrol the Shades at dusk.\n";
    pub(crate) const AFTER: &str = "Patrol the Shades at dawn.\n";

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/tw-test")
            .join(format!("corpus-apply-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    fn kept(text: &str) -> TextRef {
        TextRef {
            hash: sha256(text.as_bytes()),
            key: format!("text/{}", sha256(text.as_bytes())),
        }
    }

    pub(crate) fn gate(folder: &Path, after: Option<&str>, turn: WriteText) -> Gate {
        Gate {
            id: GateId(7),
            project: ProjectId::new("ankh-morpork/watch"),
            changes: vec![GateChange {
                piece: PieceKey {
                    scope: PieceScope::Config(
                        MachineId::new("local"),
                        folder.display().to_string(),
                    ),
                    path: "CLAUDE.md".into(),
                },
                before: Some(kept(BEFORE)),
                after: after.map(kept),
            }],
            proposer: Proposer::Agent(AgentId::new("carrot-1")),
            reason: "the night watch starts at dawn".into(),
            opened_ms: 1,
            cost: GateCost::default(),
            review: ReviewCheck {
                state: ReviewState::Done {
                    conflicts: Vec::new(),
                    near: Vec::new(),
                },
                resolutions: Vec::new(),
            },
            replay: GateReplay {
                state: ReplayState::Done,
                stage: None,
                effect: None,
                cache: None,
            },
            experiment: None,
            effect: None,
            state: GateState::Passed,
            landed: false,
            landed_on: None,
            why: String::new(),
            decision: None,
            writes: vec![GateWrite {
                text: turn,
                pull: None,
                applied: false,
                withdraws: false,
                carried: false,
            }],
            offering: None,
            texts: Default::default(),
        }
    }

    fn texts(r: &TextRef) -> Result<String, String> {
        [BEFORE, AFTER]
            .into_iter()
            .find(|t| sha256(t.as_bytes()) == r.hash)
            .map(String::from)
            .ok_or_else(|| format!("no text under {}", r.key))
    }

    #[test]
    fn the_after_text_is_written_over_the_before_text() {
        let dir = scratch("after");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, BEFORE).expect("before");
        let gate = gate(&dir, Some(AFTER), WriteText::After);
        let lines = apply(&gate, "local", &dir, texts).expect("applied");
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), Some(AFTER));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_removal_removes_the_file() {
        let dir = scratch("removal");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, BEFORE).expect("before");
        let gate = gate(&dir, None, WriteText::After);
        apply(&gate, "local", &dir, texts).expect("applied");
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_changed_since_the_record_is_refused() {
        let dir = scratch("changed");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, "Patrol the Shades at noon.\n").expect("changed");
        let gate = gate(&dir, Some(AFTER), WriteText::After);
        let refused = apply(&gate, "local", &dir, texts);
        assert_eq!(
            refused,
            Err(format!(
                "{} changed since the gate's record",
                file.display()
            ))
        );
        assert_eq!(
            std::fs::read_to_string(&file).ok().as_deref(),
            Some("Patrol the Shades at noon.\n")
        );
        assert!(
            apply(&gate, "pseudopolis", &dir, texts).is_err_and(|why| why.contains("local")),
            "another machine's folder is refused"
        );
        let mut outside = gate.clone();
        outside.changes[0].piece.path = "../CLAUDE.md".into();
        assert!(
            apply(&outside, "local", &dir, texts).is_err_and(|why| why.contains("inside")),
            "a path out of the config folder is refused"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_gate_that_also_changes_a_work_file_writes_its_config_half() {
        let dir = scratch("mixed");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, BEFORE).expect("before");
        let mut mixed = gate(&dir, Some(AFTER), WriteText::After);
        let mut work = mixed.changes[0].clone();
        work.piece = PieceKey {
            scope: PieceScope::Work(ProjectId::new("ankh-morpork/watch")),
            path: "AGENTS.md".into(),
        };
        mixed.changes.push(work.clone());
        let lines = apply(&mixed, "local", &dir, texts).expect("applied");
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), Some(AFTER));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("AGENTS.md is in a work folder")),
            "{lines:?}"
        );
        mixed.changes = vec![work];
        assert!(
            apply(&mixed, "local", &dir, texts).is_err_and(|why| why.contains("no config folder")),
            "a gate of work files only is refused"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
