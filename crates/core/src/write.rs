//! Writes an outside client sends to a tracker or code host under an id it chose.
//! Recorded from `WriteAsked`, then `WriteDone` or `WriteFailed`, so the same id
//! makes nothing twice and a cut-off write carries on.

pub(crate) use temet_work_model::write::tracks;
pub use temet_work_model::write::{
    Checkpoint, Creation, ImageContent, InitialWorkflow, LabelAction, Link, MAX_IMAGE_BYTES,
    MAX_IMAGE_ENCODED, MOST_ID, Progress, SHOWN_MS, Write, WriteRecord, Written,
    escape_markdown_alt, id_refusal, image_extension, image_path, is_iso_date, normalize_color,
    repo_refusal, sha_refusal,
};
