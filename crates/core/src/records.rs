//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

use serde::{Deserialize, Serialize};

mod order;
pub use order::{Order, Position};

use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, ProjectId};
use crate::objects::{Object, ObjectKey};
use crate::reply::Reply;
use crate::stream::Stream;
use crate::world::World;

/// The most bytes a record's body takes, as JSON.
pub const RECORD_BYTES: usize = 64 * 1024;

/// The most bytes a text takes, which bounds the one request line the daemon
/// holds in memory to keep it.
pub const TEXT_BYTES: usize = 16_000_000;

/// The kind of the records that keep the order of a milestone's issues.
pub const ORDER_KIND: &str = "order";

/// What the key of such a record starts with; the milestone follows.
pub const ORDER_ISSUES: &str = "issues/";

/// The most characters a kind or a key holds.
pub const NAME_CHARS: usize = 100;

/// The most records one `records` answer gives.
pub const RECORDS_PAGE: usize = 1000;

/// One record: a JSON body a client keeps under a project, a kind and a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The project; `""` for the machine's own.
    pub project: ProjectId,
    /// What kind of record it is, as the client names it.
    pub kind: String,
    /// Its key within the kind.
    pub key: String,
    /// Its version: the project's record counter when it was set.
    pub version: u64,
    /// When the daemon kept the write, in milliseconds since 1970.
    pub at_ms: u64,
    /// The body, absent from world metadata and removal news.
    pub body: Option<serde_json::Value>,
}

/// One text a client keeps under a project and a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    /// The project; `""` for the machine's own.
    pub project: ProjectId,
    /// Its key.
    pub key: String,
    /// Its version: 1 at its first keep, one more at each after.
    pub version: u64,
    /// When the daemon kept it, in milliseconds since 1970.
    pub at_ms: u64,
    /// The text; none in the world, which keeps no text.
    pub text: Option<String>,
}

/// What a text's key starts with when the daemon keeps it by its content: a
/// brief, an issue's text, an instruction file. Such a key is the daemon's
/// own; `keep_text` refuses it.
pub const CONTENT_PREFIX: &str = "sha256:";

/// The key a text is kept under by its content: [`CONTENT_PREFIX`] and the 64
/// hex digits of the SHA-256 of its bytes (71 characters, which
/// [`name_refusal`] allows).
pub fn text_key(text: &str) -> String {
    key_of(&crate::corpus::hash_of(text.as_bytes()))
}

/// The key the passage spans of the launch text kept under `brief` are kept
/// under: that key and `/spans`.
pub fn spans_key(brief: &str) -> String {
    format!("{brief}/spans")
}

/// The key of the text whose SHA-256 is `sha256`, in hex.
pub fn key_of(sha256: &str) -> String {
    format!("{CONTENT_PREFIX}{sha256}")
}

/// Whether `key` is a text kept by its content. Its one possible content
/// makes every daemon that writes it write the same row, so no claim covers
/// it ([`crate::Host::take_batch`]).
pub fn claim_free(key: &ObjectKey) -> bool {
    matches!(key, ObjectKey::Text(_, key) if key.starts_with(CONTENT_PREFIX))
}

/// The stream a record or text of `project` is written on: the project's, or
/// the global stream for the machine's own.
pub fn stream_of(project: &ProjectId) -> Stream {
    if project.0.is_empty() {
        Stream::Global
    } else {
        Stream::Project(project.clone())
    }
}

/// Why `name`, a record's kind or key or a text's key, is refused: it is
/// empty, longer than [`NAME_CHARS`], or holds a character other than
/// `A-Za-z0-9._/@:-`.
pub fn name_refusal(what: &str, name: &str) -> Option<String> {
    let chars = name.chars().count();
    if chars == 0 || chars > NAME_CHARS {
        return Some(format!(
            "a {what} is 1 to {NAME_CHARS} characters, and {name:?} is {chars}"
        ));
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._/@:-".contains(c);
    name.chars()
        .find(|c| !allowed(*c))
        .map(|c| format!("a {what} holds only A-Za-z0-9 and ._/@:-, and {name:?} holds {c:?}"))
}

/// How a record is named in a refusal.
fn named(project: &ProjectId, kind: &str, key: &str) -> String {
    if project.0.is_empty() {
        format!("the record {kind}/{key} of this machine")
    } else {
        format!("the record {kind}/{key} of {project}")
    }
}

/// How a text is named in a refusal.
fn text_named(project: &ProjectId, key: &str) -> String {
    if project.0.is_empty() {
        format!("the text {key} of this machine")
    } else {
        format!("the text {key} of {project}")
    }
}

impl World {
    /// Why a write of a record or text of `project` from `by` is refused: an
    /// agent sent it, the project is unknown, or this daemon does not write
    /// its stream.
    fn record_write_refusal(
        &self,
        name: &str,
        by: Option<&AgentId>,
        project: &ProjectId,
    ) -> Result<(), String> {
        if let Some(by) = by {
            return Err(format!(
                "{name} is a person's or an outside client's: {by} is an agent"
            ));
        }
        if !project.0.is_empty() && !self.projects.contains_key(project) {
            return Err(format!("there is no project {project}"));
        }
        let on = stream_of(project);
        if self.writes(&on) {
            return Ok(());
        }
        let holder = self.claims.as_ref().and_then(|c| c.others.get(&on));
        Err(match holder {
            Some(holder) => format!(
                "{on} is written by {holder}, which holds its claim: send this to that daemon"
            ),
            None => format!(
                "this daemon does not hold the claim on {on}, so it keeps none of its records: \
                 send this to the daemon that holds it"
            ),
        })
    }

    /// The version `version` must be, or why the write is refused: it is
    /// missing, or another than `kept`, the version kept (0 for none).
    fn version_refusal(
        name: &str,
        what: impl FnOnce() -> String,
        kept: u64,
        version: Option<u64>,
    ) -> Result<(), String> {
        let Some(version) = version else {
            return Err(format!(
                "{name} needs the version it read, 0 for none: {} is at version {kept}",
                what()
            ));
        };
        if version != kept {
            return Err(format!("{} is at version {kept}, not {version}", what()));
        }
        Ok(())
    }

    /// The highest record version `project` has given, removed or not.
    pub fn record_top(&self, project: &ProjectId) -> u64 {
        self.record_tops.get(project).copied().unwrap_or(0)
    }

    /// The record kept under `project`, `kind` and `key`, without its body.
    pub fn record(&self, project: &ProjectId, kind: &str, key: &str) -> Option<&Record> {
        self.records
            .get(&(project.clone(), kind.to_string(), key.to_string()))
    }

    /// The text kept under `project` and `key`, without its text.
    pub fn text_mark(&self, project: &ProjectId, key: &str) -> Option<&Text> {
        self.texts.get(&(project.clone(), key.to_string()))
    }

    /// The event for a record or text write. A set's record carries its body.
    pub fn record_event(&self, by: Option<&AgentId>, command: &Command) -> Result<Event, String> {
        self.record_change(by, command)
            .map_err(|refusal| refusal.why)
    }

    fn record_change(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Event, crate::version::Refusal> {
        if let Command::Order {
            project,
            edit,
            expect,
        } = command
        {
            self.check_version(by, command)?;
            let key = edit.key();
            let saved = match self.record(project, ORDER_KIND, &key) {
                None => None,
                Some(kept) => {
                    let (_, body) = self
                        .order_bodies
                        .get(&(project.clone(), key.clone()))
                        .filter(|(version, _)| *version == kept.version)
                        .ok_or("the saved list body is unavailable")?;
                    Some(body)
                }
            };
            return Ok(self.record_write(
                by,
                &Command::SetRecord {
                    project: project.clone(),
                    kind: ORDER_KIND.to_owned(),
                    key,
                    body: edit.body(saved)?,
                    version: *expect,
                },
            )?);
        }
        Ok(self.record_write(by, command)?)
    }

    fn record_write(&self, by: Option<&AgentId>, command: &Command) -> Result<Event, String> {
        let at_ms = self.clock.now_ms;
        match command {
            Command::SetRecord {
                project,
                kind,
                key,
                body,
                version,
            } => {
                self.record_write_refusal("set_record", by, project)?;
                if let Some(why) = name_refusal("kind", kind).or_else(|| name_refusal("key", key)) {
                    return Err(why);
                }
                if body.is_null() {
                    return Err(format!(
                        "set_record needs a body: {} would be null; remove_record removes it",
                        named(project, kind, key)
                    ));
                }
                let bytes = serde_json::to_string(body).map_or(0, |s| s.len());
                if bytes > RECORD_BYTES {
                    return Err(format!(
                        "a record's body takes at most {RECORD_BYTES} bytes as JSON, and this \
                         one takes {bytes}"
                    ));
                }
                let kept = self.record(project, kind, key).map_or(0, |r| r.version);
                Self::version_refusal("set_record", || named(project, kind, key), kept, *version)?;
                Ok(Event::RecordSet {
                    record: Record {
                        project: project.clone(),
                        kind: kind.clone(),
                        key: key.clone(),
                        version: self.record_top(project) + 1,
                        at_ms,
                        body: Some(body.clone()),
                    },
                })
            }
            Command::RemoveRecord {
                project,
                kind,
                key,
                version,
            } => {
                self.record_write_refusal("remove_record", by, project)?;
                let kept = self.record(project, kind, key).map_or(0, |r| r.version);
                Self::version_refusal(
                    "remove_record",
                    || named(project, kind, key),
                    kept,
                    *version,
                )?;
                if kept == 0 {
                    return Err(format!(
                        "{} is not kept, so there is nothing to remove",
                        named(project, kind, key)
                    ));
                }
                Ok(Event::RecordRemoved {
                    project: project.clone(),
                    kind: kind.clone(),
                    key: key.clone(),
                    version: kept,
                    at_ms,
                })
            }
            Command::KeepText {
                project,
                key,
                text,
                version,
            } => {
                self.record_write_refusal("keep_text", by, project)?;
                if let Some(why) = name_refusal("key", key) {
                    return Err(why);
                }
                if key.starts_with("schedule/") {
                    return Err("schedule texts belong to the daemon".into());
                }
                if key.starts_with(CONTENT_PREFIX) {
                    return Err(format!(
                        "keys that start with {CONTENT_PREFIX} are the daemon's own texts, kept by \
                         their content"
                    ));
                }
                if text.len() > TEXT_BYTES {
                    return Err(format!(
                        "a text takes at most {TEXT_BYTES} bytes, and this one takes {}",
                        text.len()
                    ));
                }
                let kept = self.text_mark(project, key).map_or(0, |t| t.version);
                Self::version_refusal("keep_text", || text_named(project, key), kept, *version)?;
                Ok(Event::TextKept {
                    project: project.clone(),
                    key: key.clone(),
                    version: kept + 1,
                    at_ms,
                })
            }
            _ => Err(format!("{} writes no record", command.name())),
        }
    }

    /// Keeps a record set, without its body, unless a newer one of its key
    /// is kept; the project's counter rises to its version.
    pub(crate) fn keep_record(&mut self, record: &Record) {
        let top = self.record_tops.entry(record.project.clone()).or_default();
        *top = (*top).max(record.version);
        let at = (
            record.project.clone(),
            record.kind.clone(),
            record.key.clone(),
        );
        if self
            .records
            .get(&at)
            .is_none_or(|kept| kept.version < record.version)
        {
            self.keep_order_list(record);
            self.records.insert(
                at,
                Record {
                    body: None,
                    ..record.clone()
                },
            );
        }
    }

    /// Removes the record at `version`; a newer one of its key stays. The
    /// project's counter rises to the version, so it is never given again.
    pub(crate) fn drop_record(&mut self, project: &ProjectId, kind: &str, key: &str, version: u64) {
        let top = self.record_tops.entry(project.clone()).or_default();
        *top = (*top).max(version);
        let at = (project.clone(), kind.to_string(), key.to_string());
        if self.records.get(&at).is_some_and(|r| r.version <= version) {
            self.records.remove(&at);
            if kind == ORDER_KIND {
                let at = (project.clone(), key.to_owned());
                self.order_bodies.remove(&at);
                self.order_lists.remove(&at);
            }
        }
    }

    /// Keeps the exact list for editing and a tolerant issue projection for scheduling.
    pub(crate) fn keep_order_list(&mut self, record: &Record) {
        let issues = record.key.starts_with(ORDER_ISSUES);
        if record.kind != ORDER_KIND || (!issues && record.key != "milestones") {
            return;
        }
        let at = (record.project.clone(), record.key.clone());
        let Some(body) = &record.body else {
            self.order_bodies.remove(&at);
            self.order_lists.remove(&at);
            return;
        };
        self.order_bodies
            .insert(at.clone(), (record.version, body.clone()));
        if !issues {
            return;
        }
        let list: Vec<String> = body
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| match v {
                        serde_json::Value::Number(n) => Some(n.to_string()),
                        serde_json::Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.order_lists.insert(at, (record.version, list));
    }

    /// Keeps a text's version and time, unless a newer one is kept.
    pub(crate) fn keep_text_mark(
        &mut self,
        project: &ProjectId,
        key: &str,
        version: u64,
        at_ms: u64,
    ) {
        let at = (project.clone(), key.to_string());
        if self.texts.get(&at).is_none_or(|t| t.version < version) {
            self.texts.insert(
                at,
                Text {
                    project: project.clone(),
                    key: key.to_string(),
                    version,
                    at_ms,
                    text: None,
                },
            );
        }
    }
}

/// Why a `records` or `text` read is refused: its kind or key is not a name.
pub fn read_refusal(command: &Command) -> Result<(), String> {
    let why = match command {
        Command::Records { kind, .. } => name_refusal("kind", kind),
        Command::Text { key, .. } => name_refusal("key", key),
        _ => None,
    };
    why.map_or(Ok(()), Err)
}

/// The record a `records` reply gives for `event` once it is kept: the
/// record set, or the one removed with no body.
pub fn news(event: &Event) -> Option<Reply> {
    match event {
        Event::RecordSet { record } => Some(Reply::Records {
            records: vec![record.clone()],
            next: None,
        }),
        Event::RecordRemoved {
            project,
            kind,
            key,
            version,
            at_ms,
        } => Some(Reply::Records {
            records: vec![Record {
                project: project.clone(),
                kind: kind.clone(),
                key: key.clone(),
                version: *version,
                at_ms: *at_ms,
                body: None,
            }],
            next: None,
        }),
        Event::TextKept {
            project,
            key,
            version,
            at_ms,
        } => Some(Reply::Text {
            project: project.clone(),
            key: key.clone(),
            version: *version,
            at_ms: *at_ms,
            text: None,
        }),
        _ => None,
    }
}

impl crate::Host {
    /// Answers a record or text write from `by`, or none for
    /// another command; a kept write's body goes to the store with the next batch.
    /// The error stops the daemon: an event could not be logged.
    pub fn record_command(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Option<Result<Reply, String>> {
        if !matches!(
            command,
            Command::Order { .. }
                | Command::SetRecord { .. }
                | Command::RemoveRecord { .. }
                | Command::KeepText { .. }
        ) {
            return None;
        }
        let event = match self.world().record_change(by, command) {
            Ok(event) => event,
            Err(refusal) => return Some(Ok(Reply::version_refused(refusal))),
        };
        let digest = match &event {
            Event::RecordSet { record } => record.body.as_ref().map(body_digest),
            _ => None,
        };
        if let (Event::RecordSet { record }, Some(digest)) = (&event, digest) {
            let at = (
                record.project.clone(),
                record.kind.clone(),
                record.key.clone(),
            );
            if let Some(kept) = self.world().record(&at.0, &at.1, &at.2)
                && self.record_bodies.get(&at) == Some(&(kept.version, digest))
            {
                return Some(Ok(Reply::Records {
                    records: vec![Record {
                        body: record.body.clone(),
                        ..kept.clone()
                    }],
                    next: None,
                }));
            }
        }
        let (reply, body) = match (&event, command) {
            (Event::RecordSet { record }, _) => (
                Reply::Records {
                    records: vec![record.clone()],
                    next: None,
                },
                Some((
                    ObjectKey::Record(
                        record.project.clone(),
                        record.kind.clone(),
                        record.key.clone(),
                    ),
                    Object::Record(record.clone()),
                )),
            ),
            (
                Event::RecordRemoved {
                    project, kind, key, ..
                },
                _,
            ) => (
                Reply::Done {
                    text: format!("{} is removed", named(project, kind, key)),
                },
                None,
            ),
            (
                Event::TextKept {
                    project,
                    key,
                    version,
                    at_ms,
                },
                Command::KeepText { text, .. },
            ) => {
                let kept = Text {
                    project: project.clone(),
                    key: key.clone(),
                    version: *version,
                    at_ms: *at_ms,
                    text: Some(text.clone()),
                };
                (
                    Reply::Text {
                        project: project.clone(),
                        key: key.clone(),
                        version: *version,
                        at_ms: *at_ms,
                        text: Some(text.clone()),
                    },
                    Some((
                        ObjectKey::Text(project.clone(), key.clone()),
                        Object::Text(kept),
                    )),
                )
            }
            _ => return None,
        };
        let set = match (&event, digest) {
            (Event::RecordSet { record }, Some(digest)) => Some((
                (
                    record.project.clone(),
                    record.kind.clone(),
                    record.key.clone(),
                ),
                (record.version, digest),
            )),
            _ => None,
        };
        if let Err(why) = self.handle(now_ms, event) {
            return Some(Err(why));
        }
        if let Some((at, kept)) = set {
            self.record_bodies.insert(at, kept);
        }
        match body {
            Some((key, object)) => {
                if let ObjectKey::Record(project, ..) = &key {
                    let top = self.world().record_top(project);
                    self.record_put(
                        ObjectKey::RecordTop(project.clone()),
                        Object::RecordTop(top),
                    );
                }
                self.record_put(key, object);
            }
            None => {
                if let Command::RemoveRecord {
                    project, kind, key, ..
                } = command
                {
                    self.record_removed(ObjectKey::Record(
                        project.clone(),
                        kind.clone(),
                        key.clone(),
                    ));
                }
            }
        }
        Some(Ok(reply))
    }
}

/// A digest of a record's body as JSON, to tell a body set again from a new
/// one ([`crate::Host::record_command`]).
fn body_digest(body: &serde_json::Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    serde_json::to_string(body)
        .unwrap_or_default()
        .hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
