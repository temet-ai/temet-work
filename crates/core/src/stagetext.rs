//! What each stage of an issue's workflow tells a session, as parts in the order the session
//! receives them, each with its source. The core reads no file: the caller gives the files.

pub use temet_work_view::stagetext::{
    Parts, Plan, StageText, TextPart, apply, brief_parts, from_prompt, stage_plan, with_built,
};

pub use temet_work_model::stagetext::Files;
