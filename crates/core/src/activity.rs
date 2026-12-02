//! When each agent's state word changed, from the times events were applied at
//! ([`crate::World::apply_at`]): how long an agent has been in its state, and
//! which state it held in each of the last [`SERIES_MINUTES`] minutes. A world
//! replayed without times has none of it.

use std::collections::BTreeMap;

use crate::ids::AgentId;
use crate::view::StateWord;

/// How many minutes an agent's series holds ([`Activity::series`]).
pub const SERIES_MINUTES: u64 = 30;

/// A minute, in milliseconds.
const MINUTE_MS: u64 = 60_000;

/// When each agent's state word changed, and the time of the last event
/// applied with a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    /// The time of the last event applied with a time, in milliseconds since
    /// 1970.
    last_ms: Option<u64>,
    /// Each agent's record.
    agents: BTreeMap<AgentId, Track>,
}

/// One agent's record: a store keeps it as it is ([`crate::objects`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    /// Its word after the last event that named it.
    word: StateWord,
    /// The time of the event it started at, when that was applied with one.
    started_ms: Option<u64>,
    /// The time of the event after which its word last changed, when that was
    /// applied with one.
    since_ms: Option<u64>,
    /// Each change of its word applied with a time, oldest first. Those the
    /// series no longer needs are dropped: the last one at or before the
    /// series' first minute is kept, since it says what the agent held then.
    changes: Vec<(u64, StateWord)>,
}

/// How much a state needs a person, so a minute in which an agent held several
/// shows the one that needs one most: blocked, errored, working, idle, ended.
fn need(word: StateWord) -> u8 {
    match word {
        StateWord::Blocked => 5,
        StateWord::Errored => 4,
        StateWord::Working => 3,
        StateWord::Idle => 2,
        StateWord::Ended => 1,
        StateWord::Unknown => 0,
    }
}

impl Activity {
    /// Notes that an event was applied, at `at_ms` when it had a time, and that
    /// `agent`'s word is now `word` when the event named an agent. A word that
    /// did not change, as a working agent's new line, changes nothing.
    pub(crate) fn note(&mut self, agent: Option<(&AgentId, StateWord)>, at_ms: Option<u64>) {
        if at_ms.is_some() {
            self.last_ms = at_ms;
        }
        let Some((id, word)) = agent else {
            return;
        };
        let Some(track) = self.agents.get_mut(id) else {
            self.agents.insert(
                id.clone(),
                Track {
                    word,
                    started_ms: at_ms,
                    since_ms: at_ms,
                    changes: at_ms.map(|t| (t, word)).into_iter().collect(),
                },
            );
            return;
        };
        if track.word == word {
            return;
        }
        track.word = word;
        track.since_ms = at_ms;
        if let Some(t) = at_ms {
            track.changes.push((t, word));
            let first = first_minute(t) * MINUTE_MS;
            // Drop what lies wholly before the series' first minute.
            let before = track
                .changes
                .iter()
                .take_while(|(c, _)| *c <= first)
                .count();
            if before > 1 {
                track.changes.drain(..before - 1);
            }
        }
    }

    /// The time of the last event applied with a time, in milliseconds since
    /// 1970; none in a world replayed without times.
    pub fn as_of_ms(&self) -> Option<u64> {
        self.last_ms
    }

    /// Each agent's record, for the objects a store keeps.
    pub(crate) fn tracks(&self) -> &BTreeMap<AgentId, Track> {
        &self.agents
    }

    /// The activity a store kept: the time of the last event with one, and
    /// each agent's record.
    pub(crate) fn restore(last_ms: Option<u64>, agents: BTreeMap<AgentId, Track>) -> Self {
        Self { last_ms, agents }
    }

    /// The same, from parts a snapshot keeps up to date.
    pub(crate) fn parts_mut(&mut self) -> (&mut Option<u64>, &mut BTreeMap<AgentId, Track>) {
        (&mut self.last_ms, &mut self.agents)
    }

    /// The time of the event `agent` started at; none when that event had no
    /// time.
    pub fn started_ms(&self, agent: &AgentId) -> Option<u64> {
        self.agents.get(agent)?.started_ms
    }

    /// The time of the event after which `agent`'s state word last changed;
    /// none when that event had no time.
    pub fn since_ms(&self, agent: &AgentId) -> Option<u64> {
        self.agents.get(agent)?.since_ms
    }

    /// `agent`'s state in each of the last [`SERIES_MINUTES`] minutes, oldest
    /// first, ending with the minute of [`Activity::as_of_ms`]. A minute holds
    /// the state that most needs a person among those the agent held in it
    /// (blocked, errored, working, idle, ended), and none before the agent
    /// started. Empty when no event with a time named the agent.
    pub fn series(&self, agent: &AgentId) -> Vec<Option<StateWord>> {
        let (Some(now), Some(track)) = (self.last_ms, self.agents.get(agent)) else {
            return Vec::new();
        };
        if track.changes.is_empty() {
            return Vec::new();
        }
        let last = now / MINUTE_MS;
        (first_minute(now)..=last)
            .map(|m| {
                let (from, to) = (m * MINUTE_MS, (m + 1) * MINUTE_MS);
                // The word held as the minute began, then each it changed to in it.
                let held = track.changes.iter().rev().find(|(t, _)| *t <= from);
                let during = track.changes.iter().filter(|(t, _)| *t > from && *t < to);
                held.into_iter()
                    .chain(during)
                    .map(|(_, w)| *w)
                    .max_by_key(|w| need(*w))
            })
            .collect()
    }
}

/// The first minute of the series that ends with the minute of `at_ms`, counted
/// in minutes since 1970.
fn first_minute(at_ms: u64) -> u64 {
    (at_ms / MINUTE_MS).saturating_sub(SERIES_MINUTES - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minute's edge: 30,000,000 whole minutes.
    const START: u64 = 1_800_000_000_000;

    fn vimes() -> AgentId {
        AgentId::new("author-1")
    }

    #[test]
    fn a_short_block_inside_a_working_minute_shows_blocked() {
        let mut a = Activity::default();
        a.note(Some((&vimes(), StateWord::Idle)), Some(START + 5_000));
        a.note(Some((&vimes(), StateWord::Working)), Some(START + 10_000));
        a.note(Some((&vimes(), StateWord::Blocked)), Some(START + 20_000));
        a.note(Some((&vimes(), StateWord::Working)), Some(START + 40_000));
        a.note(None, Some(START + 2 * MINUTE_MS + 1));
        let series = a.series(&vimes());
        assert_eq!(series.len(), 30);
        assert_eq!(
            &series[27..],
            [
                Some(StateWord::Blocked),
                Some(StateWord::Working),
                Some(StateWord::Working)
            ]
        );
        assert!(series[..27].iter().all(Option::is_none), "{series:?}");
    }

    #[test]
    fn changes_before_the_series_are_dropped_but_the_state_they_left_is_kept() {
        let mut a = Activity::default();
        for n in 0..100 {
            let word = if n % 2 == 0 {
                StateWord::Working
            } else {
                StateWord::Idle
            };
            a.note(Some((&vimes(), word)), Some(START + n * MINUTE_MS));
        }
        let track = &a.agents[&vimes()];
        assert!(track.changes.len() <= 31, "{}", track.changes.len());
        let series = a.series(&vimes());
        assert_eq!(series.len(), 30);
        assert!(series.iter().all(Option::is_some));
        assert_eq!(series[29], Some(StateWord::Idle));
    }

    #[test]
    fn a_world_without_times_has_none() {
        let mut a = Activity::default();
        a.note(Some((&vimes(), StateWord::Working)), None);
        assert_eq!(a.as_of_ms(), None);
        assert_eq!(a.since_ms(&vimes()), None);
        assert!(a.series(&vimes()).is_empty());
    }
}
