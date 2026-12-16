//! Launch attempts kept independently of session outcomes. Each work item,
//! machine and account has a bounded start rate, including cancelled starts.

pub use temet_work_model::admission::{
    Attempt, BURST, BURST_MS, Key, Phase, RESTS, ReadinessWait, STARTS, WINDOW_MS, Wait,
};
