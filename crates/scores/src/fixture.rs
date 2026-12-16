//! Values and helpers for tests, here and in the crates above.

pub mod offering {
    use temet_work_model::variants::Do;
    use temet_work_model::variants::Piece;
    use temet_work_model::variants::Place;

    pub fn add(path: &str, text: &str) -> Piece {
        Piece {
            place: Place::Config,
            path: path.into(),
            action: Do::Add,
            text: Some(text.into()),
        }
    }

    pub fn withhold(path: &str) -> Piece {
        Piece {
            place: Place::Config,
            path: path.into(),
            action: Do::Withhold,
            text: None,
        }
    }

    /// An add of `text` to the brief's `end` passage.
    pub fn to_the_end(text: &str) -> Piece {
        Piece {
            place: Place::Brief,
            path: "end".into(),
            action: Do::Add,
            text: Some(text.into()),
        }
    }

    /// A replace of the brief's `passage` with `text`.
    pub fn in_the_brief(passage: &str, text: &str) -> Piece {
        Piece {
            place: Place::Brief,
            path: passage.into(),
            action: Do::Replace,
            text: Some(text.into()),
        }
    }
}

pub mod trend {
    use temet_work_model::ids::AgentId;
    use temet_work_model::ids::IssueId;
    use temet_work_model::ids::ProjectId;
    use temet_work_model::scores::Kind;
    use temet_work_model::scores::StepKey;
    use temet_work_model::scores::StepScore;
    use temet_work_model::trend::DAY_MS;

    /// A finished author step of `watch` started `days_ago` before `now`,
    /// whose issue needed `rounds` review rounds after it.
    pub fn step(now: u64, days_ago: f64, rounds: u32) -> StepScore {
        StepScore {
            refusals: 0,
            issue: IssueId::new("watch", "1"),
            project: ProjectId::new("watch"),
            step: StepKey::Agent(AgentId::new("author-1")),
            stage: "implement".into(),
            kind: Kind::Work,
            brief: Some("b1".into()),
            agent: "clacks/opus/high".into(),
            lessons: None,
            corpus: None,
            corpus_tokens: None,
            workflow: "default".into(),
            started_ms: now - (days_ago * DAY_MS as f64) as u64,
            accepted_first: None,
            rounds_after: Some(rounds),
            ci_failures: None,
            verdicts: Vec::new(),
            rulings: Vec::new(),
            corrections: None,
            pieces: Vec::new(),
            repeated_points: None,
            settled_points: None,
            unchanged_rulings: None,
            tokens: None,
            rewrites: None,
            waited_ms: None,
        }
    }
}
