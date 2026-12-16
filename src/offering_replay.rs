//! The part that replays an offering's stage: it runs `temet-work replay --json` as a
//! child process ([`Replayer`]) and reports what it found as the offering's event
//! ([`temet_work_core::offering::replay_event`]).

use std::sync::Arc;

use temet_work_core::cases::Side;
use temet_work_core::host::Outcome;
use temet_work_core::ids::OfferingId;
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
    id: OfferingId,
    set: Side,
    named: Vec<String>,
    report: Result<Report, String>,
}

/// The arguments of a replay of `stage` on `project`'s `set` within `budget_cents`,
/// asked for by offering `id`'s gate.
pub fn args(
    project: &str,
    stage: &str,
    set: Side,
    budget_cents: u64,
    id: OfferingId,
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
        format!("gate:offering-{}", id.0),
        "--chain".into(),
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
            offering,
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
        let (id, set) = (*offering, *set);
        let lost = |why: String| Outcome::Done {
            events: vec![Event::OfferingReplayLost { id, set, why }],
            effects: Vec::new(),
        };
        let variant = match change.variant_file() {
            Ok(v) => v,
            Err(why) => return lost(why),
        };
        let mut args = args(&project.to_string(), stage, set, *budget_cents, id);
        if change.changes_brief() {
            let control = match temet_work_core::offering::agent_control(world, project, *role) {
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
                id,
                set,
                named,
                report: replayer.replay(&args, &variant),
            },
            move |why| Replayed {
                id,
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
        let event = match &r.report {
            Ok(report) => temet_work_core::offering::replay_event(r.id, r.set, &r.named, report),
            Err(why) => Event::OfferingReplayLost {
                id: r.id,
                set: r.set,
                why: why.clone(),
            },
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

    use temet_work_core::ids::ProjectId;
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
            offering: OfferingId(4),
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
    fn an_offerings_replay_runs_its_variant_once_and_a_brief_change_runs_on_the_newest_agent() {
        cases![
            a_replay_runs_the_command_once_with_the_offerings_variant_and_reports_it,
            a_brief_passage_change_runs_on_the_newest_agent_with_spans_and_none_without_one,
        ];
    }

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
                "--chain",
                "--json"
            ]
        );
        assert_eq!(calls[0].1, "model = \"opus\"\n");
    }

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
            fresh: None,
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
