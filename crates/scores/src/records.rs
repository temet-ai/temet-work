//! A client's records and texts, one copy kept by the daemon; project `""` is the machine's
//! own, on the global stream. Each write names the version it read, 0 for none, and is
//! refused when the one kept is another. Only editable order lists keep bodies in memory.

pub use temet_work_command::records::{NAME_CHARS, name_refusal, read_refusal, record};
pub use temet_work_view::records::news;

pub use temet_work_world::records::{ORDER_KIND, stream_of};

pub use temet_work_model::records::{
    CONTENT_PREFIX, ORDER_ISSUES, Order, Position, RECORDS_PAGE, Record, TEXT_BYTES, Text, key_of,
    text_key,
};
