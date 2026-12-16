//! The check of a workflow's stages against each other: what one stage is told to judge by,
//! to do or to answer, read beside what the stages around it are told. A function of the
//! stage texts alone.

pub use temet_work_scores::stagecheck::{Cite, Finding, Kind, check};
