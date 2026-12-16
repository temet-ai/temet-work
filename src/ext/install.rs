//! `temet-work ext install`: shows a person what an extension's manifest asks for and, once
//! they agree, adds it to the machine file with each grant written out, so a manifest that
//! later asks for more gets no more.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bridge::confine;
use bridge::manifest::Manifest;
use temet_work_core::files::{self, File};

use crate::config::{Config, ExtensionConf, ExtensionGrants, secret_reference};

/// How `temet-work ext install` is called.
pub const USAGE: &str = "usage: temet-work ext install [--config FILE] [--secret NAME=REF]... PATH, \
                         where PATH is a temet-ext.toml or its folder";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub struct Wanted {
    path: PathBuf,
    config: PathBuf,
    secrets: BTreeMap<String, String>,
}

/// Asks the person one question and gives their answer, one line.
pub type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<String, String>;

/// The words after `ext install`, or why they are not a command line it takes.
pub fn wanted(args: &[String]) -> Result<Wanted, String> {
    let mut config = crate::config::default_config();
    let mut secrets = BTreeMap::new();
    let mut rest = args;
    loop {
        match rest {
            [flag, file, after @ ..] if flag == "--config" => {
                config = file.into();
                rest = after;
            }
            [flag, secret, after @ ..] if flag == "--secret" => {
                let (name, reference) = super::named_secret(secret)
                    .ok_or_else(|| format!("--secret takes NAME=REF; {USAGE}"))?;
                secrets.insert(name, reference);
                rest = after;
            }
            [path] if !path.starts_with('-') => {
                return Ok(Wanted {
                    path: path.into(),
                    config,
                    secrets,
                });
            }
            _ => return Err(USAGE.into()),
        }
    }
}

/// Shows through `show` what the manifest asks for, asks whether to grant it, and adds the
/// extension to the machine file only on a `yes`. Gives what it did, or why it did nothing.
pub fn install(wanted: Wanted, show: &mut dyn FnMut(&str), ask: Ask<'_>) -> Result<String, String> {
    let manifest = Manifest::read(&wanted.path)?;
    let at = wanted.config.display().to_string();
    let before = machine_text(&wanted.config)?;
    let parsed = Config::parse(&before).map_err(|e| format!("{at}: {e}"))?;
    if parsed.extensions.iter().any(|e| e.id == manifest.id) {
        return Err(format!(
            "{at} has an [[extension]] {} already; remove it there to install it again",
            manifest.id
        ));
    }
    let strange = |name: &&String| !manifest.asks.secrets.contains(*name);
    if let Some(name) = wanted.secrets.keys().find(strange) {
        return Err(format!("its manifest asks for no secret {name}"));
    }
    show(&manifest.preview(confine::here()?)?);
    let mut secrets = BTreeMap::new();
    for name in &manifest.asks.secrets {
        let given = match wanted.secrets.get(name) {
            Some(given) => given.clone(),
            None => ask(&format!(
                "Where is the secret {name}? env:NAME or file:PATH, or nothing to leave it out"
            ))?,
        };
        let given = given.trim();
        if !given.is_empty() {
            let reference = secret_reference(&given.into(), &format!("the secret {name}:"))?;
            secrets.insert(name.clone(), reference);
        }
    }
    let agreed = ask(&format!(
        "Add {} to {at} with all of this? yes or no",
        manifest.id
    ))?;
    if !matches!(agreed.trim().to_lowercase().as_str(), "y" | "yes") {
        return Err(format!("nothing was added to {at}"));
    }
    let asks = manifest.asks.clone();
    let conf = ExtensionConf {
        family: manifest.family.clone(),
        id: manifest.id.clone(),
        manifest: Some(manifest.file.clone()),
        acts: manifest.acts.iter().cloned().collect(),
        grants: ExtensionGrants {
            net: asks.net,
            commands: asks.commands,
            read: asks.read,
            write: asks.write,
            env: asks.env,
            secrets,
        },
        ..ExtensionConf::default()
    };
    let gap = if before.is_empty() || before.ends_with("\n\n") {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let after = format!("{before}{gap}{}", entry(&conf));
    let read = Config::parse(&after).map_err(|e| format!("{at}: {e}"))?;
    if read.extensions.last() != Some(&conf) {
        return Err(format!(
            "{at}: the entry does not read back as it was agreed"
        ));
    }
    unchanged(&manifest, &wanted.config, &before)?;
    let mut started = super::Extensions::none();
    super::add(&mut started, &conf, || {
        super::granted(&manifest, &conf, &wanted.config)
    })?;
    crate::parts_with_extensions(None, &started)?;
    unchanged(&manifest, &wanted.config, &before)?;
    crate::onboard::write_whole(&wanted.config, &after)?;
    Ok(format!(
        "added {} to {at}; the daemon starts it when it starts again. To grant less, shorten or \
         remove a line of its [extension.grants]",
        conf.id
    ))
}

/// Refuses to go on when the manifest shown or the machine file it goes in has changed.
fn unchanged(shown: &Manifest, config: &Path, before: &str) -> Result<(), String> {
    let changed = |path: &Path| {
        format!(
            "{} changed after it was shown; nothing was added",
            path.display()
        )
    };
    if Manifest::read(&shown.file).as_ref() != Ok(shown) {
        return Err(changed(&shown.file));
    }
    if machine_text(config)? != before {
        return Err(changed(config));
    }
    Ok(())
}

/// The machine file's text, empty when there is none yet.
fn machine_text(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `conf` as the machine file writes it, each key with its comment.
fn entry(conf: &ExtensionConf) -> String {
    use toml::Value;
    let text = |t: &str| Value::String(t.into());
    let texts = |list: &[String]| Value::Array(list.iter().map(|t| text(t)).collect());
    let mut out = String::from("[[extension]]\n");
    let mut line = |table: &str, key: &str, value: Value| {
        let comment = files::comment(File::Machine, table, key);
        out.push_str(&format!("{key} = {value}  # {comment}\n"));
    };
    line("extension", "family", text(&conf.family));
    line("extension", "id", text(&conf.id));
    if let Some(manifest) = &conf.manifest {
        line("extension", "manifest", text(&manifest.to_string_lossy()));
    }
    if !conf.acts.is_empty() {
        line("extension", "acts", texts(&conf.acts));
    }
    out.push_str("\n[extension.grants]\n");
    let grants = &conf.grants;
    let commands = grants.commands.iter().map(|c| texts(c)).collect();
    let secrets = grants.secrets.iter();
    for (key, value, empty) in [
        ("net", texts(&grants.net), grants.net.is_empty()),
        (
            "commands",
            Value::Array(commands),
            grants.commands.is_empty(),
        ),
        ("read", texts(&grants.read), grants.read.is_empty()),
        ("write", texts(&grants.write), grants.write.is_empty()),
        ("env", texts(&grants.env), grants.env.is_empty()),
        (
            "secrets",
            Value::Table(secrets.map(|(k, v)| (k.clone(), text(v))).collect()),
            grants.secrets.is_empty(),
        ),
    ] {
        if !empty {
            let comment = files::comment(File::Machine, "extension.grants", key);
            out.push_str(&format!("{key} = {value}  # {comment}\n"));
        }
    }
    out
}
