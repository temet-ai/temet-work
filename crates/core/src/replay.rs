//! A replay of one stage of a project's eval cases ([`crate::cases`]) with a variant
//! beside the current setup: what runs and in what order, the budget, the scores,
//! and the report with each measure's paired difference and its 95% interval.

pub use temet_work_scores::replay::{
    AgentControl, Budget, CaseRef, ControlSpec, Launch, Planned, Point, Round, Session, Setup,
    Variant, limit, newest_setup, original_config, points_found, rounds, schedule, verdict,
    with_recorded,
};

pub use temet_work_model::replay::{
    Arm, ArmCost, AskedBy, CaseScores, Finding, LeftOut, Measure, MeasureResult, Outcome,
    REPLAY_BUDGET, ReplayStage, Report, Run, SessionEnd, StageReport, finding, id_ok, interval,
};
