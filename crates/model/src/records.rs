//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

use serde::{Deserialize, Serialize};

pub mod order;
use crate::ids::ProjectId;
pub use order::{Order, Position};

/// The most bytes a text takes, which bounds the one request line the daemon
/// holds in memory to keep it.
pub const TEXT_BYTES: usize = 16_000_000;

/// What the key of such a record starts with; the milestone follows.
pub const ORDER_ISSUES: &str = "issues/";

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

/// The key of the text whose SHA-256 is `sha256`, in hex.
pub fn key_of(sha256: &str) -> String {
    format!("{CONTENT_PREFIX}{sha256}")
}
