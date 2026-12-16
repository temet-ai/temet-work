//! Plumbing that draws nothing: what this machine has of a local daemon's setup. It reads files
//! and asks installed programs for their versions, and installs and writes nothing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use temet_work_core::starts::Mark;

use crate::install;

/// The daemon's systemd user units.
pub const UNITS: [&str; 2] = ["temet-workd.socket", "temet-workd.service"];

/// How long a program may take to say its version or a unit's state.
const ANSWER: Duration = Duration::from_secs(5);

/// The setup as last checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// Whether a check is under way.
    pub checking: bool,
    /// Whether the daemon's service is installed, for the app to start.
    pub service: bool,
    pub steps: Vec<Step>,
}

/// One thing a local daemon needs, and what was found of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    pub state: State,
    /// What was found.
    pub found: String,
    /// The command that puts it right, for the person to run.
    pub command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    /// The daemon can't run without it.
    Missing,
    /// It is there, and something about it is worth a look.
    Differs,
    /// Not a part: what happened last, or what to do next.
    Told,
}

impl Setup {
    /// How many of the parts looked for are there, and how many were looked for.
    pub fn ready(&self) -> (usize, usize) {
        let parts = || self.steps.iter().filter(|s| s.state != State::Told);
        let ready = parts().filter(|s| s.state != State::Missing).count();
        (ready, parts().count())
    }
}

impl Step {
    fn ready(name: &'static str, found: impl Into<String>) -> Self {
        Self {
            name,
            state: State::Ready,
            found: found.into(),
            command: None,
        }
    }

    fn missing(name: &'static str, found: impl Into<String>, command: &str) -> Self {
        Self {
            name,
            state: State::Missing,
            found: found.into(),
            command: (!command.is_empty()).then(|| command.into()),
        }
    }
}

/// Where the check looks.
struct Ground {
    home: PathBuf,
    /// The folder of temet-work's own files.
    config: PathBuf,
    records: Option<PathBuf>,
    /// Folders that may hold the programs, the first first.
    folders: Vec<PathBuf>,
    /// Whether the environment names the database.
    database: bool,
    linux: bool,
}

impl Ground {
    fn here(var: impl Fn(&str) -> Option<OsString>) -> Self {
        let set = |name| var(name).filter(|v| !v.is_empty());
        let home = set("HOME").map(PathBuf::from).unwrap_or_default();
        let mut folders: Vec<PathBuf> = install::started_from()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .into_iter()
            .collect();
        folders.extend(std::env::split_paths(&set("PATH").unwrap_or_default()));
        folders.push(home.join(".local/bin"));
        folders.push(home.join(".local/share/mise/shims"));
        folders.push("/opt/homebrew/bin".into());
        folders.push("/usr/local/bin".into());
        folders.push("/home/linuxbrew/.linuxbrew/bin".into());
        folders.retain(|f| f.is_absolute());
        Self {
            config: set("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config"))
                .join("temet-work"),
            home,
            records: records(),
            folders,
            database: set("TEMET_WORK_DATABASE").is_some(),
            linux: cfg!(target_os = "linux"),
        }
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        self.folders
            .iter()
            .map(|f| f.join(name))
            .find(|p| is_program(p))
    }
}

fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Checks the setup of the local daemon at `socket`.
pub fn check(socket: &Path) -> Setup {
    let ground = Ground::here(|name| std::env::var_os(name));
    let steps = steps(&ground, socket, &|program, args| {
        let mut command = Command::new(program);
        command.args(args);
        install::answer_of(command, ANSWER)
    });
    Setup {
        checking: false,
        service: steps.iter().any(|s| s.name == SERVICE),
        steps,
    }
}

/// The row of the installed service.
const SERVICE: &str = "Service";

/// The guide's command that starts the daemon where no service does.
const START: &str = r#"hc run --bg --name temet-workd --outlive-parent sh -c '. "$HOME/.config/temet-work/env.sh"; exec "$(command -v temet-workd)" --hold'"#;

type Run<'a> = &'a dyn Fn(&Path, &[&str]) -> Result<String, String>;

fn steps(ground: &Ground, socket: &Path, run: Run) -> Vec<Step> {
    let install = if ground.program("brew").is_some() {
        "brew install temet-ai/temet-work/temet-work"
    } else {
        "cargo install --git https://github.com/temet-ai/temet-work --locked --root ~/.local temet-work"
    };
    let daemon = ground.program("temet-workd");
    let mut versions = Vec::new();
    let mut steps: Vec<Step> = [
        ("Daemon", "temet-workd", daemon.clone()),
        ("Command line", "temet-work", ground.program("temet-work")),
    ]
    .into_iter()
    .map(|(name, program, path)| {
        let Some(path) = path else {
            return Step::missing(name, format!("{program} is not installed."), install);
        };
        match run(&path, &["--version"]) {
            Ok(text) => {
                let version = text.trim().trim_start_matches(program).trim().to_string();
                versions.push(version.clone());
                Step::ready(name, format!("{version}, {}", tilde(ground, &path)))
            }
            Err(why) => Step::missing(
                name,
                format!("{} does not run: {why}", tilde(ground, &path)),
                install,
            ),
        }
    })
    .collect();
    if let [daemon, cli] = &versions[..]
        && daemon != cli
    {
        steps[1].state = State::Differs;
        steps[1].found += ". The daemon is another build.";
    }
    steps.push(machine_file(ground));
    steps.push(database(ground));
    let installed = ground
        .linux
        .then(|| service(ground, socket, daemon.as_deref(), run))
        .flatten();
    if let Some(service) = installed {
        steps.push(service);
    } else if daemon.is_some() {
        steps.push(Step {
            name: "Start",
            state: State::Told,
            found: "No service here for this app to start. Run this in a terminal: it starts the \
                    daemon held."
                .into(),
            command: Some(START.into()),
        });
    }
    if let Some(Mark::Failed { why, .. }) = ground.records.as_deref().and_then(last_mark) {
        steps.push(Step {
            state: State::Told,
            ..Step::missing(
                "Last start",
                format!("It failed: {why}"),
                "temet-work check",
            )
        });
    }
    steps
}

/// `path` with the home folder as `~`.
fn tilde(ground: &Ground, path: &Path) -> String {
    match path.strip_prefix(&ground.home) {
        Ok(rest) if !ground.home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

fn machine_file(ground: &Ground) -> Step {
    let name = "Machine file";
    let file = ground.config.join("config.toml");
    let shown = tilde(ground, &file);
    match std::fs::File::open(&file) {
        Ok(_) => Step::ready(name, shown),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Step::missing(
            name,
            format!("{shown} is missing. Run this in your project’s folder to write it."),
            "temet-work add .",
        ),
        Err(e) => Step::missing(name, format!("{shown} can’t be read: {e}"), ""),
    }
}

fn database(ground: &Ground) -> Step {
    let name = "Database";
    let file = ground.config.join("database");
    let in_config = || {
        std::fs::read_to_string(ground.config.join("config.toml"))
            .is_ok_and(|text| text.lines().any(|l| l.trim() == "[store]"))
    };
    if ground.database {
        Step::ready(name, "Chosen by TEMET_WORK_DATABASE")
    } else if file.exists() {
        Step::ready(name, format!("Chosen in {}", tilde(ground, &file)))
    } else if in_config() {
        Step::ready(name, "Chosen in the machine file")
    } else {
        Step::missing(
            name,
            "No database is chosen. This starts one in Docker or Podman.",
            "temet-work database start",
        )
    }
}

/// The installed service; none when its units are not on this machine.
fn service(ground: &Ground, socket: &Path, daemon: Option<&Path>, run: Run) -> Option<Step> {
    let name = SERVICE;
    let mut args = vec![
        "--user",
        "--no-ask-password",
        "show",
        "--property=LoadState,ActiveState,Listen,ExecStart",
    ];
    args.extend(UNITS);
    let text = run(Path::new("systemctl"), &args).ok()?;
    let all = |key: &str| -> Vec<&str> {
        text.lines()
            .filter_map(|l| l.strip_prefix(key))
            .map(str::trim)
            .collect()
    };
    let loaded = all("LoadState=");
    let program = all("ExecStart=")
        .iter()
        .find_map(|l| l.split("path=").nth(1)?.split(" ;").next())
        .map(PathBuf::from);
    if loaded.iter().all(|s| *s == "not-found") {
        return None;
    }
    let units = UNITS.join(" ");
    Some(if loaded.contains(&"masked") {
        Step::missing(
            name,
            "The service is turned off for this user.",
            &format!("systemctl --user unmask {units}"),
        )
    } else if loaded != ["loaded", "loaded"] {
        Step::missing(
            name,
            "Only part of the service is installed. Run this in a checkout of temet-work.",
            "scripts/install-daemon",
        )
    } else if !all("Listen=").contains(&format!("{} (Stream)", socket.display()).as_str()) {
        Step::missing(
            name,
            format!(
                "The service listens at another socket than {}.",
                socket.display()
            ),
            "systemctl --user edit --full temet-workd.socket",
        )
    } else if let Some(program) = program.filter(|p| !is_program(p)) {
        let found = daemon.map_or_else(String::new, |d| {
            format!(" Set ExecStart to {}.", d.display())
        });
        Step::missing(
            name,
            format!("It runs {}, which is not there.{found}", program.display()),
            "systemctl --user edit --full temet-workd.service",
        )
    } else if all("ActiveState=").contains(&"failed") {
        Step::missing(
            name,
            "systemd stopped it after too many failed starts. Run this once the cause is fixed.",
            &format!("systemctl --user reset-failed {units}"),
        )
    } else {
        let found = program_of(ground, &text);
        Step::ready(name, format!("Installed{found}"))
    })
}

/// The program the service runs, as the end of a sentence.
fn program_of(ground: &Ground, units: &str) -> String {
    units
        .lines()
        .filter_map(|l| l.strip_prefix("ExecStart="))
        .find_map(|l| l.split("path=").nth(1)?.split(" ;").next())
        .map_or_else(String::new, |p| {
            format!(", runs {}", tilde(ground, Path::new(p)))
        })
}

/// Runs `systemctl --user` with `args`.
pub(crate) fn systemctl(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("systemctl");
    command.args(["--user", "--no-ask-password"]).args(args);
    install::answer_of(command, Duration::from_secs(60))
}

/// The daemon's start records.
pub(crate) fn records() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    set("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|state| state.join("temet-work/starts"))
}

/// The last line of the start records at `path` that can be read.
pub(crate) fn last_mark(path: &Path) -> Option<Mark> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().rev().find_map(Mark::parse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt;

    const SOCKET: &str = "/run/watch/daemon.sock";

    fn units(load: &str, active: &str, listen: &str, program: &Path) -> String {
        format!(
            "LoadState={load}\nActiveState=inactive\nListen={listen} (Stream)\n\n\
             LoadState=loaded\nActiveState={active}\nExecStart={{ path={} ; argv[]=x ; }}\n",
            program.display()
        )
    }

    #[test]
    fn each_missing_part_has_its_command_and_a_ready_one_has_none() {
        let home = tempfile::tempdir().expect("a folder");
        let bin = home.path().join("bin");
        let ground = Ground {
            home: home.path().into(),
            config: home.path().join("config"),
            records: Some(home.path().join("starts")),
            folders: vec![bin.clone()],
            database: false,
            linux: true,
        };
        let daemon = bin.join("temet-workd");
        let asked = Cell::new(0);
        let look = |units: &str, cli: &str| {
            steps(&ground, Path::new(SOCKET), &|program, args| {
                asked.set(asked.get() + 1);
                if program == Path::new("systemctl") {
                    assert!(args.contains(&"show"), "it only reads: {args:?}");
                    return Ok(units.into());
                }
                assert_eq!(args, ["--version"]);
                Ok(if program.ends_with("temet-work") {
                    format!("temet-work {cli}\n")
                } else {
                    "temet-workd 1 (patrol)\n".into()
                })
            })
        };
        let of = |steps: &[Step], name: &str| {
            steps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("no {name}"))
                .clone()
        };

        let empty = look("LoadState=not-found\n\nLoadState=not-found\n", "");
        assert_eq!(asked.get(), 1, "a program that is not there is not run");
        for (name, command) in [
            ("Daemon", "cargo install"),
            ("Command line", "cargo install"),
            ("Machine file", "temet-work add ."),
            ("Database", "temet-work database start"),
        ] {
            let step = of(&empty, name);
            assert_eq!(step.state, State::Missing, "{name}");
            let given = step.command.expect(name);
            assert!(given.starts_with(command), "{name}: {given}");
        }

        let file = of(&empty, "Machine file").found;
        assert!(
            file.starts_with("~/config/config.toml is missing."),
            "{file}"
        );

        std::fs::create_dir_all(&bin).expect("folder");
        std::fs::create_dir_all(&ground.config).expect("folder");
        for program in ["temet-work", "temet-workd"] {
            let path = bin.join(program);
            std::fs::write(&path, "").expect("write");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        std::fs::write(ground.config.join("config.toml"), "[store]\n").expect("write");
        let counted = |steps| {
            Setup {
                steps,
                ..Setup::default()
            }
            .ready()
        };
        assert!(
            empty.iter().all(|s| s.name != SERVICE),
            "no service is no gap"
        );
        assert_eq!(counted(empty), (0, 4));
        let none = "LoadState=not-found\n\nLoadState=not-found\n";
        let start = of(&look(none, "1 (patrol)"), "Start");
        assert_eq!(start.state, State::Told);
        assert!(start.command.expect("the guide's").starts_with("hc run "));
        let whole = units("loaded", "inactive", SOCKET, &daemon);
        let ready = look(&whole, "1 (patrol)");
        assert!(
            ready
                .iter()
                .all(|s| s.state == State::Ready && s.command.is_none()),
            "{ready:?}"
        );
        assert_eq!(of(&ready, "Daemon").found, "1 (patrol), ~/bin/temet-workd");
        assert_eq!(
            of(&look(&whole, "2 (parade)"), "Command line").state,
            State::Differs
        );

        for (name, text, command) in [
            (
                "masked",
                units("masked", "inactive", SOCKET, &daemon),
                "unmask",
            ),
            (
                "elsewhere",
                units("loaded", "inactive", "/run/clacks.sock", &daemon),
                "temet-workd.socket",
            ),
            (
                "program gone",
                units("loaded", "inactive", SOCKET, Path::new("/no/temet-workd")),
                "temet-workd.service",
            ),
            (
                "stopped",
                units("loaded", "failed", SOCKET, &daemon),
                "reset-failed",
            ),
        ] {
            let step = of(&look(&text, "1 (patrol)"), "Service");
            assert_eq!(step.state, State::Missing, "{name}");
            assert!(step.command.expect(name).contains(command), "{name}");
        }

        let failed = Mark::Failed {
            at_ms: 5,
            why: "no database answers".into(),
        };
        std::fs::write(home.path().join("starts"), failed.line()).expect("write");
        let steps = look(&whole, "1 (patrol)");
        let step = of(&steps, "Last start");
        assert_eq!(counted(steps), (5, 5));
        assert_eq!(step.found, "It failed: no database answers");
        assert_eq!(step.state, State::Told, "no part of the setup");
    }
}
