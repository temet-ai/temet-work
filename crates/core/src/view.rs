//! The loop's state as data for a front end and `status --json`. Times are milliseconds since
//! 1970, dates `YYYY-MM-DD`. Left out: agents' secret digests and limit marks, folder paths, a
//! plan's settings and repositories, the fix list, settings, rules and the waiting list.

pub use temet_work_view::view::{
    AccountLine, Agent, Area, Check, CloseKind, Context, Decision, DecisionPoint, Failure, Group,
    Issue, Judged, MachineLine, MessageLine, Milestone, NoteLine, OutcomeCount, PeerQuestionLine,
    PersonCheck, Project, ProjectStage, Pull, Review, ReviewPoint, StageKind, StageLook, StageRow,
    StageRowState, StatusWord, Usage, VerdictWord, View, WriteLine, WriteState, issue_view,
    reached, shows,
};

pub use temet_work_world::view::{Dependency, StopState};

pub use temet_work_model::view::{ReadFailure, StageWord, StateWord, TrackerState, Wait, WaitKind};

#[cfg(test)]
use crate::ids::{AgentId, MachineId};
#[cfg(test)]
use crate::model::{self, AgentState};
#[cfg(test)]
use crate::world::World;
#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
mod tests {
    pub(crate) use temet_work_view::fixture::view::{FOLDER_PATH, LIMITED_MS, world};

    use super::*;
    use crate::event::Event;
    use crate::host::Host;

    #[test]
    fn the_json_snapshot_counts_outcomes_and_omits_private_fields() {
        the_json_holds_no_digest_path_fix_or_setting();
    }

    /// A host over the snapshot world after one batch, whose problems include a
    /// line for the blocked reviewer naming its readers' folder and one for the
    /// errored author naming its work folder's path.
    fn ticked() -> Host {
        let world = World {
            readers: Some(READERS_PATH.into()),
            ..world()
        };
        let mut host = Host::new(world, Vec::new());
        host.advance(0).expect("advance");
        host
    }

    const READERS_PATH: &str = "/srv/pseudopolis-yard/readers";

    fn the_json_holds_no_digest_path_fix_or_setting() {
        let host = ticked();
        for (key, path) in [
            ("blocked: reviewer-3", READERS_PATH),
            ("errored: author-4", FOLDER_PATH),
        ] {
            let line = &host.problems()[key];
            assert!(line.contains(path), "the host names it: {line}");
        }
        let w = host.world();
        let view = View::new(w, host.problems());
        let json = serde_json::to_string(&view).expect("json");
        assert_eq!(
            view.problems["blocked: reviewer-3"],
            "reviewer-3 is blocked: permission; the daemon cannot answer it"
        );
        assert_eq!(
            view.problems["errored: author-4"],
            "author-4 stopped on an error: usage limit reached; \
             the daemon sends continue 15 min after it"
        );
        let digests: Vec<String> = w
            .agents
            .values()
            .map(|a| a.secret_digest.clone().expect("every agent has one").0)
            .collect();
        assert_eq!(digests.len(), 6);
        for line in ["the clock strikes thirteen", "listening at midnight"] {
            assert!(json.contains(line), "{line} is not in {json}");
        }
        let left_out = [
            LIMITED_MS.to_string(),
            FOLDER_PATH.into(),
            READERS_PATH.into(),
            "the-luggage".into(),
            "the broom is missing".into(),
            "ring-the-bells".into(),
        ];
        for value in digests.iter().chain(&left_out) {
            assert!(!json.contains(value), "{value} is in {json}");
        }
    }

    #[test]
    fn agent_rows_track_state_changes_readings_and_runtime() {
        a_stopped_agents_line_goes_when_the_agent_has_left_that_state();
    }

    fn a_stopped_agents_line_goes_when_the_agent_has_left_that_state() {
        let mut host = ticked();
        host.handle(
            1,
            Event::AgentChanged {
                agent: AgentId::new("reviewer-3"),
                state: AgentState::Ended,
                lost: false,
            },
        )
        .expect("ended");
        assert!(host.problems().contains_key("blocked: reviewer-3"));
        let view = View::new(host.world(), host.problems());
        assert!(!view.problems.contains_key("blocked: reviewer-3"));
        assert!(view.problems.contains_key("errored: author-4"));
    }

    /// A client's lease, record and text writes, each of the kinds
    /// [`shows`] leaves out.
    fn client_writes() -> Vec<Event> {
        let ankh = crate::ids::ProjectId::new("ankh");
        let lease = |holder: Option<model::LeaseHolder>, epoch| model::ClientLease {
            project: ankh.clone(),
            kind: "drive".into(),
            key: "vimes".into(),
            holder,
            epoch,
            until_ms: 1_000,
        };
        let held = Some(model::LeaseHolder {
            machine: MachineId::new("pseudopolis"),
            pid: 12,
        });
        vec![
            Event::LeaseTaken {
                lease: lease(held, 1),
            },
            Event::LeaseGiven {
                lease: lease(None, 1),
            },
            Event::LeaseLapsed {
                lease: lease(None, 1),
            },
            Event::RecordSet {
                record: crate::records::Record {
                    project: ankh.clone(),
                    kind: "summary".into(),
                    key: "watch".into(),
                    version: 1,
                    at_ms: 1_000,
                    body: Some(serde_json::json!({"open": 3})),
                },
            },
            Event::RecordRemoved {
                project: ankh.clone(),
                kind: "summary".into(),
                key: "watch".into(),
                version: 1,
                at_ms: 2_000,
            },
            Event::TextKept {
                project: ankh,
                key: "brief".into(),
                version: 1,
                at_ms: 3_000,
            },
        ]
    }

    #[test]
    fn client_writes_only_publish_visible_changes() {
        a_clients_write_changes_nothing_shown_and_the_host_counts_only_shown_events();
        client_writes_compare_only_what_the_narrow_comparison_reads_until_a_shown_event_or_the_whole_period();
    }

    fn a_clients_write_changes_nothing_shown_and_the_host_counts_only_shown_events() {
        {
            let mut w = crate::text::stages::split();
            let without_time = |w: &World| View {
                as_of_ms: None,
                own_machine: None,
                ..View::new(w, &BTreeMap::new())
            };
            let before = without_time(&w);
            for event in client_writes() {
                assert!(!shows(&event), "{} is shown", event.kind());
                w.apply_at(5_000, &event);
                assert_eq!(
                    without_time(&w),
                    before,
                    "{} changed the view",
                    event.kind()
                );
            }
            assert!(shows(&Event::Held));
        }
        {
            let mut host = Host::new(crate::text::stages::split(), Vec::new());
            let shown = host.shown();
            for event in client_writes() {
                host.handle(5_000, event).expect("applied");
            }
            assert_eq!(host.shown(), shown);
            host.handle(6_000, Event::Held).expect("applied");
            assert_eq!(host.shown(), shown + 1);
        }
    }

    fn client_writes_compare_only_what_the_narrow_comparison_reads_until_a_shown_event_or_the_whole_period()
     {
        {
            let mut w = crate::text::stages::split();
            for event in client_writes() {
                let mut whole = crate::objects::Snapshot::of(&w);
                let mut narrow = whole.clone();
                w.apply_at(5_000, &event);
                assert_eq!(
                    narrow.diff_client_writes(&w),
                    whole.diff(&w),
                    "{} changed more than the narrow comparison reads",
                    event.kind()
                );
            }
        }
        {
            let mut host = Host::new(crate::text::stages::split(), Vec::new());
            host.flush(10_000).expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 0
                }
            );
            for (n, event) in client_writes().into_iter().enumerate() {
                let at = 10_001 + n as u64;
                host.handle(at, event).expect("applied");
                host.flush(at).expect("flushed");
            }
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 0,
                    narrow: 6
                }
            );
            host.handle(10_100, Event::Held).expect("applied");
            host.flush(10_100).expect("flushed");
            host.flush(10_200).expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 1
                }
            );
            host.flush(10_100 + crate::host::WHOLE_DIFF_EVERY_MS)
                .expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 0
                }
            );
        }
    }
}
