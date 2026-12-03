//! Runtimes, runners and trackers from outside the repository: each
//! `[[extension]]` of the machine file is a program the daemon starts once,
//! when it starts, and speaks to through the subprocess bridge
//! (`crates/services/bridge`). A runtime's or runner's id becomes a value of
//! the `runtime` or `runner` setting; a tracker's id is a tracker a project's
//! own file or an area names. `temet-work ext test` runs a family's contract
//! checks through the same bridge (`docs/extensions.md`).

use crate::config::ExtensionConf;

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
}

/// Starts each extension of `conf` and asks it what it is. One that cannot be
/// started, or is of another family or of a major version this build does not
/// speak, is refused in one line naming it, and none is kept.
pub fn start(conf: &[ExtensionConf]) -> Result<Extensions, String> {
    let mut out = Extensions::default();
    for e in conf {
        let added = match e.family.as_str() {
            "runtime" => runtime(&mut out, e),
            "runner" => runner(&mut out, e),
            "tracker" => tracker(&mut out, e),
            other => Err(format!(
                "family is runtime, runner or tracker, not \"{other}\""
            )),
        };
        added.map_err(|why| format!("[[extension]] {}: {why}", e.id))?;
    }
    Ok(out)
}

#[cfg(feature = "harness-bridge")]
fn runtime(out: &mut Extensions, e: &ExtensionConf) -> Result<(), String> {
    out.runtimes
        .push(bridge::harness::start(&e.id, e.command.clone())?);
    Ok(())
}

#[cfg(not(feature = "harness-bridge"))]
fn runtime(_: &mut Extensions, _: &ExtensionConf) -> Result<(), String> {
    Err("this build has no bridge for runtimes: it was built without harness-bridge".into())
}

#[cfg(feature = "runner-bridge")]
fn runner(out: &mut Extensions, e: &ExtensionConf) -> Result<(), String> {
    out.runners
        .push(bridge::runner::start(&e.id, e.command.clone())?);
    Ok(())
}

#[cfg(not(feature = "runner-bridge"))]
fn runner(_: &mut Extensions, _: &ExtensionConf) -> Result<(), String> {
    Err("this build has no bridge for runners: it was built without runner-bridge".into())
}

#[cfg(feature = "tracker-bridge")]
fn tracker(out: &mut Extensions, e: &ExtensionConf) -> Result<(), String> {
    out.trackers.push(bridge::tracker::start(
        &e.id,
        e.command.clone(),
        e.secret.clone(),
    )?);
    Ok(())
}

#[cfg(not(feature = "tracker-bridge"))]
fn tracker(_: &mut Extensions, _: &ExtensionConf) -> Result<(), String> {
    Err("this build has no bridge for trackers: it was built without tracker-bridge".into())
}

/// How `temet-work ext test` is called.
pub const USAGE: &str =
    "usage: temet-work ext test [--project NAME] [--writable KEY] [--secret REF] PROGRAM [ARG...]";

/// What `ext test` is told about a tracker before its program: the project
/// the checks read, the issue they may change, and where its token is.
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
        let slot = match flag.as_str() {
            "--project" => &mut found.project,
            "--writable" => &mut found.writable,
            "--secret" => &mut found.secret,
            _ => break,
        };
        let (value, after) = after
            .split_first()
            .ok_or_else(|| format!("{flag} takes a value; {USAGE}"))?;
        *slot = Some(value.clone());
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

/// `temet-work ext test [--project NAME] [--writable KEY] [--secret REF]
/// PROGRAM [ARG...]`: asks the program what it is, then runs its family's
/// contract checks through the bridge, with no daemon and no live service.
/// A runtime's and a runner's inputs are the briefs and starts the
/// conformance crate makes; a tracker's are the project `--project` names, and
/// the issue `--writable` names, which the checks retitle, comment on, close
/// and reopen, and they file an issue; without it they only read. `--secret`
/// says where a tracker's token is, as the machine file's `secret` does.
/// Gives `pass: PROGRAM, FAMILY/VERSION`, or the line that says which check
/// failed and at which step.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
pub fn test(args: &[String]) -> Result<String, String> {
    let (given, command) = options(args).map_err(|e| format!("fail: {e}"))?;
    let program = &command[0];
    let id = std::path::Path::new(program)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.clone());
    let command = &from_here(command).map_err(|e| format!("fail: {e}"))?;
    let found = bridge::rpc::Rpc::new(&id, "", 0, 0, command.to_vec())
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
            let runtime = bridge::harness::start(&id, command.to_vec())
                .map_err(|why| format!("fail: {why}"))?;
            temet_work_conformance::harness::check(&runtime)
        }
        "runner" => {
            let runner = bridge::runner::start(&id, command.to_vec())
                .map_err(|why| format!("fail: {why}"))?;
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
            let tracker = bridge::tracker::start(&id, command.to_vec(), given.secret)
                .map_err(|why| format!("fail: {why}"))?;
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

/// `command` with a program given as a relative path (`./my-ext`,
/// `tests/ext/runtime/nobby`) made absolute from the current folder, since the
/// bridge starts the program in the home folder. A bare name is left to be
/// found on `PATH`.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn from_here(command: &[String]) -> Result<Vec<String>, String> {
    let mut out = command.to_vec();
    if let Some(program) = out.first_mut() {
        let path = std::path::Path::new(program.as_str());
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
