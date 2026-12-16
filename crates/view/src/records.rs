//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

pub use temet_work_command::records::{NAME_CHARS, name_refusal, read_refusal, record};

pub use temet_work_world::records::{ORDER_KIND, stream_of};

use crate::event::Event;
use crate::reply::Reply;
pub use temet_work_model::records::{
    CONTENT_PREFIX, ORDER_ISSUES, Order, Position, RECORDS_PAGE, Record, TEXT_BYTES, Text, key_of,
    text_key,
};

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
