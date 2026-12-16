//! Tracker input, pending issue summaries and the shared rolling allowance.

pub(crate) use temet_work_model::summary::problem;
pub use temet_work_model::summary::{
    Body, Budget, Failed, Failure, History, Input, Request, Reservation, START_WINDOW_MS,
    Summaries, Summary,
};

#[cfg(test)]
pub(crate) fn example() -> Summary {
    Summary {
        line: "Repair the signal shutters".into(),
        sentences: vec![
            "The shutters stick in wet weather.".into(),
            "Replace the hinges.".into(),
        ],
        stages: ["plan", "plan-review", "implement", "review", "merge"]
            .into_iter()
            .map(|stage| {
                (
                    stage.into(),
                    if stage == "plan" {
                        "Check the hinges"
                    } else {
                        "Unknown"
                    }
                    .into(),
                )
            })
            .collect(),
    }
}
