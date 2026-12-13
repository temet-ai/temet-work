//! The analyst's daily trend read: the step scores of the last 37 days by score group
//! (`STAGE|BRIEF|AGENT`, [`group_key`]), each marked fallen when its last 7 days' mean
//! lies below the 95% interval of the 30 days before them, in thousandths.

use std::collections::BTreeMap;

use crate::scores::{StepScore, mean_interval};

/// A day, in milliseconds.
pub const DAY_MS: u64 = 86_400_000;

/// The days the recent mean is taken over.
pub const RECENT_DAYS: u64 = 7;

/// The days before the recent ones that the interval is taken over.
pub const BASE_DAYS: u64 = 30;

/// The fewest steps each span needs before a group can fall.
pub const LEAST_STEPS: u64 = 2;

/// One score group's figures in a trend read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrendGroup {
    /// Its key, `STAGE|BRIEF|AGENT`.
    pub key: String,
    /// Its stage: the workflow's stage name, or a loop agent's role.
    pub stage: String,
    /// The main score's mean over the last 30 days, in thousandths.
    pub mean_milli: i64,
    /// How many steps that mean is over.
    pub count: u64,
    /// The mean of the last 7 days, in thousandths.
    pub recent_milli: i64,
    /// How many steps that mean is over.
    pub recent_count: u64,
    /// The low end of the 95% interval of the 30 days before the last 7, in
    /// thousandths.
    pub low_milli: i64,
    /// Its high end, in thousandths.
    pub high_milli: i64,
    /// Whether the last 7 days lie outside that interval on the worse side.
    pub fallen: bool,
}

/// One trend read: every score group with steps in the last 37 days.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrendsRead {
    /// When it was read, in milliseconds since 1970.
    pub at_ms: u64,
    /// The measure it read (`eval_main_score`).
    pub measure: String,
    /// The groups, in key order.
    pub groups: Vec<TrendGroup>,
}

impl TrendsRead {
    /// The group `key`, when the read has it.
    pub fn group(&self, key: &str) -> Option<&TrendGroup> {
        self.groups.iter().find(|g| g.key == key)
    }

    /// The group with the worst main score over the last 30 days among those
    /// `take` keeps; a tie goes to the group with more steps.
    pub fn worst(&self, take: impl Fn(&TrendGroup) -> bool) -> Option<&TrendGroup> {
        let lower = lower_is_better(&self.measure);
        self.groups
            .iter()
            .filter(|g| g.count > 0 && take(g))
            .max_by(|a, b| {
                let by_score = if lower {
                    a.mean_milli.cmp(&b.mean_milli)
                } else {
                    b.mean_milli.cmp(&a.mean_milli)
                };
                by_score.then(a.count.cmp(&b.count))
            })
    }
}

/// The key of a step's score group: its stage, its brief key (`none` when
/// none was recorded) and its agent key, joined with `|`.
pub fn group_key(s: &StepScore) -> String {
    format!(
        "{}|{}|{}",
        s.stage,
        s.brief.as_deref().unwrap_or("none"),
        s.agent
    )
}

/// The stage part of a score group key.
pub fn stage_of(key: &str) -> &str {
    key.split('|').next().unwrap_or(key)
}

/// Whether a lower value of `measure` is better: true for every main score but
/// `accepted_first`.
pub fn lower_is_better(measure: &str) -> bool {
    measure != "accepted_first"
}

/// One step's value of `measure` (one of [`crate::settings::MAIN_SCORES`]):
/// a rate's is 1 or 0. None when the step has none.
pub fn step_value(s: &StepScore, measure: &str) -> Option<f64> {
    match measure {
        "rounds_after" => s.rounds_after.map(f64::from),
        "accepted_first" => s.accepted_first.map(|a| if a { 1.0 } else { 0.0 }),
        "ci_failures" => s.ci_failures.map(f64::from),
        "corrections" => s.corrections.map(f64::from),
        "corpus_tokens" => s.corpus_tokens.map(|t| t as f64),
        _ => None,
    }
}

fn milli(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

/// The trend read of `steps` at `now_ms` for `measure`.
pub fn read(steps: &[StepScore], measure: &str, now_ms: u64) -> TrendsRead {
    let recent_from = now_ms.saturating_sub(RECENT_DAYS * DAY_MS);
    let base_from = recent_from.saturating_sub(BASE_DAYS * DAY_MS);
    let month_from = now_ms.saturating_sub(BASE_DAYS * DAY_MS);
    type Spans = (String, Vec<f64>, Vec<f64>, Vec<f64>);
    let mut groups: BTreeMap<String, Spans> = BTreeMap::new();
    for s in steps.iter().filter(|s| s.started_ms >= base_from) {
        let Some(v) = step_value(s, measure) else {
            continue;
        };
        let g = groups
            .entry(group_key(s))
            .or_insert_with(|| (s.stage.clone(), Vec::new(), Vec::new(), Vec::new()));
        if s.started_ms >= recent_from {
            g.2.push(v);
        } else {
            g.1.push(v);
        }
        if s.started_ms >= month_from {
            g.3.push(v);
        }
    }
    let lower = lower_is_better(measure);
    let groups = groups
        .into_iter()
        .map(|(key, (stage, base, recent, month))| {
            let (mean, _) = mean_interval(&month).unwrap_or((0.0, None));
            let (recent_mean, _) = mean_interval(&recent).unwrap_or((0.0, None));
            let interval = mean_interval(&base).and_then(|(_, i)| i);
            let (low, high) = interval.unwrap_or((0.0, 0.0));
            let fallen = interval.is_some()
                && base.len() as u64 >= LEAST_STEPS
                && recent.len() as u64 >= LEAST_STEPS
                && if lower {
                    recent_mean > high
                } else {
                    recent_mean < low
                };
            TrendGroup {
                key,
                stage,
                mean_milli: milli(mean),
                count: month.len() as u64,
                recent_milli: milli(recent_mean),
                recent_count: recent.len() as u64,
                low_milli: milli(low),
                high_milli: milli(high),
                fallen,
            }
        })
        .collect();
    TrendsRead {
        at_ms: now_ms,
        measure: measure.to_string(),
        groups,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ids::{AgentId, IssueId, ProjectId};
    use crate::scores::{Kind, StepKey};

    /// A finished author step of `watch` started `days_ago` before `now`,
    /// whose issue needed `rounds` review rounds after it.
    pub(crate) fn step(now: u64, days_ago: f64, rounds: u32) -> StepScore {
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

    const NOW: u64 = 100 * DAY_MS;

    fn month_then(week: &[u32]) -> Vec<StepScore> {
        let mut out: Vec<StepScore> = (0..30)
            .map(|d| step(NOW, 8.0 + f64::from(d), [1, 2][d as usize % 2]))
            .collect();
        out.extend(
            week.iter()
                .enumerate()
                .map(|(n, r)| step(NOW, 1.0 + n as f64 * 0.5, *r)),
        );
        out
    }

    #[test]
    fn only_a_week_worse_than_the_interval_of_a_group_with_steps_in_both_spans_is_a_fall() {
        let read = read(&month_then(&[4, 5, 4]), "rounds_after", NOW);
        let g = read.group("implement|b1|clacks/opus/high").expect("group");
        assert!(g.fallen, "{g:?}");
        assert_eq!(g.recent_count, 3);
        assert_eq!(g.recent_milli, 4333);
        assert!(g.high_milli < 2000 && g.low_milli > 1000, "{g:?}");

        let read = self::read(&month_then(&[1, 2, 2, 1]), "rounds_after", NOW);
        assert!(!read.groups[0].fallen);

        let read = self::read(&month_then(&[0, 0, 0]), "rounds_after", NOW);
        assert!(!read.groups[0].fallen);

        let read1 = self::read(&month_then(&[9]), "rounds_after", NOW);
        assert!(!read1.groups[0].fallen);
        let few = vec![step(NOW, 10.0, 1), step(NOW, 2.0, 9), step(NOW, 1.0, 9)];
        assert!(!self::read(&few, "rounds_after", NOW).groups[0].fallen);
    }

    #[test]
    fn a_fall_and_the_worst_group_are_read_by_the_measures_direction() {
        let mut steps = month_then(&[]);
        for (n, s) in steps.iter_mut().enumerate() {
            s.accepted_first = Some(n % 4 != 0);
        }
        for d in 0..3 {
            let mut s = step(NOW, 1.0 + f64::from(d), 1);
            s.accepted_first = Some(false);
            steps.push(s);
        }
        let read = read(&steps, "accepted_first", NOW);
        assert!(read.groups[0].fallen, "{:?}", read.groups[0]);

        let mut steps = month_then(&[]);
        let mut other: Vec<StepScore> = (0..5).map(|d| step(NOW, f64::from(d) + 1.0, 6)).collect();
        for s in &mut other {
            s.agent = "semaphore/tower/medium".into();
        }
        steps.extend(other);
        let read = self::read(&steps, "rounds_after", NOW);
        let worst = read.worst(|_| true).expect("worst");
        assert_eq!(worst.key, "implement|b1|semaphore/tower/medium");
        let skip = read
            .worst(|g| g.key != "implement|b1|semaphore/tower/medium")
            .expect("next");
        assert_eq!(skip.key, "implement|b1|clacks/opus/high");
    }
}
