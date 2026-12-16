//! Versions of shared records and the guards clients send with edits.

pub use temet_work_command::version::{check_version, version};

pub use temet_work_model::version::{
    Guard, MirrorKey, MirrorObject, Refusal, Target, Version, mirror_key, mirror_mark,
    same_repository, token,
};
