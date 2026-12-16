//! An extension's manifest, `temet-ext.toml` beside its program: what it is and what it
//! asks for. [`Manifest::granted`] turns it and the machine file's grants, which may only
//! narrow it, into a [`Launch`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use crate::confine::{Confined, LIBRARIES, NETWORK};
use crate::launch::{Granted, Launch, Place, too_wide};
use crate::secret::{Secret, whole};

/// The manifest's file name.
pub const FILE: &str = "temet-ext.toml";

/// The most items one list of grants holds.
const ITEMS: usize = 64;

/// The most words a command pattern has, its program among them.
const ARGUMENTS: usize = 32;

/// What a manifest asks for, or the machine file grants, as written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// Hosts, each a name or `*.DOMAIN`.
    pub net: Vec<String>,
    /// Programs it starts, each with its arguments: `*` is any one, and any number at the end.
    pub commands: Vec<Vec<String>>,
    /// Paths it reads: whole, under `~/`, beside the manifest as `./`, or `{folder}`.
    pub read: Vec<String>,
    /// Paths it reads and changes, written the same way.
    pub write: Vec<String>,
    /// The daemon's variables it gets.
    pub env: Vec<String>,
    /// The secrets it is sent, by name.
    pub secrets: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    id: String,
    version: String,
    family: String,
    protocol: String,
    run: Vec<String>,
    #[serde(default)]
    acts: Vec<String>,
    #[serde(default)]
    grants: WrittenGrants,
}

#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
struct WrittenGrants {
    net: Vec<String>,
    commands: Vec<Vec<String>>,
    read: Vec<String>,
    write: Vec<String>,
    env: Vec<String>,
    secrets: Vec<String>,
}

/// A manifest this build can run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The file.
    pub file: PathBuf,
    /// The extension's id, a plain name.
    pub id: String,
    /// Its own version, in its own words.
    pub version: String,
    /// `runtime`, `runner` or `tracker`.
    pub family: String,
    /// The contract it speaks, as `discover` answers it.
    pub protocol: String,
    /// Its calls that change something, as `FAMILY.METHOD`.
    pub acts: BTreeSet<String>,
    /// What it asks for.
    pub asks: Asked,
    /// The program, beside the manifest, and its arguments.
    run: Vec<String>,
}

/// What the machine file says of an extension with a manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Its family, which must be the manifest's.
    pub family: String,
    /// The calls held back beside the manifest's own `acts`.
    pub acts: Vec<String>,
    /// What is granted. [`Entry::secrets`] takes the place of its own `secrets`.
    pub grants: Asked,
    /// Where each granted secret is, by its name in the manifest.
    pub secrets: BTreeMap<String, String>,
}

/// A family this build speaks: its name on the wire, its version and its schema.
type Contract = (&'static str, u32, u32, fn() -> serde_json::Value);

/// The contract of the manifest family `family`, if this build has its bridge.
fn contract(family: &str) -> Option<Contract> {
    match family {
        #[cfg(feature = "harness")]
        "runtime" => {
            use harness::wire::{FAMILY, MAJOR, MINOR, schema};
            Some((FAMILY, MAJOR, MINOR, schema))
        }
        #[cfg(feature = "runner")]
        "runner" => {
            use runner::wire::{FAMILY, MAJOR, MINOR, schema};
            Some((FAMILY, MAJOR, MINOR, schema))
        }
        #[cfg(feature = "tracker")]
        "tracker" => {
            use tracker::wire::{FAMILY, MAJOR, MINOR, schema};
            Some((FAMILY, MAJOR, MINOR, schema))
        }
        _ => None,
    }
}

/// The methods the contract `schema` names.
fn methods(schema: &serde_json::Value) -> BTreeSet<&str> {
    schema["$defs"]["Request"]["oneOf"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["properties"]["method"]["const"].as_str())
        .collect()
}

/// Whether `text` would show as anything but itself on a terminal.
fn hides(text: &str) -> bool {
    text.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    })
}

fn plain_name(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn variable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Asked {
    /// Every text of it with the name of its list, for a check of each.
    fn texts(&self) -> impl Iterator<Item = (&'static str, &String)> {
        [
            ("net", &self.net),
            ("read", &self.read),
            ("write", &self.write),
            ("env", &self.env),
            ("secrets", &self.secrets),
        ]
        .into_iter()
        .flat_map(|(name, list)| list.iter().map(move |t| (name, t)))
        .chain(self.commands.iter().flatten().map(|t| ("commands", t)))
    }

    /// Refuses what no extension may ask for, whoever wrote it.
    fn check(&self, beside: &Path) -> Result<(), String> {
        for (list, text) in self.texts() {
            if text.is_empty() || hides(text) {
                return Err(format!(
                    "{list} has an empty text or one with characters a terminal does not show"
                ));
            }
        }
        let lists = [&self.net, &self.read, &self.write, &self.env, &self.secrets];
        if lists.iter().any(|l| l.len() > ITEMS) || self.commands.len() > ITEMS {
            return Err(format!("a list has over {ITEMS} items"));
        }
        for host in &self.net {
            let name = host.strip_prefix("*.").unwrap_or(host);
            let named = |part: &str| {
                !part.is_empty()
                    && part
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            };
            if !name.split('.').all(named) {
                return Err(format!(
                    "net takes host names, such as api.example.com or *.example.com, not {host}"
                ));
            }
        }
        for command in &self.commands {
            let Some(program) = command.first() else {
                return Err("commands has one with no program".into());
            };
            if program.contains('*') {
                return Err(format!("commands names the program itself, not {program}"));
            }
            if command.len() > ARGUMENTS {
                return Err(format!(
                    "{program} has over {ARGUMENTS} arguments in commands"
                ));
            }
            if program.contains('/') && written(program, beside)? == Place::Folder {
                return Err(format!("{program} is a folder, not a program"));
            }
        }
        for path in self.read.iter().chain(&self.write) {
            written(path, beside)?;
        }
        for name in self.env.iter().chain(&self.secrets) {
            if !variable(name) {
                return Err(format!("{name} is not a variable's name"));
            }
            if name.starts_with("TEMET_WORK_") {
                return Err(format!(
                    "{name} is temet-work's own and no extension gets it"
                ));
            }
        }
        if let Some(both) = self.env.iter().find(|n| self.secrets.contains(n)) {
            return Err(format!(
                "{both} is in env and in secrets: a secret is sent with each call and is never a \
                 variable"
            ));
        }
        Ok(())
    }
}

/// `text`, a path as a manifest or the machine file writes it, from the manifest's folder
/// `beside`, with no link followed. One that climbs or is too wide is refused.
fn written(text: &str, beside: &Path) -> Result<Place, String> {
    if text == "{folder}" {
        return Ok(Place::Folder);
    }
    let wrong = || {
        format!(
            "{text} is not a whole path, one under ~/, one beside the manifest as ./NAME, or \
             {{folder}}, with no .."
        )
    };
    let from = |folder: &Path, rest: &str| {
        (!rest.is_empty() && !rest.starts_with('/')).then(|| folder.join(rest))
    };
    let path = if let Some(rest) = text.strip_prefix("~/") {
        let home =
            std::env::home_dir().ok_or_else(|| format!("{text}: there is no home folder"))?;
        from(&home, rest).ok_or_else(wrong)?
    } else if let Some(rest) = text.strip_prefix("./") {
        from(beside, rest).ok_or_else(wrong)?
    } else {
        PathBuf::from(text)
    };
    let climbs = path.components().any(|c| c == Component::ParentDir);
    if !path.is_absolute() || climbs || text.contains(['{', '}']) {
        return Err(wrong());
    }
    let path: PathBuf = path.components().collect();
    if too_wide(&path) {
        return Err(format!(
            "{text} is too wide: it holds your whole home folder"
        ));
    }
    Ok(Place::At(path))
}

/// The place `text` names once its links are followed, which is what a grant reaches. It must
/// be there, and one written as `./NAME` must still be in the manifest's folder.
fn real(text: &str, beside: &Path) -> Result<Place, String> {
    let Place::At(path) = written(text, beside)? else {
        return Ok(Place::Folder);
    };
    let path = path
        .canonicalize()
        .map_err(|e| format!("{text}: {}", e.kind()))?;
    if text.starts_with("./") && !path.starts_with(beside) {
        return Err(format!(
            "{text} is a link out of the manifest's folder, to {}",
            path.display()
        ));
    }
    if too_wide(&path) {
        return Err(format!(
            "{text} is too wide: it holds your whole home folder"
        ));
    }
    Ok(Place::At(path))
}

/// The program of a command: a name found on the extension's `PATH`, or the file a path
/// leads to.
fn program_path(text: &str, beside: &Path) -> Result<String, String> {
    if !text.contains('/') {
        return Ok(text.into());
    }
    match real(text, beside)? {
        Place::At(path) => Ok(path.to_string_lossy().into_owned()),
        Place::Folder => Err(format!("{text} is a folder, not a program")),
    }
}

/// Whether the command `narrow` is one the pattern `wide` allows.
fn covers(wide: &[String], narrow: &[String]) -> bool {
    match (wide, narrow) {
        ([], []) => true,
        ([last], _) if last == "*" => true,
        ([w, wide @ ..], [n, narrow @ ..]) => {
            let any_number = n == "*" && narrow.is_empty();
            (w == n || w == "*") && !any_number && covers(wide, narrow)
        }
        _ => false,
    }
}

/// Whether the host `narrow` is one `wide` allows.
fn hosts(wide: &str, narrow: &str) -> bool {
    wide == narrow
        || wide
            .strip_prefix('*')
            .is_some_and(|domain| narrow.ends_with(domain))
}

/// Whether the path `narrow` is at or under one of `wide`.
fn under(wide: &[Place], narrow: &Place) -> bool {
    wide.iter().any(|w| match (w, narrow) {
        (Place::At(w), Place::At(n)) => n.starts_with(w),
        (w, n) => w == n,
    })
}

impl Manifest {
    /// The manifest at `path`, which is it or its folder, or why this build does not run it.
    pub fn read(path: &Path) -> Result<Self, String> {
        let file = if path.is_dir() {
            path.join(FILE)
        } else {
            path.to_path_buf()
        };
        let at = file.display();
        let file = file
            .canonicalize()
            .map_err(|e| format!("{at}: no manifest: {}", e.kind()))?;
        let text = whole(&file, |_| Ok(())).map_err(|why| format!("{at}: {why}"))?;
        Self::parse(&text, &file).map_err(|why| format!("{at}: {why}"))
    }

    /// The manifest `text`, kept at `file`.
    fn parse(text: &str, file: &Path) -> Result<Self, String> {
        let written: Written = toml::from_str(text)
            .map_err(|e| format!("the manifest does not parse: {}", e.message()))?;
        let beside = file.parent().ok_or("the manifest is in no folder")?;
        let asks = Asked {
            net: written.grants.net,
            commands: written.grants.commands,
            read: written.grants.read,
            write: written.grants.write,
            env: written.grants.env,
            secrets: written.grants.secrets,
        };
        let shown = [&written.version, &written.protocol, &written.family];
        if shown
            .into_iter()
            .chain(&written.run)
            .chain(&written.acts)
            .any(|t| t.is_empty() || hides(t))
        {
            return Err("a text is empty or has characters a terminal does not show".into());
        }
        if !plain_name(&written.id) {
            return Err(
                "the id takes letters, digits, -, _ and ., and starts with a letter or digit"
                    .into(),
            );
        }
        let Some((family, major, minor, schema)) = contract(&written.family) else {
            return Err(format!(
                "this build runs no {} extension; a manifest's family is runtime, runner or \
                 tracker",
                written.family
            ));
        };
        let spoken = written
            .protocol
            .strip_prefix(family)
            .and_then(|v| v.strip_prefix('/')?.split_once('.'))
            .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
        let theirs = match spoken {
            Some((m, theirs)) if m == major => theirs,
            _ => {
                return Err(format!(
                    "its protocol is {}; this build speaks {family}/{major}.{minor} for a {}",
                    written.protocol, written.family
                ));
            }
        };
        let schema = schema();
        let known = methods(&schema);
        for act in &written.acts {
            let method = act.strip_prefix(family).and_then(|m| m.strip_prefix('.'));
            if !method.is_some_and(|m| known.contains(m) || theirs > minor && variable(m)) {
                return Err(format!(
                    "acts names {act}, which is no call of {}",
                    written.protocol
                ));
            }
        }
        asks.check(beside)?;
        let manifest = Self {
            file: file.to_path_buf(),
            id: written.id,
            version: written.version,
            family: written.family,
            protocol: written.protocol,
            acts: written.acts.into_iter().collect(),
            asks,
            run: written.run,
        };
        manifest.program()?;
        Ok(manifest)
    }

    /// The folder the manifest is in.
    pub fn folder(&self) -> &Path {
        self.file.parent().unwrap_or(&self.file)
    }

    /// What it is, what it asks for and how far `confined` holds it to that, for a person to
    /// read before they agree.
    pub fn preview(&self, confined: Confined) -> Result<String, String> {
        let beside = self.folder();
        let program = self.program()?;
        let mut run = vec![program.to_string_lossy().into_owned()];
        run.extend(self.run.iter().skip(1).cloned());
        let path = |text: &String| match real(text, beside) {
            Ok(Place::Folder) => format!("{text}, the folder a call is about"),
            Ok(Place::At(real)) if real == Path::new(text) => text.clone(),
            Ok(Place::At(real)) => format!("{text}, which is {}", real.display()),
            Err(_) => format!("{text}, which is not there or cannot be granted"),
        };
        let asks = &self.asks;
        let lists = [
            ("Hosts it says it reaches", asks.net.clone()),
            (
                "Programs it starts",
                asks.commands.iter().map(|c| c.join(" ")).collect(),
            ),
            ("Reads", asks.read.iter().map(path).collect()),
            ("Reads and changes", asks.write.iter().map(path).collect()),
            ("Variables of the daemon's", asks.env.clone()),
            ("Secrets sent with each call", asks.secrets.clone()),
            (
                "Calls that change something, refused in a read-only run",
                self.acts.iter().cloned().collect(),
            ),
        ];
        let mut out = format!(
            "{} {}, a {} extension that speaks {}\nRuns: {}\n",
            self.id,
            self.version,
            self.family,
            self.protocol,
            run.join(" ")
        );
        for (name, list) in lists {
            let shown = if list.is_empty() {
                "none".into()
            } else {
                list.join("; ")
            };
            out.push_str(&format!("{name}: {shown}\n"));
        }
        out.push_str(&format!("On this machine: {confined}\n"));
        if let Confined::Yes { .. } = confined {
            out.push_str(&format!(
                "It can also read, whatever is granted: {}\n",
                LIBRARIES.join(", ")
            ));
            if !asks.net.is_empty() {
                out.push_str(&format!(
                    "With a host granted it can also read: {}\n",
                    NETWORK.join(", ")
                ));
            }
        }
        Ok(out)
    }

    /// The program: a file in the manifest's folder, once its links are followed.
    pub fn program(&self) -> Result<PathBuf, String> {
        let name = self.run.first().ok_or("run names no program")?;
        let program = self
            .folder()
            .join(name)
            .canonicalize()
            .map_err(|e| format!("run names {name}, beside the manifest: {}", e.kind()))?;
        if !program.starts_with(self.folder()) || !program.is_file() {
            return Err(format!(
                "run names {name}, which is no file in the manifest's folder"
            ));
        }
        Ok(program)
    }

    /// How to start the extension with what `entry` grants of what this asks for. A grant
    /// this does not ask for is refused, and so is a path in or around `kept_out`.
    pub fn granted(&self, entry: &Entry, kept_out: &[PathBuf]) -> Result<Launch, String> {
        let beside = self.folder();
        if entry.family != self.family {
            return Err(format!(
                "its manifest says it is a {}, not a {}",
                self.family, entry.family
            ));
        }
        let names: Vec<String> = entry.secrets.keys().cloned().collect();
        let grants = Asked {
            secrets: names,
            ..entry.grants.clone()
        };
        grants
            .check(beside)
            .map_err(|why| format!("grants: {why}"))?;
        let asked = |list: &[String]| -> Vec<Place> {
            list.iter().filter_map(|p| real(p, beside).ok()).collect()
        };
        let (may_read, may_write) = (asked(&self.asks.read), asked(&self.asks.write));
        let places = |list: &[String]| -> Result<Vec<Place>, String> {
            list.iter()
                .map(|p| real(p, beside).map_err(|why| format!("grants: {why}")))
                .collect()
        };
        let (read, write) = (places(&grants.read)?, places(&grants.write)?);
        let wider = |list: &str, text: &str| {
            Err(format!(
                "grants: {list} has {text}, which its manifest does not ask for"
            ))
        };
        for (text, place) in grants.read.iter().zip(&read) {
            if !under(&may_read, place) && !under(&may_write, place) {
                return wider("read", text);
            }
        }
        for (text, place) in grants.write.iter().zip(&write) {
            if !under(&may_write, place) {
                return wider("write", text);
            }
        }
        for host in &grants.net {
            if !self.asks.net.iter().any(|w| hosts(w, host)) {
                return wider("net", host);
            }
        }
        for command in &grants.commands {
            if !self.asks.commands.iter().any(|w| covers(w, command)) {
                return wider("commands", &command.join(" "));
            }
        }
        for (list, asked, given) in [
            ("env", &self.asks.env, &grants.env),
            ("secrets", &self.asks.secrets, &grants.secrets),
        ] {
            if let Some(extra) = given.iter().find(|g| !asked.contains(g)) {
                return wider(list, extra);
            }
        }
        let (family, ..) = contract(&self.family).ok_or("this build has not its family")?;
        if let Some(act) = entry.acts.iter().find(|a| {
            a.strip_prefix(family)
                .and_then(|m| m.strip_prefix('.'))
                .is_none_or(|m| !variable(m))
        }) {
            return Err(format!("acts names {act}, which is no call of a {family}"));
        }
        let commands = grants.commands.iter().map(|command| {
            let mut command = command.clone();
            command[0] = program_path(&command[0], beside)?;
            Ok(command)
        });
        let granted = Granted {
            home: beside.to_path_buf(),
            protocol: self.protocol.clone(),
            acts: self.acts.iter().chain(&entry.acts).cloned().collect(),
            env: grants.env.iter().cloned().collect(),
            read,
            write,
            commands: commands.collect::<Result<_, String>>()?,
            net: grants.net.clone(),
            kept_out: kept_out.to_vec(),
        };
        granted.reached(&granted.read, None)?;
        granted.reached(&granted.write, None)?;
        let alone = self.asks.secrets.len() == 1;
        let secrets = entry.secrets.iter().map(|(name, reference)| Secret {
            name: Some(name.clone()),
            alone,
            reference: reference.clone(),
        });
        let mut command = vec![self.program()?.to_string_lossy().into_owned()];
        command.extend(self.run.iter().skip(1).cloned());
        Ok(Launch {
            command,
            secrets: secrets.collect(),
            granted: Some(granted),
        })
    }
}
