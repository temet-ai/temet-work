//! Holds an extension's program to the paths it was granted, where the kernel has Landlock.
//! The thread that starts the program restricts itself first, and the program inherits that.
//! Elsewhere the program runs unconfined and [`Confined`] says so.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// What a program may reach, as paths with their links followed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rules {
    /// The files it may start: its own, its granted commands' and what each needs to start.
    pub code: BTreeSet<PathBuf>,
    /// What it may read.
    pub read: Vec<PathBuf>,
    /// What it may read and change.
    pub write: Vec<PathBuf>,
    /// Whether it was granted any host.
    pub net: bool,
    /// Folders nothing given to every program may hold or be in.
    pub kept_out: Vec<PathBuf>,
}

impl Rules {
    /// [`LIBRARIES`] and, with a host, [`NETWORK`]: those that are on this machine, with
    /// their links followed, and that reach nothing kept out.
    #[cfg(any(target_os = "linux", test))]
    pub fn given(&self) -> impl Iterator<Item = PathBuf> {
        let network = if self.net { NETWORK } else { &[] };
        let given = LIBRARIES.iter().chain(network);
        given
            .filter_map(|path| Path::new(path).canonicalize().ok())
            .filter(|path| reaches(path, &self.kept_out).is_none())
    }
}

/// The first of `kept_out` that `path`, with its links followed, holds or is in.
pub(crate) fn reaches<'a>(path: &Path, kept_out: &'a [PathBuf]) -> Option<&'a Path> {
    let touches = |kept: &&PathBuf| {
        let kept = kept.canonicalize().unwrap_or_else(|_| kept.to_path_buf());
        kept.starts_with(path) || path.starts_with(&kept)
    };
    kept_out.iter().find(touches).map(PathBuf::as_path)
}

/// What every confined program may read, beside its grants: the system's shared libraries,
/// the cache its loader finds them with, the time zones and the random source.
pub const LIBRARIES: &[&str] = &[
    "/lib",
    "/lib32",
    "/lib64",
    "/usr/lib",
    "/usr/lib32",
    "/usr/lib64",
    "/usr/local/lib",
    "/usr/local/lib64",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/usr/share/zoneinfo",
    "/dev/urandom",
];

/// What a confined program may read as well once a host is granted: how names are found, and
/// the public certificates a server's is checked with.
pub const NETWORK: &[&str] = &[
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/host.conf",
    "/etc/nsswitch.conf",
    "/etc/gai.conf",
    "/etc/services",
    "/etc/ssl/openssl.cnf",
    "/etc/ssl/cert.pem",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/certs",
    "/etc/pki/tls/cert.pem",
    "/etc/pki/tls/certs",
    "/etc/pki/ca-trust/extracted",
    "/etc/ca-certificates/extracted",
    "/usr/share/ca-certificates",
    "/usr/local/share/ca-certificates",
];

/// Whether a program is held to its grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confined {
    /// Landlock holds it to its granted paths and programs.
    Yes {
        /// Whether this kernel also refuses its TCP connections when no host is granted.
        tcp: bool,
    },
    /// Nothing does, for the reason given.
    No(&'static str),
}

impl std::fmt::Display for Confined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let shown = "which host it reaches, UDP and a command's arguments are shown and not \
                     enforced";
        match self {
            Self::Yes { tcp: true } => write!(
                f,
                "Landlock holds it to the granted paths and programs, and refuses TCP when no \
                 host is granted; {shown}"
            ),
            Self::Yes { tcp: false } => write!(
                f,
                "Landlock holds it to the granted paths and programs; this kernel is older than \
                 6.7 and does not refuse TCP when no host is granted; {shown}"
            ),
            Self::No(why) => write!(
                f,
                "not confined: {why}. It runs as you and can read, change, start and reach \
                 whatever you can; only its variables and secrets are held to its grants"
            ),
        }
    }
}

/// How many interpreters of interpreters are followed.
const DEPTH: usize = 5;

/// Adds to `out` every file the system starts when `program` is started: itself, the
/// interpreter its first line names, the program `env` finds there on `path`, and the loader
/// a Linux program names.
pub(crate) fn code(program: &Path, path: &str, out: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    started(program, path, out, DEPTH)
}

fn started(
    program: &Path,
    path: &str,
    out: &mut BTreeSet<PathBuf>,
    depth: usize,
) -> Result<(), String> {
    let named = program.display();
    let failed = |e: std::io::Error| format!("{named}: {}", e.kind());
    let file = program.canonicalize().map_err(failed)?;
    if !file.is_file() {
        return Err(format!("{named} is not a program"));
    }
    if !out.insert(file.clone()) {
        return Ok(());
    }
    let Some(depth) = depth.checked_sub(1) else {
        return Err(format!("{named} is under too many interpreters"));
    };
    let mut opened = File::open(&file).map_err(failed)?;
    let mut start = Vec::new();
    opened
        .by_ref()
        .take(1024)
        .read_to_end(&mut start)
        .map_err(failed)?;
    if let Some(line) = start.strip_prefix(b"#!") {
        let line = line.split(|b| *b == b'\n').next().unwrap_or_default();
        let line = std::str::from_utf8(line)
            .map_err(|_| format!("{named}: its first line names no interpreter"))?;
        let mut words = line.split_whitespace();
        let interpreter = Path::new(words.next().unwrap_or_default());
        if !interpreter.is_absolute() {
            return Err(format!("{named}: its first line names no interpreter"));
        }
        started(interpreter, path, out, depth)?;
        if interpreter.file_name().is_some_and(|n| n == "env") {
            let name = words
                .find(|w| !w.starts_with('-') && !w.contains('='))
                .ok_or_else(|| format!("{named}: its first line gives env no program"))?;
            started(&found(name, path)?, path, out, depth)?;
        }
        return Ok(());
    }
    if start.starts_with(b"\x7fELF")
        && let Some(loader) =
            loader(&mut opened, &start).map_err(|why| format!("{named}: {why}"))?
    {
        started(&loader, path, out, depth)?;
    }
    Ok(())
}

/// The program `name` on `path`, or at it when it is a path.
pub(crate) fn found(name: &str, path: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    if name.contains('/') {
        return Ok(name.into());
    }
    let runs = |p: &PathBuf| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    path.split(':')
        .filter(|folder| folder.starts_with('/'))
        .map(|folder| Path::new(folder).join(name))
        .find(runs)
        .ok_or_else(|| format!("{name} is not on the extension's PATH, {path}"))
}

/// The loader a 64-bit little-endian ELF program names, if it names one; `start` is how
/// `file` begins.
fn loader(file: &mut File, start: &[u8]) -> Result<Option<PathBuf>, String> {
    let odd = || "a program of a kind that cannot be confined".to_string();
    let number = |bytes: &[u8], at: usize, long: usize| -> Option<u64> {
        let mut out = [0; 8];
        out.get_mut(..long)?
            .copy_from_slice(bytes.get(at..at.checked_add(long)?)?);
        Some(u64::from_le_bytes(out))
    };
    if start.get(4..6) != Some(&[2, 1]) {
        return Err(odd());
    }
    let (Some(table), Some(size), Some(count)) = (
        number(start, 32, 8),
        number(start, 54, 2),
        number(start, 56, 2),
    ) else {
        return Err(odd());
    };
    if size < 56 || count > 256 {
        return Err(odd());
    }
    let mut read = |at: u64, long: u64| {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(at)).map_err(|_| odd())?;
        file.by_ref()
            .take(long)
            .read_to_end(&mut bytes)
            .map_err(|_| odd())?;
        Ok::<_, String>(bytes)
    };
    let headers = read(table, size * count)?;
    for header in headers.chunks_exact(size as usize) {
        if number(header, 0, 4) != Some(3) {
            continue;
        }
        let (Some(at), Some(long @ 2..=4096)) = (number(header, 8, 8), number(header, 32, 8))
        else {
            return Err(odd());
        };
        let name = read(at, long)?;
        let name = name.strip_suffix(b"\0").unwrap_or(&name);
        let name = std::str::from_utf8(name).map_err(|_| odd())?;
        return Ok(Some(PathBuf::from(name)));
    }
    Ok(None)
}

/// Starts `command` held to `rules`, when it has any, and says whether it is. A kernel that
/// has Landlock and does not apply them starts nothing.
pub(crate) fn spawn(
    command: &mut Command,
    rules: Option<&Rules>,
) -> Result<(Child, Option<Confined>), String> {
    let Some(rules) = rules else {
        return start(command).map(|child| (child, None));
    };
    let child = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("extension start".into())
            .spawn_scoped(scope, || {
                let confined = system::restrict(rules)?;
                start(command).map(|child| (child, Some(confined)))
            })
            .map_err(|e| format!("cannot start a thread: {e}"))?
            .join()
            .map_err(|_| "starting it panicked".to_string())?
    })?;
    Ok(child)
}

fn start(command: &mut Command) -> Result<Child, String> {
    command.spawn().map_err(|e| {
        let program = command.get_program().to_string_lossy();
        format!("cannot start {program}: {e}")
    })
}

/// Whether a program started on this machine now would be held to its grants.
pub fn here() -> Result<Confined, String> {
    std::thread::spawn(|| system::restrict(&Rules::default()))
        .join()
        .map_err(|_| "looking for Landlock panicked".to_string())?
}

#[cfg(target_os = "linux")]
mod system {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, LandlockStatus,
        PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr,
        RulesetStatus, make_bitflags,
    };

    use super::{Confined, Path, Rules};

    /// The newest file rights asked for; an older kernel is asked for those it has.
    const FILES: ABI = ABI::V5;

    fn allow(
        rules: RulesetCreated,
        path: &Path,
        rights: BitFlags<AccessFs>,
    ) -> Result<RulesetCreated, String> {
        let failed = |e: String| format!("cannot grant {}: {e}", path.display());
        let file = !path.metadata().map_err(|e| failed(e.to_string()))?.is_dir();
        let rights = if file {
            rights & AccessFs::from_file(FILES)
        } else {
            rights
        };
        let opened = PathFd::new(path).map_err(|e| failed(e.to_string()))?;
        rules
            .add_rule(PathBeneath::new(opened, rights))
            .map_err(|e| failed(e.to_string()))
    }

    /// Whether the kernel can refuse TCP.
    fn refuses_tcp() -> bool {
        Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessNet::from_all(ABI::V4))
            .is_ok()
    }

    /// Holds this thread, and every program it starts, to `rules`.
    pub fn restrict(rules: &Rules) -> Result<Confined, String> {
        let failed = |e: landlock::RulesetError| format!("cannot be confined with Landlock: {e}");
        let read = make_bitflags!(AccessFs::{ReadFile | ReadDir});
        let code = make_bitflags!(AccessFs::{ReadFile | Execute});
        let write = AccessFs::from_all(FILES) & !BitFlags::from(AccessFs::Execute);
        let mut ruleset = Ruleset::default()
            .handle_access(AccessFs::from_all(FILES))
            .map_err(failed)?;
        if !rules.net {
            ruleset = ruleset
                .handle_access(AccessNet::from_all(ABI::V4))
                .map_err(failed)?;
        }
        let mut held = ruleset.create().map_err(failed)?;
        for path in rules.given() {
            held = allow(held, &path, read)?;
        }
        if Path::new("/dev/null").exists() {
            held = allow(held, Path::new("/dev/null"), write)?;
        }
        for path in &rules.code {
            held = allow(held, path, code)?;
        }
        for path in &rules.read {
            held = allow(held, path, read)?;
        }
        for path in &rules.write {
            held = allow(held, path, write)?;
        }
        let status = held.restrict_self().map_err(failed)?;
        match status.landlock {
            LandlockStatus::NotImplemented => Ok(Confined::No("this kernel has no Landlock")),
            LandlockStatus::NotEnabled => Ok(Confined::No("this kernel has Landlock turned off")),
            LandlockStatus::Available { .. } => {
                if status.ruleset == RulesetStatus::NotEnforced || !status.no_new_privs {
                    return Err(
                        "cannot be confined: this kernel has Landlock and did not apply \
                                its rules"
                            .into(),
                    );
                }
                Ok(Confined::Yes { tcp: refuses_tcp() })
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::{Confined, Rules};

    pub fn restrict(_: &Rules) -> Result<Confined, String> {
        Ok(Confined::No(if cfg!(target_os = "macos") {
            "macOS has no Landlock"
        } else {
            "this system has no Landlock"
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files a program needs, or why it is refused.
    type Files = Result<&'static [&'static str], &'static str>;

    #[test]
    fn the_files_a_program_needs_to_start_are_its_interpreters_and_loader() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../../target/tmp/bridge-code-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("made");
        let dir = dir.canonicalize().expect("there");
        let write = |name: &str, bytes: &[u8], mode| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("written");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
            path
        };
        let at = dir.display().to_string();
        let mut elf = vec![0; 64 + 56];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[32] = 64;
        elf[54] = 56;
        elf[56] = 1;
        elf[64] = 3;
        let loader = format!("{at}/ld.so\0");
        elf[64 + 8] = 120;
        elf[64 + 32..64 + 34].copy_from_slice(&(loader.len() as u16).to_le_bytes());
        elf.extend(loader.as_bytes());
        write("ld.so", b"", 0o755);
        write("env", &elf, 0o755);
        write("hex", b"cheese", 0o755);
        write("data", b"cheese", 0o644);
        let cases: [(&str, String, Files); 8] = [
            ("plain", "cheese".into(), Ok(&["plain"])),
            ("direct", format!("#!{at}/hex -q\n"), Ok(&["direct", "hex"])),
            (
                "by-env",
                format!("#! {at}/env -S A=1 hex -q\n"),
                Ok(&["by-env", "env", "ld.so", "hex"]),
            ),
            (
                "twice",
                format!("#!{at}/direct\n"),
                Ok(&["twice", "direct", "hex"]),
            ),
            (
                "lost",
                format!("#!{at}/env igor\n"),
                Err("igor is not on the extension's PATH"),
            ),
            (
                "unrun",
                format!("#!{at}/env data\n"),
                Err("data is not on the extension's PATH"),
            ),
            ("bare", "#!hex\n".into(), Err("names no interpreter")),
            (
                "old",
                "\u{7f}ELF\u{1}\u{1}".into(),
                Err("cannot be confined"),
            ),
        ];
        for (name, text, expected) in cases {
            let program = write(name, text.as_bytes(), 0o755);
            let mut out = BTreeSet::new();
            let done = code(&program, &at, &mut out);
            match expected {
                Ok(names) => {
                    done.unwrap_or_else(|e| panic!("{name}: {e}"));
                    let names: BTreeSet<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
                    assert_eq!(out, names, "{name}");
                }
                Err(why) => assert!(done.as_ref().is_err_and(|e| e.contains(why)), "{done:?}"),
            }
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn nothing_every_program_may_read_is_wide_private_or_kept_out() {
        for path in LIBRARIES.iter().chain(NETWORK) {
            let wide = [
                "/",
                "/etc",
                "/etc/ssl",
                "/etc/pki",
                "/nix/store",
                "/usr",
                "/dev",
            ];
            assert!(!wide.contains(path), "{path}");
            assert!(
                !path.contains("private") && !path.starts_with("/proc"),
                "{path}"
            );
        }
        let mut rules = Rules {
            net: true,
            ..Rules::default()
        };
        let all: Vec<PathBuf> = rules.given().collect();
        let hosts = Path::new("/etc/hosts")
            .canonicalize()
            .expect("every Unix has it");
        assert!(all.contains(&hosts), "{all:?}");
        rules.kept_out = vec!["/etc/hosts".into()];
        assert!(!rules.given().any(|p| p == hosts));
        assert_eq!(rules.given().count(), all.len() - 1);
        rules.net = false;
        let libraries = LIBRARIES.iter().filter(|p| Path::new(p).exists()).count();
        assert_eq!(rules.given().count(), libraries);
    }
}
