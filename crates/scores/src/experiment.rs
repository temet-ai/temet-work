//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

pub use temet_work_command::experiment::experiment_start;
pub use temet_work_command::experiment::{experiment_stages, next_experiment};

pub use temet_work_model::experiment::{
    Arm, ArmResult, Better, Budget, Counted, Experiment, ExperimentRef, ExperimentResult, Judge,
    LEAST_SCORED, LEAST_SIZE, Member, OPTIONS, Origin, ReplayMeasure, Start, State, Variant,
    arm_for, interval, milli,
};
