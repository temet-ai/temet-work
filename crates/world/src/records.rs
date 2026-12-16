//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

use crate::ids::ProjectId;
use crate::stream::Stream;
use crate::world::World;
pub use temet_work_model::records::{
    CONTENT_PREFIX, ORDER_ISSUES, Order, Position, RECORDS_PAGE, Record, TEXT_BYTES, Text, key_of,
    text_key,
};

/// The kind of the records that keep the order of a milestone's issues.
pub const ORDER_KIND: &str = "order";

/// The stream a record or text of `project` is written on: the project's, or
/// the global stream for the machine's own.
pub fn stream_of(project: &ProjectId) -> Stream {
    if project.0.is_empty() {
        Stream::Global
    } else {
        Stream::Project(project.clone())
    }
}

impl World {
    /// The version `version` must be, or why the write is refused: it is
    /// missing, or another than `kept`, the version kept (0 for none).
    pub fn version_refusal(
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
}

impl World {
    /// The text kept under `project` and `key`, without its text.
    pub fn text_mark(&self, project: &ProjectId, key: &str) -> Option<&Text> {
        self.texts.get(&(project.clone(), key.to_string()))
    }
}

impl World {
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
