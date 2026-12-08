//! The part that replays an offering's stage: it runs `temet-work replay --json` as a
//! child process ([`Replayer`]) and reports what it found as the offering's event
//! ([`temet_work_core::offering::replay_event`]).

use std::sync::Arc;

use temet_work_core::cases::Side;
use temet_work_core::effect::ReplayFor;
use temet_work_core::host::Outcome;
use temet_work_core::replay::Report;
use temet_work_core::work::{Note, Work};
use temet_work_core::{Effect, Event, Part, World};

/// What runs one replay: `temet-work replay` with `args`, `--variant` naming a file
/// that holds `variant`, giving the report it printed or why it gave none.
pub trait Replayer: Send + Sync {
    /// Runs the replay to its end.
    fn replay(&self, args: &[String], variant: &str) -> Result<Report, String>;
}

/// The `temet-work` binary beside this one, run as a child process.
pub struct Child;

impl Replayer for Child {
    fn replay(&self, args: &[String], variant: &str) -> Result<Report, String> {
        let dir = crate::state_dir().join("offering-replays");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!(
            "{}-{}.toml",
            std::process::id(),
            crate::daemon::now_ms()
        ));
        std::fs::write(&file, variant).map_err(|e| format!("{}: {e}", file.display()))?;
        let me = std::env::current_exe()
            .ok()
            .and_then(|me| me.parent().map(|d| d.join("temet-work")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| "temet-work".into());
        let output = std::process::Command::new(me)
            .arg("replay")
            .args(args)
            .arg("--variant")
            .arg(&file)
            .output();
        let _ = std::fs::remove_file(&file);
        let output = output.map_err(|e| format!("temet-work replay did not start: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        serde_json::from_str(&stdout).map_err(|_| {
            let err = String::from_utf8_lossy(&output.stderr);
            format!(
                "temet-work replay gave no report ({}): {}",
                output.status,
                err.lines().next().unwrap_or("no message")
            )
        })
    }
}

/// The replays part: it carries out [`Effect::Replay`] one child process each.
pub struct Replays {
    replayer: Arc<dyn Replayer>,
}

impl Replays {
    /// The part over `replayer`.
    pub fn new(replayer: Arc<dyn Replayer>) -> Self {
        Self { replayer }
    }
}

/// What a replay brought back.
struct Replayed {
    owner: ReplayFor,
    set: Side,
    named: Vec<String>,
    report: Result<Report, String>,
}

/// The gate record a replay for `owner` is asked for by: `offering-N` or `gate-N`.
pub fn asked_by(owner: ReplayFor) -> String {
    match owner {
        ReplayFor::Offering(id) => format!("offering-{}", id.0),
        ReplayFor::Gate(id) => temet_work_core::gate::name(id),
    }
}

/// The event a replay for `owner` that brought nothing back becomes.
fn lost_event(owner: ReplayFor, set: Side, why: String) -> Event {
    match owner {
        ReplayFor::Offering(id) => Event::OfferingReplayLost { id, set, why },
        ReplayFor::Gate(gate) => Event::GateReplayLost { gate, why },
    }
}

/// The arguments of a replay of `stage` on `project`'s `set` within `budget_cents`,
/// asked for by `owner`'s gate record.
pub fn args(
    project: &str,
    stage: &str,
    set: Side,
    budget_cents: u64,
    owner: ReplayFor,
) -> Vec<String> {
    let cases = match set {
        Side::Holdout => format!("{project}:holdout"),
        _ => project.to_string(),
    };
    vec![
        "--cases".into(),
        cases,
        "--stage".into(),
        stage.into(),
        "--budget".into(),
        format!("{}.{:02}", budget_cents / 100, budget_cents % 100),
        "--asked-by".into(),
        format!("gate:{}", asked_by(owner)),
        "--json".into(),
    ]
}

impl Part for Replays {
    fn id(&self) -> &'static str {
        "offering-replays"
    }

    fn takes_replays(&self) -> bool {
        true
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
        let Effect::Replay {
            owner,
            project,
            role,
            stage,
            set,
            change,
            cases,
            budget_cents,
            ..
        } = effect
        else {
            return Outcome::NotMine;
        };
        let (owner, set) = (*owner, *set);
        let lost = |why: String| Outcome::Done {
            events: vec![lost_event(owner, set, why)],
            effects: Vec::new(),
        };
        let variant = match change.variant_file() {
            Ok(v) => v,
            Err(why) => return lost(why),
        };
        let mut args = args(&project.to_string(), stage, set, *budget_cents, owner);
        if change.changes_brief() {
            let control = match world.agent_control(project, *role) {
                Ok(c) => c,
                Err(why) => return lost(format!("the replay started no agent: {why}")),
            };
            match serde_json::to_string(&control) {
                Ok(json) => args.extend(["--control-agent".to_string(), json]),
                Err(e) => return lost(format!("the agent control: {e}")),
            }
        }
        let named = cases.clone();
        let lost_named = named.clone();
        let replayer = self.replayer.clone();
        Outcome::later(Work::blocking_or(
            move || Replayed {
                owner,
                set,
                named,
                report: replayer.replay(&args, &variant),
            },
            move |why| Replayed {
                owner,
                set,
                named: lost_named,
                report: Err(why),
            },
        ))
    }

    fn settled(&mut self, note: Note, _world: &World, _now_ms: u64) -> Outcome {
        let Ok(r) = note.downcast::<Replayed>() else {
            return Outcome::done();
        };
        let event = match (&r.report, r.owner) {
            (Ok(report), ReplayFor::Offering(id)) => {
                temet_work_core::offering::replay_event(id, r.set, &r.named, report)
            }
            (Ok(report), ReplayFor::Gate(gate)) => temet_work_core::gate::replay_event(
                gate,
                report,
                temet_work_core::gate::replay_cache(report),
            ),
            (Err(why), owner) => lost_event(owner, r.set, why.clone()),
        };
        Outcome::Done {
            events: vec![event],
            effects: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use temet_work_core::ids::{OfferingId, ProjectId};
    use temet_work_core::model::Role;
    use temet_work_core::offering::ReplayChange;
    use temet_work_core::replay::{AskedBy, ReplayStage};

    use super::*;

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<(Vec<String>, String)>>,
    }

    impl Replayer for Fake {
        fn replay(&self, args: &[String], variant: &str) -> Result<Report, String> {
            self.calls
                .lock()
                .expect("calls")
                .push((args.to_vec(), variant.to_string()));
            Ok(Report::refused(
                "ankh",
                ReplayStage::Review,
                AskedBy::Gate("offering-4".into()),
                "replay_budget is 0".into(),
            ))
        }
    }

    fn replay(change: ReplayChange, set: Side) -> Effect {
        Effect::Replay {
            owner: ReplayFor::Offering(OfferingId(4)),
            project: ProjectId::new("ankh"),
            role: Role::Reviewer,
            stage: "review".into(),
            set,
            change,
            cases: vec!["7".into()],
            budget_cents: 1250,
            run_ms: 1,
        }
    }

    fn run(part: &mut Replays, effect: &Effect) -> Vec<Event> {
        run_on(part, effect, &World::default())
    }

    fn run_on(part: &mut Replays, effect: &Effect, w: &World) -> Vec<Event> {
        match part.carry_out(effect, w, 0) {
            Outcome::Later {
                work: Work::Blocking(call),
                ..
            } => match part.settled(call.run(), w, 0) {
                Outcome::Done { events, .. } => events,
                other => panic!("{other:?}"),
            },
            Outcome::Done { events, .. } => events,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_replay_runs_the_command_once_with_the_offerings_variant_and_reports_it() {
        let fake = Arc::new(Fake::default());
        let mut part = Replays::new(fake.clone());
        let model = ReplayChange::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        };
        let events = run(&mut part, &replay(model, Side::Holdout));
        assert!(matches!(
            events.as_slice(),
            [Event::OfferingReplayLost { set: Side::Holdout, why, .. }]
                if why.contains("replay_budget is 0")
        ));
        let calls = fake.calls.lock().expect("calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].0,
            [
                "--cases",
                "ankh:holdout",
                "--stage",
                "review",
                "--budget",
                "12.50",
                "--asked-by",
                "gate:offering-4",
                "--json"
            ]
        );
        assert_eq!(calls[0].1, "model = \"opus\"\n");
    }

    /// A replayer that gives back one report.
    struct Gives(Report);

    impl Replayer for Gives {
        fn replay(&self, _args: &[String], _variant: &str) -> Result<Report, String> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn a_gates_replay_runs_as_the_gate_and_reports_its_effect_and_cache_shares() {
        let gate = temet_work_core::ids::GateId(3);
        let change = ReplayChange::Corpus(temet_work_core::variants::Variant {
            id: "gate-3".into(),
            pieces: vec![temet_work_core::variants::Piece {
                place: temet_work_core::variants::Place::Work,
                path: "AGENTS.md".into(),
                action: temet_work_core::variants::Do::Replace,
                text: Some("Walk the beat.\n".into()),
            }],
        });
        let effect = Effect::Replay {
            owner: ReplayFor::Gate(gate),
            project: ProjectId::new("ankh"),
            role: Role::Reviewer,
            stage: "review".into(),
            set: Side::Working,
            change,
            cases: Vec::new(),
            budget_cents: 900,
            run_ms: 1,
        };
        let fake = Arc::new(Fake::default());
        let events = run(&mut Replays::new(fake.clone()), &effect);
        assert!(matches!(
            events.as_slice(),
            [Event::GateReplayLost { gate: g, why }] if *g == gate && why.contains("replay_budget is 0")
        ));
        let calls = fake.calls.lock().expect("calls");
        assert!(
            calls[0].0.contains(&"gate:gate-3".to_string()),
            "{:?}",
            calls[0].0
        );
        assert!(
            calls[0].1.contains("path = \"AGENTS.md\""),
            "{}",
            calls[0].1
        );
        drop(calls);

        let mut report = Report::refused(
            "ankh",
            ReplayStage::Review,
            AskedBy::Gate("gate-3".into()),
            String::new(),
        );
        report.refused = None;
        report.measures = vec![temet_work_core::replay::MeasureResult {
            measure: temet_work_core::replay::Measure::PointsFound,
            variant: Some(0.8),
            control: Some(0.5),
            n: 6,
            difference: Some(0.3),
            interval: Some((0.1, 0.5)),
            finding: temet_work_core::replay::Finding::Better,
        }];
        report.requests = temet_work_core::replay::ArmRequests {
            variant: vec![(10, 6), (10, 5), (0, 0)],
            control: vec![(10, 2), (10, 3)],
        };
        let events = run(&mut Replays::new(Arc::new(Gives(report))), &effect);
        let [
            Event::GateReplayed {
                gate: g,
                effect,
                cache,
            },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(*g, gate);
        assert_eq!(effect.main, "points found");
        assert_eq!(
            (effect.diffs[0].diff_milli, effect.diffs[0].low_milli),
            (300, 100)
        );
        let cache = cache.as_ref().expect("cache shares");
        assert_eq!((cache.with.sessions, cache.with.no_reading), (2, 1));
        assert_eq!(
            (cache.without.mean_milli, cache.with.mean_milli),
            (250, 550)
        );
    }

    #[test]
    fn a_brief_passage_change_runs_on_the_newest_agent_with_spans_and_none_without_one() {
        let fake = Arc::new(Fake::default());
        let mut part = Replays::new(fake.clone());
        let rules = ReplayChange::Corpus(temet_work_core::variants::Variant {
            id: "offering-4".into(),
            pieces: vec![temet_work_core::variants::Piece {
                place: temet_work_core::variants::Place::Brief,
                path: "rules".into(),
                action: temet_work_core::variants::Do::Replace,
                text: Some("One rule.".into()),
            }],
        });
        let effect = replay(rules, Side::Working);
        let events = run(&mut part, &effect);
        assert!(matches!(
            events.as_slice(),
            [Event::OfferingReplayLost { set: Side::Working, why, .. }]
                if why.contains("no reviewer agent of ankh")
        ));
        assert!(fake.calls.lock().expect("calls").is_empty());

        let mut w = World::default();
        w.apply(&Event::TextKept {
            project: ProjectId::new("ankh"),
            key: temet_work_core::records::spans_key("sha256:beat"),
            version: 1,
            at_ms: 0,
        });
        w.apply(&Event::AgentStarted {
            effort: None,
            brief: Some("sha256:beat".into()),
            base: None,
            issue_text: None,
            agent: temet_work_core::ids::AgentId::new("reviewer-3"),
            group: temet_work_core::ids::GroupId::new("watch"),
            role: Role::Reviewer,
            issue: Some(temet_work_core::ids::IssueId::new("ankh", "7")),
            machine: temet_work_core::ids::MachineId::new("morpork"),
            folder: None,
            secret_digest: None,
            runtime: Some("clacks".into()),
            model: Some("sonnet".into()),
            session_id: None,
        });
        run_on(&mut part, &effect, &w);
        let calls = fake.calls.lock().expect("calls");
        assert_eq!(calls.len(), 1);
        assert!(
            calls[0].1.contains("in = \"brief\"") && calls[0].1.contains("path = \"rules\""),
            "{}",
            calls[0].1
        );
        let at = calls[0]
            .0
            .iter()
            .position(|a| a == "--control-agent")
            .expect("the agent control");
        let control: temet_work_core::replay::AgentControl =
            serde_json::from_str(&calls[0].0[at + 1]).expect("its JSON");
        assert_eq!(control.agent, "reviewer-3");
        assert_eq!(control.brief, "sha256:beat");
        drop(calls);
        assert!(part.takes_replays());
        assert!(matches!(
            part.carry_out(
                &Effect::Investigate {
                    group: temet_work_core::ids::GroupId::new("watch")
                },
                &World::default(),
                0
            ),
            Outcome::NotMine
        ));
    }
}
