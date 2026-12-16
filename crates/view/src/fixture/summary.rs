use temet_work_model::summary::Summary;

pub fn example() -> Summary {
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
