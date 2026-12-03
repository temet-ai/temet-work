//! Runtimes and runners from outside the repository: each `[[extension]]` of
//! the machine file is a program the daemon starts once, when it starts, and
//! speaks to through the subprocess bridge (`crates/services/bridge`). Its id
//! becomes a value of the `runtime` or `runner` setting. `temet-work ext test`
//! runs a family's contract checks through the same bridge
//! (`docs/extensions.md`).

use crate::config::ExtensionConf;

/// The extensions this daemon started. Cloning shares their programs.
#[derive(Clone, Default)]
pub struct Extensions {
    #[cfg(feature = "harness-bridge")]
    pub(crate) runtimes: Vec<bridge::harness::Bridged>,
    #[cfg(feature = "runner-bridge")]
    pub(crate) runners: Vec<bridge::runner::Bridged>,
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
            other => Err(format!("family is runtime or runner, not \"{other}\"")),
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

/// `temet-work ext test PROGRAM [ARG...]`: asks the program what it is, then
/// runs its family's contract checks through the bridge, with no daemon and no
/// live service. The checks' inputs are the briefs and starts the conformance
/// crate makes. Gives `pass: PROGRAM, FAMILY/VERSION`, or the line that says
/// which check failed and at which step.
#[cfg(all(
    feature = "ext-test",
    feature = "harness-bridge",
    feature = "runner-bridge"
))]
pub fn test(command: &[String]) -> Result<String, String> {
    let program = command
        .first()
        .ok_or("usage: temet-work ext test PROGRAM [ARG...]")?;
    let id = std::path::Path::new(program)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.clone());
    let command = &from_here(command).map_err(|e| format!("fail: {e}"))?;
    let found = bridge::rpc::Rpc::new(&id, "", 0, 0, command.to_vec())
        .discovered()
        .map_err(|why| format!("fail: {why}"))?;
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
        other => {
            return Err(format!(
                "fail: {program} is a {other} extension; ext test checks harness and runner \
                 extensions"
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
    feature = "runner-bridge"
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
    feature = "runner-bridge"
)))]
pub fn test(_command: &[String]) -> Result<String, String> {
    Err(
        "fail: this build has no ext test: it was built without ext-test, harness-bridge and \
         runner-bridge"
            .into(),
    )
}
