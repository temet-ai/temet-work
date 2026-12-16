//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

pub use temet_work_world::records::{ORDER_KIND, stream_of};

pub use temet_work_model::records::{
    CONTENT_PREFIX, ORDER_ISSUES, Order, Position, RECORDS_PAGE, Record, TEXT_BYTES, Text, key_of,
    text_key,
};

mod order;
pub(crate) use order::order_version;

use crate::command::Command;
use crate::ids::{AgentId, ProjectId};
use crate::world::World;

/// The most characters a kind or a key holds.
pub const NAME_CHARS: usize = 100;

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

/// Why a write of a record or text of `project` from `by` is refused: an
/// agent sent it, the project is unknown, or this daemon does not write
/// its stream.
pub fn record_write_refusal(
    world: &World,
    name: &str,
    by: Option<&AgentId>,
    project: &ProjectId,
) -> Result<(), String> {
    if let Some(by) = by {
        return Err(format!(
            "{name} is a person's or an outside client's: {by} is an agent"
        ));
    }
    if !project.0.is_empty() && !world.projects.contains_key(project) {
        return Err(format!("there is no project {project}"));
    }
    let on = stream_of(project);
    if world.writes(&on) {
        return Ok(());
    }
    let holder = world.claims.as_ref().and_then(|c| c.others.get(&on));
    Err(match holder {
        Some(holder) => {
            format!("{on} is written by {holder}, which holds its claim: send this to that daemon")
        }
        None => format!(
            "this daemon does not hold the claim on {on}, so it keeps none of its records: \
                 send this to the daemon that holds it"
        ),
    })
}

/// The record kept under `project`, `kind` and `key`, without its body.
pub fn record<'w>(
    world: &'w World,
    project: &ProjectId,
    kind: &str,
    key: &str,
) -> Option<&'w Record> {
    world
        .records
        .get(&(project.clone(), kind.to_string(), key.to_string()))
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
