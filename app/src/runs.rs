//! The words and times a milestone's run is told in: what a person types for a time, how a time is
//! shown, the queue of its issues and where a run would stop. It draws nothing.

use chrono::{Local, Offset, TimeZone};
use temet_work_core::milestone_run::{Action, RunState, UNTIL, parse_at as parse_in_zone};
use temet_work_core::view::StageWord;

use crate::components::labels::run_dots::Dot;
use crate::components::labels::stage_tag::Stage;

/// How many issues the queue names before it says how many more follow.
pub const NEXT_SHOWN: usize = 4;

/// The stages a run goes up to, with the word the daemon's commands take for each.
pub const STOPS: [(StageWord, Stage); 4] = [
    (UNTIL[0], Stage::Refining),
    (UNTIL[1], Stage::Working),
    (UNTIL[2], Stage::InReview),
    (UNTIL[3], Stage::Merging),
];

/// How many seconds the zone the app runs in is ahead of UTC at `at_ms`.
fn offset_secs(at_ms: u64) -> i32 {
    i64::try_from(at_ms)
        .ok()
        .and_then(|at| Local.timestamp_millis_opt(at).single())
        .map_or(0, |t| t.offset().fix().local_minus_utc())
}

/// The time `text` says as the clock on the wall reads it at `now_ms`, in milliseconds since
/// 1970: `hh:mm` is the next such time, `yyyy-mm-dd hh:mm` the time on that day, a day already
/// gone included. Anything else is refused, saying what a time looks like.
pub fn parse_at(text: &str, now_ms: u64) -> Result<u64, String> {
    parse_in_zone(text, now_ms, offset_secs(now_ms))
}

/// A time as the wall clock shows it: `18:00` on the day of `now_ms`, else `12 Dec 18:00`.
pub fn at_words(at_ms: u64, now_ms: u64) -> String {
    let local = |ms: u64| {
        i64::try_from(ms)
            .ok()
            .and_then(|at| Local.timestamp_millis_opt(at).single())
    };
    match (local(at_ms), local(now_ms)) {
        (Some(at), Some(now)) if at.date_naive() == now.date_naive() => {
            at.format("%H:%M").to_string()
        }
        (Some(at), _) => at.format("%-d %b %H:%M").to_string(),
        _ => String::new(),
    }
}

/// The stage a run to `until` leaves its last squares on, as a stage of the window.
pub fn stage_of(until: StageWord) -> Option<Stage> {
    STOPS.iter().find(|(w, _)| *w == until).map(|(_, s)| *s)
}

fn rank(stage: Stage) -> u8 {
    match stage {
        Stage::New => 0,
        Stage::Refining => 1,
        Stage::Ready | Stage::Working => 2,
        Stage::InReview | Stage::Fixing | Stage::WithArbiter => 3,
        Stage::Merging => 4,
        Stage::Done => 5,
    }
}

/// The stage squares of a run to `until`, or to the end for none: each stage from refining to
/// merging with whether the run reaches it.
pub fn squares(until: Option<StageWord>) -> Vec<(Stage, bool)> {
    let last = until.and_then(stage_of).map_or(u8::MAX, rank);
    STOPS.iter().map(|(_, s)| (*s, rank(*s) <= last)).collect()
}

/// One dot per issue, in the order given, for a run to `until`: at its stop, on its way to it, or
/// past it.
pub fn dots(stages: &[Stage], until: Option<StageWord>) -> Vec<Dot> {
    let last = until.and_then(stage_of).map(rank);
    stages
        .iter()
        .map(|stage| match last {
            Some(last) if rank(*stage) == last => Dot::AtStop,
            Some(last) if rank(*stage) > last => Dot::Past,
            _ => Dot::OnItsWay,
        })
        .collect()
}

/// The sentence the run button's tooltip says: what a click does, then the times set.
pub fn run_tip(name: &str, state: RunState, set: &[(Action, String)]) -> String {
    let click = match state {
        RunState::WithGroup | RunState::Running => {
            format!("Pauses {name}; agents at work finish their stage.")
        }
        RunState::Paused => format!("Resumes {name}."),
        RunState::Stopped => format!("Runs {name}."),
    };
    let set = set.iter().map(|(action, at)| {
        let verb = match action {
            Action::Run => "Runs",
            Action::Resume => "Resumes",
            Action::Pause => "Pauses",
            Action::Stop => "Stops",
        };
        format!("{verb} by itself at {at}.")
    });
    std::iter::once(click)
        .chain(set)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn scheduled(p: &temet_work_core::milestone_run::Pending, now_ms: u64) -> String {
    let mut time = at_words(p.at_ms, now_ms);
    if let Some(name) = &p.until_stage {
        time.push_str(", up to ");
        time.push_str(name);
    }
    time
}

/// What the Run card says of the milestone's state: since when, and what happens to agents.
pub fn state_words(
    state: RunState,
    since_ms: Option<u64>,
    until: Option<StageWord>,
    until_stage: Option<&str>,
    now_ms: u64,
) -> String {
    let since = since_ms.map(|ms| at_words(ms, now_ms));
    let since = since.map(|at| format!(" since {at}")).unwrap_or_default();
    match state {
        RunState::WithGroup => "Running with its group.".to_string(),
        RunState::Running => {
            match until_stage.or_else(|| until.and_then(stage_of).map(|s| s.name())) {
                Some(stage) => format!("Running{since}, up to {stage}."),
                None => format!("Running{since}."),
            }
        }
        RunState::Paused => format!("Paused{since}; agents at work go on."),
        RunState::Stopped => "Not running.".to_string(),
    }
}

/// An open issue as the queue names it.
#[derive(Clone, Debug, PartialEq)]
pub struct QueueIssue {
    /// Its number, without the `#`.
    pub number: String,
    pub stage: Stage,
    /// Whether an agent is at work on it.
    pub at_work: bool,
    /// The numbers of the issues it waits for.
    pub waits_for: Vec<String>,
}

/// The queue of a running milestone in words, its issues in the kept order: what is at work and
/// the next that start, naming the issue each of them waits for.
pub fn queue_words(issues: &[QueueIssue]) -> String {
    let work: Vec<String> = issues
        .iter()
        .filter(|i| i.at_work)
        .map(|i| format!("#{} {}", i.number, i.stage.name()))
        .collect();
    let waiting: Vec<&QueueIssue> = issues.iter().filter(|i| !i.at_work).collect();
    let mut next: Vec<String> = waiting
        .iter()
        .take(NEXT_SHOWN)
        .map(|i| match i.waits_for.as_slice() {
            [] => format!("#{}", i.number),
            gone => {
                let gone: Vec<String> = gone.iter().map(|n| format!("#{n}")).collect();
                format!("#{} (waits for {})", i.number, gone.join(" and "))
            }
        })
        .collect();
    if waiting.len() > NEXT_SHOWN {
        next.push(format!("{} more", waiting.len() - NEXT_SHOWN));
    }
    let mut words = if work.is_empty() {
        "Nothing at work.".to_string()
    } else {
        format!("At work: {}.", work.join(", "))
    };
    if !next.is_empty() {
        words.push_str(&format!(" Next: {}.", next.join(", then ")));
    }
    words
}
