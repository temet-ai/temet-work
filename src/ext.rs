//! Runtimes, runners and trackers from outside the repository: each `[[extension]]`
//! of the machine file is a program the daemon starts once and speaks to through the
//! subprocess bridge (`docs/extensions.md`).

use std::path::Path;

use crate::config::ExtensionConf;

#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
pub mod install;

/// The extensions this daemon started. Cloning shares their programs.
#[derive(Clone, Default)]
pub struct Extensions {
    #[cfg(feature = "harness-bridge")]
    pub(crate) runtimes: Vec<bridge::harness::Bridged>,
    #[cfg(feature = "runner-bridge")]
    pub(crate) runners: Vec<bridge::runner::Bridged>,
    #[cfg(feature = "tracker-bridge")]
    pub(crate) trackers: Vec<bridge::tracker::Bridged>,
}

impl Extensions {
    /// No extension: what a caller without a machine file has.
    pub fn none() -> Self {
        Self::default()
    }

    /// The runners started.
    #[cfg(feature = "runner-bridge")]
    pub fn runners(&self) -> &[bridge::runner::Bridged] {
        &self.runners
    }

    /// The same programs for a read-only run, such as `temet-work check`: a runtime or a
    /// tracker is asked nothing its `acts` holds. A runner's are held by its part.
    #[must_use]
    pub fn read_only(self) -> Self {
        Self {
            #[cfg(feature = "harness-bridge")]
            runtimes: self.runtimes.iter().map(|r| r.read_only()).collect(),
            #[cfg(feature = "tracker-bridge")]
            trackers: self.trackers.iter().map(|t| t.read_only()).collect(),
            ..self
        }
    }
}

/// How `e`, an entry of the machine file at `config`, is started: by its command, or as its
/// manifest says with what it is granted.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn launch(e: &ExtensionConf, config: &Path) -> Result<bridge::launch::Launch, String> {
    match &e.manifest {
        Some(manifest) => granted(&bridge::manifest::Manifest::read(manifest)?, e, config),
        None => Ok(e.command.clone().into()),
    }
}

/// How the extension of `manifest` is started with what `e` grants it. No grant reaches the
/// machine file at `config` or this machine's temet-work configuration, which holds the
/// person token.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn granted(
    manifest: &bridge::manifest::Manifest,
    e: &ExtensionConf,
    config: &Path,
) -> Result<bridge::launch::Launch, String> {
    use bridge::manifest::{Asked, Entry};
    let grants = e.grants.clone();
    let entry = Entry {
        family: e.family.clone(),
        acts: e.acts.clone(),
        grants: Asked {
            net: grants.net,
            commands: grants.commands,
            read: grants.read,
            write: grants.write,
            env: grants.env,
            secrets: Vec::new(),
        },
        secrets: grants.secrets,
    };
    let ours = crate::config::default_config();
    let kept_out: Vec<_> = ours
        .parent()
        .into_iter()
        .chain([config])
        .map(Into::into)
        .collect();
    manifest.granted(&entry, &kept_out)
}

/// `NAME=REF` as the name of a secret in a manifest and where it is.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn named_secret(text: &str) -> Option<(String, String)> {
    let (name, reference) = text.split_once('=')?;
    let named = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    named.then(|| (name.into(), reference.into()))
}

/// [`start_from`], for the machine file this process reads ([`crate::config::machine_file`]).
pub fn start(conf: &[ExtensionConf]) -> Result<Extensions, String> {
    start_from(conf, &crate::config::machine_file())
}

/// Starts each extension of `conf`, the machine file at `config`, and asks it what it is. One
/// that cannot be started, or is of another family or of a major version this build does not
/// speak, is refused in one line naming it, and none is kept.
pub fn start_from(conf: &[ExtensionConf], config: &Path) -> Result<Extensions, String> {
    let mut out = Extensions::default();
    for e in conf {
        one(&mut out, e, config).map_err(|why| format!("[[extension]] {}: {why}", e.id))?;
    }
    Ok(out)
}

/// Starts `e`, an entry of the machine file at `config`, and adds it to `out`.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn one(out: &mut Extensions, e: &ExtensionConf, config: &Path) -> Result<(), String> {
    add(out, e, || launch(e, config))
}

#[cfg(not(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
)))]
fn one(_: &mut Extensions, e: &ExtensionConf, _: &Path) -> Result<(), String> {
    Err(unbuilt(&e.family))
}

/// Starts `e` as `launch` says and adds it to `out`.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn add(
    out: &mut Extensions,
    e: &ExtensionConf,
    launch: impl FnOnce() -> Result<bridge::launch::Launch, String>,
) -> Result<(), String> {
    match e.family.as_str() {
        #[cfg(feature = "harness-bridge")]
        "runtime" => out.runtimes.push(bridge::harness::start(&e.id, launch()?)?),
        #[cfg(feature = "runner-bridge")]
        "runner" => out.runners.push(bridge::runner::start(&e.id, launch()?)?),
        #[cfg(feature = "tracker-bridge")]
        "tracker" => {
            let tracker = bridge::tracker::start(&e.id, launch()?, e.secret.clone())?;
            out.trackers.push(tracker);
        }
        other => return Err(unbuilt(other)),
    }
    Ok(())
}

/// Why this build starts no extension of `family`.
fn unbuilt(family: &str) -> String {
    let bridge = match family {
        "runtime" => "harness-bridge",
        "runner" => "runner-bridge",
        "tracker" => "tracker-bridge",
        other => return format!("family is runtime, runner or tracker, not \"{other}\""),
    };
    format!("this build has no bridge for a {family}: it was built without {bridge}")
}

/// How `temet-work ext test` is called.
pub const USAGE: &str = "usage: temet-work ext test [--project NAME] [--writable KEY] \
                         [--secret REF] [--env NAME]... PROGRAM [ARG...], where a \
                         temet-ext.toml or its folder stands for the program it names";

/// What `ext test` is told before its program: for a tracker, the project the checks read,
/// the issue they may change and where its token is; for a manifest, the variables of this
/// shell it gets.
#[derive(Default)]
#[cfg_attr(
    not(all(
        feature = "ext-test",
        feature = "harness-bridge",
        feature = "runner-bridge",
        feature = "tracker-bridge"
    )),
    allow(dead_code)
)]
struct Options {
    project: Option<String>,
    writable: Option<String>,
    secret: Option<String>,
    env: Vec<String>,
}

/// Why `args`, what follows `ext test`, is not a command line `ext test`
/// takes, in the usage's words: a wrong command line, which exits 2.
pub fn wrong_command_line(args: &[String]) -> Option<String> {
    options(args).err()
}

/// The options before the program, and the program with its arguments.
fn options(args: &[String]) -> Result<(Options, &[String]), String> {
    let mut found = Options::default();
    let mut rest = args;
    while let Some((flag, after)) = rest.split_first() {
        if !matches!(
            flag.as_str(),
            "--project" | "--writable" | "--secret" | "--env"
        ) {
            break;
        }
        let (value, after) = after
            .split_first()
            .ok_or_else(|| format!("{flag} takes a value; {USAGE}"))?;
        match flag.as_str() {
            "--project" => found.project = Some(value.clone()),
            "--writable" => found.writable = Some(value.clone()),
            "--secret" => found.secret = Some(value.clone()),
            _ => found.env.push(value.clone()),
        }
        rest = after;
    }
    if rest.is_empty() {
        return Err(USAGE.into());
    }
    Ok((found, rest))
}

/// The tracker contract's project and the issue it may change, from the
/// options.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
struct Given {
    project: String,
    writable: Option<String>,
}

#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
impl temet_work_conformance::tracker::Harness for Given {
    fn project(&self) -> String {
        self.project.clone()
    }

    fn writable_issue(&self) -> Option<String> {
        self.writable.clone()
    }
}

/// `temet-work ext test [--project NAME] [--writable KEY] [--secret REF] PROGRAM
/// [ARG...]`: runs the family's contract checks through the bridge, tracker checks
/// changing only the issue `--writable` names, and gives `pass: ...` or the failed check.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
pub fn test(args: &[String]) -> Result<String, String> {
    let (mut given, command) = options(args).map_err(|e| format!("fail: {e}"))?;
    let program = &command[0];
    let path = Path::new(program);
    let (id, launch) = if path.is_dir() || path.ends_with(bridge::manifest::FILE) {
        let asked = for_a_test(path, command, given.secret.take(), given.env)
            .map_err(|e| format!("fail: {e}"))?;
        (
            asked.id.clone(),
            launch(&asked, &crate::config::machine_file()).map_err(|e| format!("fail: {e}"))?,
        )
    } else if !given.env.is_empty() {
        return Err(format!(
            "fail: --env is for a manifest, which asks for variables by name; {program} is a \
             program"
        ));
    } else {
        let id = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| program.clone());
        let command = from_here(command).map_err(|e| format!("fail: {e}"))?;
        (id, command.into())
    };
    let found = bridge::rpc::Rpc::new(&id, "", 0, 0, launch.clone())
        .discovered()
        .map_err(|why| format!("fail: {why}"))?;
    let for_tracker = given.project.is_some() || given.writable.is_some() || given.secret.is_some();
    if for_tracker && found.family != "tracker" {
        return Err(format!(
            "fail: --project, --writable and --secret are for a tracker; {program} is a {} \
             extension",
            found.family
        ));
    }
    let checked = match found.family.as_str() {
        "harness" => {
            let runtime =
                bridge::harness::start(&id, launch).map_err(|why| format!("fail: {why}"))?;
            temet_work_conformance::harness::check(&runtime)
        }
        "runner" => {
            let runner =
                bridge::runner::start(&id, launch).map_err(|why| format!("fail: {why}"))?;
            let polled = runner.clone();
            let mut plain = temet_work_conformance::runner::Plain {
                folder: std::env::current_dir().map_err(|e| format!("fail: {e}"))?,
                settle: move || polled.poll(),
            };
            temet_work_conformance::runner::check(&runner, &mut plain)
        }
        "tracker" => {
            let project = given
                .project
                .ok_or("fail: a tracker is checked in a project: give --project NAME")?;
            if let Some(reference) = &given.secret {
                bridge::tracker::resolve(reference).map_err(|why| format!("fail: {why}"))?;
            }
            let mut tracker = bridge::tracker::start(&id, launch, given.secret)
                .map_err(|why| format!("fail: {why}"))?;
            if given.writable.is_none() {
                tracker = tracker.read_only();
            }
            temet_work_conformance::tracker::check(
                &tracker,
                &Given {
                    project,
                    writable: given.writable,
                },
            )
        }
        other => {
            return Err(format!(
                "fail: {program} is a {other} extension; ext test checks harness, runner and \
                 tracker extensions"
            ));
        }
    };
    checked
        .map(|()| format!("pass: {program}, {}", found.protocol))
        .map_err(|step| format!("fail: {} contract: {step}", found.family))
}

/// The extension of the manifest at `path` as `ext test` starts it: granted the hosts,
/// programs and paths it asks for, the variables `env` alone, and `secret` as its one secret.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn for_a_test(
    path: &Path,
    command: &[String],
    secret: Option<String>,
    env: Vec<String>,
) -> Result<ExtensionConf, String> {
    let manifest = bridge::manifest::Manifest::read(path)?;
    if command.len() > 1 {
        return Err("a manifest's run has its arguments; give none after it".into());
    }
    let secrets = match (secret, manifest.asks.secrets.as_slice()) {
        (None, _) => Default::default(),
        (Some(reference), [name]) => [(name.clone(), reference)].into(),
        (Some(_), asked) => {
            return Err(format!(
                "--secret is for the one secret a manifest asks for; this one asks for {}",
                asked.len()
            ));
        }
    };
    let asks = manifest.asks;
    if let Some(name) = env.iter().find(|name| !asks.env.contains(name)) {
        return Err(format!(
            "--env {name}: its manifest asks for no such variable"
        ));
    }
    Ok(ExtensionConf {
        family: manifest.family,
        id: manifest.id,
        manifest: Some(manifest.file),
        grants: crate::config::ExtensionGrants {
            net: asks.net,
            commands: asks.commands,
            read: asks.read,
            write: asks.write,
            env,
            secrets,
        },
        ..ExtensionConf::default()
    })
}

/// `command` with a program given as a relative path (`./my-ext`) made absolute from
/// the current folder. A bare name is left to be found on `PATH`.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn from_here(command: &[String]) -> Result<Vec<String>, String> {
    let mut out = command.to_vec();
    if let Some(program) = out.first_mut() {
        let path = Path::new(program.as_str());
        if path.is_relative() && path.components().count() > 1 {
            let here = std::env::current_dir()
                .map_err(|e| format!("cannot read the current folder: {e}"))?;
            *program = here.join(path).to_string_lossy().into_owned();
        }
    }
    Ok(out)
}

/// `temet-work ext test` in a build without the bridges or the checks.
#[cfg(not(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
)))]
pub fn test(args: &[String]) -> Result<String, String> {
    options(args).map_err(|e| format!("fail: {e}"))?;
    Err(
        "fail: this build has no ext test: it was built without ext-test, harness-bridge, \
         runner-bridge and tracker-bridge"
            .into(),
    )
}
