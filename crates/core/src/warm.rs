//! Warm sessions: one for each session stage of a project with `warm` on. It has
//! read the project, and the stage's agents start as forks of it.

pub use temet_work_model::warm::{
    Fork, ForkFailure, Key, LIFE_MINUTES, Line, Phase, READ_WITHIN_MS, Session, Spec, Start, State,
    TASK, WARM, WARM_LIFE, Warm, reason,
};
