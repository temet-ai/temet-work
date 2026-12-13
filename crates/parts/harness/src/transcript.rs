//! A single scan supplies both the listing and the validated copy boundary.

use crate::{Harness, Program, is_uuid};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
pub use temet_work_core::transcript::{Kind, Location, Row, Source, line};

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Action {
    Called,
    Points,
    Cut {
        at: String,
        id: String,
        home: Option<PathBuf>,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Request {
    source: Source,
    action: Action,
}

pub fn program(runtime: &dyn Harness, source: &Source, action: Action) -> Result<Program, String> {
    if runtime.transcript().is_none() {
        return Err(format!("session reads are not offered by {}", runtime.id()));
    }
    if !is_uuid(&source.session) {
        return Err("invalid session id".into());
    }
    let request = Request {
        source: source.clone(),
        action,
    };
    let mut program = Program {
        argv: vec![
            "temet-work".into(),
            "step-session".into(),
            serde_json::to_string(&request).map_err(|e| e.to_string())?,
        ],
        env: Vec::new(),
    };
    if let (Some(var), Some(home)) = (runtime.account_var(), &source.location.home) {
        crate::with_account(&mut program, &var, &home.to_string_lossy());
    }
    Ok(program)
}

impl crate::Harnesses {
    pub fn step_session(&self, json: &str) -> Result<String, String> {
        let Request { source, action } =
            serde_json::from_str(json).map_err(|_| "invalid session request")?;
        let adapter = self
            .runtime(&source.runtime)?
            .transcript()
            .ok_or("session reads are not offered")?;
        let rows = adapter.run(&source, &action)?;
        serde_json::to_string(&rows).map_err(|e| e.to_string())
    }
}

pub struct Adapter {
    pub home: fn() -> Option<PathBuf>,
    pub files: fn(&Path, &Path, &str) -> Vec<PathBuf>,
    pub record: fn(&mut Scan, &mut Value) -> Result<(), String>,
    pub verify: fn(&Path, &Path, &str) -> Result<(), String>,
}

struct Pending {
    id: String,
    kind: Kind,
    time: String,
    text: String,
}

pub struct Scan<'a> {
    pub source: &'a Source,
    pub new_id: Option<&'a str>,
    pub identified: bool,
    pub rewritten: bool,
    pub seen: BTreeSet<String>,
    input: Option<usize>,
    last_user: Option<(String, bool)>,
    time: Option<String>,
    digest: Sha256,
    prompted: bool,
    open: BTreeSet<String>,
    batch: Vec<Pending>,
    calls: BTreeSet<String>,
    rows: Vec<Row>,
    points: bool,
    at: Option<&'a str>,
    boundary: Option<usize>,
    before: usize,
    changes: BTreeMap<String, Vec<String>>,
}

impl Scan<'_> {
    pub fn cwd(&self, cwd: &str) -> bool {
        let dir = &self.source.location.cwd;
        Path::new(cwd) == dir || dir.canonicalize().is_ok_and(|p| p == Path::new(cwd))
    }

    pub fn turn(&mut self) {
        self.input = None;
        self.last_user = None;
    }

    pub fn input(&mut self) {
        self.input = Some(self.before);
    }

    pub fn user(&mut self, text: &str, item: bool) {
        let input = self.input.take();
        if self
            .last_user
            .as_ref()
            .is_some_and(|(prev, was)| *was != item && prev == text)
        {
            self.last_user = None;
            return;
        }
        self.last_user = Some((text.to_owned(), item));
        if let Some(start) = input {
            self.before = start
        }
        self.prompt(text)
    }

    pub fn prompt(&mut self, text: &str) {
        let text = line(text);
        if text.is_empty() {
            return;
        }
        if self.prompted
            && self.open.is_empty()
            && self.points
            && let Some(time) = self.time.clone()
        {
            self.point(Kind::Prompt, time, text, self.before, "prompt");
        }
        self.prompted = true;
    }

    pub fn call(&mut self, id: &str, agent: Option<(&str, &str)>, file: Option<&str>) {
        if id.is_empty() || !self.calls.insert(id.into()) {
            return;
        }
        self.open.insert(id.into());
        if let Some(time) = self.time.clone() {
            if let Some((name, prompt)) = agent {
                let text = line(prompt);
                let agent_type = line(name);
                if !self.points {
                    self.rows.push(Row::Called { agent_type, text });
                } else {
                    self.batch.push(Pending {
                        id: id.into(),
                        kind: Kind::Agent,
                        time,
                        text: line(&format!("{agent_type}  {text}")),
                    });
                }
            } else if let Some(path) = file {
                self.batch.push(Pending {
                    id: id.into(),
                    kind: Kind::File,
                    time,
                    text: line(path),
                });
            }
        }
    }

    pub fn changes(&mut self, id: &str, paths: Vec<String>) {
        if self.open.contains(id) {
            self.changes.insert(id.into(), paths);
        }
    }

    pub fn result(&mut self, id: &str, success: bool) {
        if !self.open.remove(id) {
            return;
        }
        if !success {
            self.batch.retain(|p| p.id != id || p.kind == Kind::Agent);
        }
        if let Some(paths) = self.changes.remove(id)
            && success
            && let Some(time) = self.time.clone()
        {
            for path in paths {
                self.batch.push(Pending {
                    id: id.into(),
                    kind: Kind::File,
                    time: time.clone(),
                    text: line(&path),
                });
            }
        }
    }

    fn point(&mut self, event: Kind, time: String, text: String, end: usize, key: &str) {
        let mut digest = self.digest.clone();
        digest.update(key);
        let hex: String = digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let id = format!("{}-{hex}", self.source.step.step);
        if self.at == Some(&id) {
            self.boundary = Some(end);
        }
        self.rows.push(Row::Point {
            id,
            event,
            time,
            text,
        });
    }
}

impl Adapter {
    pub fn run(&self, source: &Source, action: &Action) -> Result<Vec<Row>, String> {
        let dir = &source.location.cwd;
        let (new_id, at, target) = match action {
            Action::Cut { id, at, home } => {
                if !is_uuid(id) || id == &source.session {
                    return Err("invalid copy id".into());
                }
                if !dir.is_dir() {
                    return Err("its folder is gone".into());
                }
                (Some(id.as_str()), Some(at.as_str()), home.as_ref())
            }
            _ => (None, None, None),
        };
        if !is_uuid(&source.session) {
            return Err("invalid session id".into());
        }
        let home = source
            .location
            .home
            .clone()
            .or_else(self.home)
            .ok_or("unknown session home")?;
        let mut matches = BTreeMap::new();
        for base in std::iter::once(&home).chain(&source.alternatives) {
            for file in (self.files)(base, dir, &source.session) {
                if file.is_file()
                    && let Ok(real) = file.canonicalize()
                {
                    matches.insert(real, (base, file));
                }
            }
        }
        if matches.len() != 1 {
            return Err(if matches.is_empty() {
                "session unavailable"
            } else {
                "ambiguous session"
            }
            .into());
        }
        let (_, (base, file)) = matches.pop_first().unwrap();
        let mut digest = Sha256::new();
        digest.update(
            serde_json::to_vec(&(
                &source.step,
                &source.runtime,
                &source.machine,
                &source.session,
                dir,
            ))
            .unwrap(),
        );
        let mut scan = Scan {
            source,
            new_id,
            at,
            digest,
            identified: false,
            rewritten: false,
            input: None,
            last_user: None,
            prompted: false,
            seen: Default::default(),
            time: None,
            open: Default::default(),
            batch: vec![],
            calls: Default::default(),
            rows: vec![],
            points: !matches!(action, Action::Called),
            boundary: None,
            before: 0,
            changes: Default::default(),
        };
        let input = fs::File::open(&file).map_err(|_| "cannot open session")?;
        const LIMIT: u64 = 128 * 1024 * 1024;
        let mut reader = std::io::BufReader::new(input.take(LIMIT + 1));
        let mut line = Vec::new();
        let mut copy = Vec::new();
        let mut bytes = 0;
        loop {
            line.clear();
            bytes += reader
                .read_until(b'\n', &mut line)
                .map_err(|_| "cannot read session")? as u64;
            if bytes > LIMIT {
                return Err("session exceeds the scan limit".into());
            }
            if !line.ends_with(b"\n") {
                break;
            }
            let mut record: Value =
                serde_json::from_slice(&line).map_err(|_| "invalid session record")?;
            scan.digest.update(&line);
            scan.time = record["timestamp"].as_str().and_then(|t| source.time(t));
            scan.before = copy.len();
            scan.rewritten = false;
            (self.record)(&mut scan, &mut record)?;
            if scan.rewritten {
                serde_json::to_writer(&mut copy, &record).map_err(|_| "cannot encode session")?;
                copy.push(b'\n');
            } else if new_id.is_some() {
                copy.extend_from_slice(&line);
            }
            if scan.open.is_empty() && !scan.batch.is_empty() {
                let batch = std::mem::take(&mut scan.batch);
                if scan.points && scan.time.is_some() {
                    for (i, p) in batch.into_iter().enumerate() {
                        scan.point(p.kind, p.time, p.text, copy.len(), &format!("{}-{i}", p.id));
                    }
                }
            }
            if scan.rows.len() > 10000 {
                return Err("too many session records".into());
            }
            if scan.boundary.is_some() {
                break;
            }
        }
        if !scan.identified {
            return Err("session id or work folder does not match".into());
        }
        let Some(id) = new_id else {
            return Ok(scan.rows);
        };
        let end = scan
            .boundary
            .filter(|n| *n > 0)
            .ok_or("stale, foreign or incomplete resume point")?;
        let home = target.unwrap_or(base);
        let relative = file
            .strip_prefix(base)
            .map_err(|_| "unknown session location")?;
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid session filename")?
            .replace(&source.session, id);
        let dest = home.join(relative).with_file_name(name);
        publish(&dest, &copy[..end]).map_err(|e| format!("cannot copy session: {e}"))?;
        if let Err(why) = (self.verify)(home, dir, id) {
            let _ = fs::remove_file(dest);
            return Err(why);
        }
        Ok(Vec::new())
    }
}

fn publish(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::create_dir_all(dest.parent().unwrap())?;
    let tmp = dest.with_extension("partial");
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result = file
        .write_all(bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::hard_link(&tmp, dest));
    let _ = fs::remove_file(tmp);
    result
}

#[test]
fn step_session_unsupported() {
    use crate::{Brief, Harnesses, MachineId, Role};
    use temet_work_core::Part;
    struct Unsupported(&'static str);
    impl Harness for Unsupported {
        fn id(&self) -> &'static str {
            self.0
        }
        fn program(&self, _: &Brief) -> Program {
            panic!("unexpected program")
        }
    }
    let mut harnesses = Harnesses::default();
    for runtime in ["gemini", "opencode"] {
        harnesses.add(Box::new(Unsupported(runtime)));
        let source = Source {
            runtime: runtime.into(),
            session: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
            step: "watch#12:1".parse().unwrap(),
            machine: MachineId::new("local"),
            role: Role::Author,
            location: Location {
                cwd: "/srv/watch".into(),
                home: None,
            },
            alternatives: vec![],
            started_ms: 0,
            ended_ms: None,
        };
        for points in [true, false] {
            let why = harnesses
                .session_program(&source, points)
                .unwrap()
                .unwrap_err();
            assert!(why.contains("not offered"), "{runtime}: {why}");
        }
    }
}
