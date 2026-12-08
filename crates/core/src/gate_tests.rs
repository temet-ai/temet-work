//! The gate on changes to the instructions: an agent's proposal is checked for conflicts,
//! replayed and tried live before it goes in, and a person's direct change is judged after
//! it and reverted by a decision when it is found worse or in conflict.

use std::collections::BTreeMap;

use super::*;
use crate::Stream;
use crate::command::Command;
use crate::corpus::{CorpusFile, Half, Side, Subject};
use crate::effect::{Effect, ReplayFor};
use crate::event::Event;
use crate::experiment::{Arm, ExperimentRef};
use crate::ids::{ExperimentId, GroupId};
use crate::model::{AgentSpec, AgentState, DecisionKind, RuleState, Step};
use crate::scores::IssueScore;
use crate::settings::{Scope, Value};
use crate::world::World;

const NOW: u64 = 100 * DAY_MS;

const LONG: &str = "Sam Vimes walks the beat every night and checks each door on the Street of \
                    Small Gods before the bells ring twelve, then writes the rota for the morning \
                    shift and leaves it on the desk of the sergeant, who reads it aloud at the \
                    start of the day so that every watchman knows his streets and his hours.\n";

const SHORT: &str = "Walk the beat and write the rota.\n";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn night() -> GroupId {
    GroupId::new("night")
}

fn set(key: &str, value: u64) -> Event {
    Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: key.into(),
        value: Value::Number(value),
        by: "person".into(),
    }
}

fn spec() -> AgentSpec {
    AgentSpec {
        id: "deep".into(),
        runtime: "clacks".into(),
        model: "opus".into(),
        effort: None,
        escalate_to: None,
    }
}

/// Project watch, and group night that works it and reviews its corpus, its agents on
/// clacks, which reports a running cost; replays run; and the three budgets.
fn world_with(gate: u64, experiment: u64, replay: u64) -> World {
    let mut w = World::replay(&[
        Event::ProjectAdded {
            project: watch(),
            tracker: "fake".into(),
            name: "city/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: night(),
            name: "Night watch".into(),
            projects: vec![watch()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(vec![Step::Refine, Step::Author, Step::Review, Step::Gate]),
            agents: [
                (Role::CorpusReviewer, spec()),
                (Role::Author, spec()),
                (Role::Refiner, spec()),
                (Role::Reviewer, spec()),
            ]
            .into_iter()
            .collect(),
        },
        set("gate_budget", gate),
        set("experiment_budget", experiment),
        set("replay_budget", replay),
    ])
    .0;
    w.cost_runtimes.insert("clacks".into());
    w.takes_replays = true;
    w.project_files.insert(
        watch(),
        crate::files::ProjectFileState {
            commit: "c1".into(),
            ..Default::default()
        },
    );
    w
}

fn world() -> World {
    world_with(500, 1000, 2000)
}

/// Starts agent `id` of `role`, on watch's issue `issue` when one is given.
fn agent(w: &mut World, id: &str, role: Role, issue: Option<&str>) -> AgentId {
    let a = AgentId::new(id);
    if let Some(key) = issue
        && !w.issues.contains_key(&IssueId::new("watch", key))
    {
        w.apply_at(
            NOW,
            &Event::IssueSynced {
                issue: IssueId::new("watch", key),
                title: format!("Mend the gate, part {key}"),
                milestone: None,
                depends_on: Vec::new(),
                order: key.parse().unwrap_or(0),
                closed: false,
            },
        );
    }
    w.apply_at(
        NOW,
        &Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: a.clone(),
            group: night(),
            role,
            issue: issue.map(|k| IssueId::new("watch", k)),
            machine: MachineId::new("morpork"),
            folder: None,
            secret_digest: None,
            runtime: Some("clacks".into()),
            model: None,
            session_id: Some(format!("{id}-session")),
        },
    );
    a
}

fn file(path: &str, text: &str) -> CorpusFile {
    CorpusFile {
        path: path.into(),
        sha256: crate::corpus::hash_of(text.as_bytes()),
        size: text.len() as u64,
        kept: true,
    }
}

fn hash(text: &str) -> String {
    crate::corpus::hash_of(text.as_bytes())
}

const CONFIG: &str = "/home/vimes/.clacks";

/// What `agent`'s start at `at` showed of its `side` half, read at `commit` for work.
fn shows(
    w: &mut World,
    at: u64,
    agent: &AgentId,
    side: Side,
    files: &[(&str, &str)],
    commit: Option<&str>,
) {
    w.apply_at(
        at,
        &Event::CorpusRead {
            subject: Subject::Agent {
                agent: agent.clone(),
            },
            side,
            half: Half {
                from: match side {
                    Side::Work => "watch at c1".into(),
                    Side::Config => CONFIG.into(),
                },
                files: files.iter().map(|(p, t)| file(p, t)).collect(),
                why: None,
                commit: commit.map(String::from),
            },
        },
    );
}

/// A start of a fresh author on issue `issue` at `at` whose work half shows AGENTS.md
/// holding `text`, read at the default branch's head.
fn author_shows(w: &mut World, n: &mut u32, at: u64, text: &str) -> AgentId {
    *n += 1;
    let a = agent(w, &format!("author-{n}"), Role::Author, Some("1"));
    shows(w, at, &a, Side::Work, &[("AGENTS.md", text)], Some("c1"));
    a
}

/// Keeps `text` whole in the text store, as the host does for a start's files.
fn keep_text(w: &mut World, text: &str) {
    let key = crate::records::text_key(text);
    w.texts.insert(
        (watch(), key.clone()),
        crate::records::Text {
            project: watch(),
            key,
            version: 1,
            at_ms: 0,
            text: Some(text.into()),
        },
    );
}

/// The gate events of the clock at `now`, applied.
fn tick(w: &mut World, now: u64) -> (Vec<Event>, Vec<Effect>) {
    let events = w.gate_events(now, NOW);
    let mut effects = Vec::new();
    for e in &events {
        effects.extend(w.apply_at(now, e));
    }
    (events, effects)
}

/// Applies what `by` running `command` becomes, or panics.
fn run(w: &mut World, by: Option<&AgentId>, command: Command) -> (Vec<Event>, Vec<Effect>) {
    let events = w.events(by, &command).expect("taken");
    let mut effects = Vec::new();
    for e in &events {
        effects.extend(w.apply_at(NOW, e));
    }
    (events, effects)
}

fn work_piece(path: &str) -> PieceKey {
    PieceKey {
        scope: PieceScope::Work(watch()),
        path: path.into(),
    }
}

/// `by`'s proposal of `text` for `piece`, applied; its gate.
fn propose(w: &mut World, by: &AgentId, piece: PieceKey, text: &str) -> GateId {
    let (events, _) = run(
        w,
        Some(by),
        Command::Propose {
            texts: vec![ProposedText {
                piece,
                text: Some(text.into()),
            }],
            why: "the night shift forgets the beat".into(),
        },
    );
    match events.as_slice() {
        [Event::GateOpened { gate }] => gate.id,
        other => panic!("one gate opens: {other:?}"),
    }
}

/// Runs gate `gate`'s corpus reviewer: the clock starts it, it starts, and reports
/// `conflicts`. Returns the reviewer.
fn reviewed(w: &mut World, gate: GateId, conflicts: Vec<Conflict>) -> AgentId {
    let (events, effects) = tick(w, NOW);
    let reviewer = events
        .iter()
        .find_map(|e| match e {
            Event::CorpusReviewStarted { gate: g, agent, .. } if *g == gate => Some(agent.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a reviewer starts: {events:?}"));
    assert!(
        effects.contains(&Effect::ReviewCorpus { gate }),
        "{effects:?}"
    );
    let started = agent(w, &reviewer.0, Role::CorpusReviewer, None);
    assert_eq!(w.agents[&started].gate, Some(gate));
    run(
        w,
        Some(&reviewer),
        Command::CorpusReport {
            gate,
            conflicts,
            near: Vec::new(),
        },
    );
    reviewer
}

fn contradiction() -> Conflict {
    Conflict {
        kind: ConflictKind::Contradiction,
        a: Location {
            path: "AGENTS.md".into(),
            line: 1,
        },
        b: Location {
            path: "rules/night.md".into(),
            line: 4,
        },
        why: "one says walk the beat, the other says stay at the desk".into(),
    }
}

fn diff(score: &str, d: i64, low: i64, high: i64) -> ScoreDiff {
    ScoreDiff {
        score: score.into(),
        diff_milli: d,
        low_milli: low,
        high_milli: high,
        n_control: 12,
        n_variant: 12,
    }
}

fn replay_effect(diffs: Vec<ScoreDiff>) -> GateEffect {
    GateEffect {
        source: EffectSource::Replay,
        main: diffs[0].score.clone(),
        diffs,
    }
}

fn spanning() -> ScoreDiff {
    diff("rounds", 100, -200, 400)
}

/// Twelve sessions at `percent` of their requests sent in full.
fn sessions(percent: u64) -> Vec<(u64, u64)> {
    (0..12)
        .map(|n| (100, if n % 2 == 0 { percent + 1 } else { percent - 1 }))
        .collect()
}

/// The clock starts gate `gate`'s replay, which reports `effect` and `cache`.
fn replayed(w: &mut World, gate: GateId, effect: GateEffect, cache: Option<CacheCheck>) {
    let (events, effects) = tick(w, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::GateReplayStarted { gate: g, .. } if *g == gate)),
        "{events:?}"
    );
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Replay { owner: ReplayFor::Gate(g), .. } if *g == gate
        )),
        "{effects:?}"
    );
    w.apply_at(
        NOW,
        &Event::GateReplayed {
            gate,
            effect,
            cache,
        },
    );
}

fn score(issue: &IssueId, rounds: u32) -> IssueScore {
    IssueScore {
        issue: issue.clone(),
        project: watch(),
        workflow: "loop".into(),
        first_ms: 0,
        done: true,
        merged: Some(true),
        reverted: Some(false),
        steps: BTreeMap::new(),
        lost: 0,
        rounds: BTreeMap::from([("review".to_string(), rounds)]),
        ci_failures: 0,
        escalations: 0,
        overturns: 0,
        moves: 0,
        again: 0,
        corrections: Some(0),
        wall_ms: Some(1000),
        tokens: Some(1000),
        cost_cents: Some(100),
        corpus_tokens: Vec::new(),
    }
}

/// The experiment gate `gate` started.
fn experiment_of(w: &World, gate: GateId) -> ExperimentId {
    match w.gates[&gate].experiment {
        Some(ExperimentRef::Split(id)) => id,
        other => panic!("a split experiment: {other:?}"),
    }
}

/// Fills gate `gate`'s experiment with five done issues an arm, of `control` and
/// `variant` review rounds, and ends it; the events and effects, applied.
fn live_end(
    w: &mut World,
    gate: GateId,
    control: [u32; 5],
    variant: [u32; 5],
) -> (Vec<Event>, Vec<Effect>) {
    let id = experiment_of(w, gate);
    let mut scores = Vec::new();
    for (arm, rounds, tag) in [(Arm::Control, control, "c"), (Arm::Variant, variant, "v")] {
        for (n, r) in rounds.iter().enumerate() {
            let issue = IssueId::new("watch", format!("{tag}{n}"));
            w.apply_at(
                NOW,
                &Event::ExperimentAssigned {
                    experiment: id,
                    issue: issue.clone(),
                    arm,
                },
            );
            scores.push(score(&issue, *r));
        }
    }
    let events = w.experiment_end(id, &scores);
    let mut effects = Vec::new();
    for e in &events {
        effects.extend(w.apply_at(NOW, e));
    }
    (events, effects)
}

fn judged(events: &[Event]) -> Option<&Judgement> {
    events.iter().find_map(|e| match e {
        Event::GateJudged { judgement, .. } => Some(judgement),
        _ => None,
    })
}

/// A world where author-1 started on watch#1 with AGENTS.md holding LONG, then proposed
/// `text` for it; the gate.
fn proposed(text: &str) -> (World, AgentId, GateId) {
    let mut w = world();
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    let gate = propose(&mut w, &author, work_piece("AGENTS.md"), text);
    (w, author, gate)
}

#[test]
fn a_proposal_with_a_conflict_is_not_applied() {
    let (mut w, author, gate) = proposed(SHORT);
    let reviewer = reviewed(&mut w, gate, vec![contradiction()]);
    let (events, effects) = tick(&mut w, NOW);
    assert!(
        matches!(judged(&events), Some(Judgement::Refuse(why)) if why.contains("unresolved conflict")),
        "{events:?}"
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::Replay { .. } | Effect::ProposeFiles { .. }))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. }))
    );
    assert_eq!(w.gates[&gate].state, GateState::Refused);
    let again = w.events(
        Some(&reviewer),
        &Command::CorpusReport {
            gate,
            conflicts: Vec::new(),
            near: Vec::new(),
        },
    );
    assert!(again.is_err(), "{again:?}");
    let person = w.events(
        None,
        &Command::Propose {
            texts: vec![ProposedText {
                piece: work_piece("AGENTS.md"),
                text: Some(SHORT.into()),
            }],
            why: "shorter".into(),
        },
    );
    assert_eq!(
        person.expect_err("refused"),
        "a person changes a piece directly; the gate judges the change after it"
    );
    let _ = author;
}

#[test]
fn a_proposal_that_saves_tokens_with_no_score_worse_is_kept() {
    let (mut w, _, gate) = proposed(SHORT);
    assert!(w.gates[&gate].cost.delta < 0);
    assert!(w.gates[&gate].cost.per_day < 0, "{:?}", w.gates[&gate].cost);
    reviewed(&mut w, gate, Vec::new());
    let cache = cache_check(EffectSource::Replay, &sessions(24), &sessions(24));
    replayed(&mut w, gate, replay_effect(vec![spanning()]), Some(cache));
    assert_eq!(w.gates[&gate].cost.breaks_cache, Some(false));
    let (events, _) = tick(&mut w, NOW);
    let started = events.iter().find_map(|e| match e {
        Event::ExperimentStarted { experiment } => Some(experiment),
        _ => None,
    });
    let started = started.unwrap_or_else(|| panic!("it goes live: {events:?}"));
    assert_eq!(started.budget.spend_cents, Some(1000));
    assert_eq!(started.origin, crate::experiment::Origin::Gate(name(gate)));
    let (ended, effects) = live_end(&mut w, gate, [2, 3, 2, 3, 2], [3, 2, 3, 2, 2]);
    assert!(
        matches!(judged(&ended), Some(Judgement::Pass(_))),
        "{ended:?}"
    );
    let e = &w.experiments[&experiment_of(&w, gate)];
    assert_eq!(e.state, crate::experiment::State::Kept);
    let d = &w.decisions[&e.decision.expect("a decision")];
    assert_eq!(d.chosen, 0);
    assert!(
        effects.contains(&Effect::ProposeFiles { gate, write: 0 }),
        "{effects:?}"
    );
    assert_eq!(
        w.gates[&gate].writes.last().map(|x| x.text),
        Some(WriteText::After)
    );
    let mut worse = w.gates[&gate].clone();
    worse.state = GateState::Live;
    worse.effect = Some(GateEffect {
        source: EffectSource::Live,
        main: "rounds".into(),
        diffs: vec![spanning(), diff("ci_failures", -300, -500, -100)],
    });
    assert!(matches!(judge(&worse), Judgement::Refuse(why) if why.contains("ci_failures")));
}

#[test]
fn a_proposal_that_adds_tokens_with_an_effect_spanning_zero_is_refused() {
    let longer = format!("{LONG}{LONG}");
    let (mut w, _, gate) = proposed(&longer);
    assert!(w.gates[&gate].cost.delta > 0);
    reviewed(&mut w, gate, Vec::new());
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    let (events, _) = tick(&mut w, NOW);
    assert!(
        matches!(judged(&events), Some(Judgement::Refuse(why)) if why.contains("saves no tokens")),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. }))
    );
}

/// A world where two author starts showed AGENTS.md as LONG then SHORT, the gate the
/// second opened, and its review with no conflict.
fn direct() -> (World, GateId) {
    let mut w = world();
    let mut n = 0;
    keep_text(&mut w, LONG);
    author_shows(&mut w, &mut n, NOW, LONG);
    let (first, _) = tick(&mut w, NOW);
    assert!(
        !first.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "a baseline opens no gate: {first:?}"
    );
    author_shows(&mut w, &mut n, NOW + 1, SHORT);
    let (events, _) = tick(&mut w, NOW + 1);
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a gate opens: {events:?}"));
    assert!(matches!(gate.proposer, Proposer::Person { .. }));
    assert_eq!(
        gate.changes[0].before.as_ref().map(|t| t.hash.clone()),
        Some(hash(LONG))
    );
    assert!(w.pieces[&work_piece("AGENTS.md")].pending.is_empty());
    reviewed(&mut w, gate.id, Vec::new());
    (w, gate.id)
}

#[test]
fn a_persons_change_found_worse_gets_a_revert_decision() {
    let (mut w, gate) = direct();
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    let (events, _) = tick(&mut w, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. })),
        "{events:?}"
    );
    let (ended, effects) = live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    assert!(
        matches!(judged(&ended), Some(Judgement::Revert(_))),
        "{ended:?}"
    );
    let made = ended
        .iter()
        .find(|e| matches!(e, Event::DecisionMade { decision } if matches!(decision.kind, DecisionKind::Gate { .. })))
        .expect("a revert decision");
    assert_eq!(w.stream(made), Stream::Global);
    let Event::DecisionMade { decision } = made else {
        unreachable!()
    };
    assert_eq!(decision.options[decision.chosen], "revert the change");
    assert_eq!(decision.by, AgentId::new("gate-1"));
    assert!(
        effects.contains(&Effect::ProposeFiles { gate, write: 0 }),
        "{effects:?}"
    );
    assert_eq!(
        w.gates[&gate].writes.last().map(|x| x.text),
        Some(WriteText::Before)
    );
    assert_eq!(w.gates[&gate].decision, Some(decision.id));
    let (over, effects) = run(
        &mut w,
        None,
        Command::Overturn {
            decision: decision.id,
            option: 1,
            reason: "the long rota is what the sergeant reads".into(),
        },
    );
    assert!(
        over.iter()
            .any(|e| matches!(e, Event::GateOverturned { .. }))
    );
    assert!(!over.iter().any(|e| matches!(e, Event::RuleProposed { .. })));
    assert_eq!(w.gates[&gate].state, GateState::Kept);
    assert!(
        effects.contains(&Effect::Withdraw { gate, write: 1 }),
        "{effects:?}"
    );

    let (mut w, gate) = direct();
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    tick(&mut w, NOW);
    let (ended, _) = live_end(&mut w, gate, [2, 3, 2, 3, 2], [3, 2, 3, 2, 2]);
    assert!(
        matches!(judged(&ended), Some(Judgement::Keep(_))),
        "{ended:?}"
    );
    assert!(
        !ended
            .iter()
            .any(|e| matches!(e, Event::DecisionMade { .. }))
    );
}

#[test]
fn a_persons_config_change_found_in_conflict_leaves_a_note_and_a_rule_is_reverted() {
    let mut w = world();
    let a = agent(&mut w, "author-1", Role::Author, Some("1"));
    shows(&mut w, NOW, &a, Side::Config, &[("WATCH.md", LONG)], None);
    let b = agent(&mut w, "author-2", Role::Author, Some("1"));
    shows(
        &mut w,
        NOW + 1,
        &b,
        Side::Config,
        &[("WATCH.md", SHORT)],
        None,
    );
    let (events, _) = tick(&mut w, NOW + 1);
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.id),
            _ => None,
        })
        .expect("a gate opens");
    reviewed(&mut w, gate, vec![contradiction()]);
    let mut host = crate::host::Host::new(w.clone(), Vec::new());
    host.handle(NOW + 1, Event::Resumed).expect("logged");
    assert!(
        host.logged()
            .iter()
            .any(|(_, e)| matches!(e, Event::NoteWritten { note } if note.id == "gate-1-revert")),
        "the host logs the note on the issue: {:?}",
        host.logged()
    );
    let (events, effects) = tick(&mut w, NOW + 1);
    assert!(
        matches!(judged(&events), Some(Judgement::Revert(_))),
        "{events:?}"
    );
    let logged = effects
        .iter()
        .find_map(|e| match e {
            Effect::Log { event } => Some(event.as_ref().clone()),
            _ => None,
        })
        .expect("a note for the issue's holder to log");
    let Event::NoteWritten { note } = &logged else {
        panic!("{logged:?}");
    };
    assert_eq!(w.stream(&logged), Stream::Issue(IssueId::new("watch", "1")));
    assert!(w.acts_on(&Effect::Log {
        event: Box::new(logged.clone())
    }));
    assert!(
        note.text.contains("temet-work corpus apply 1"),
        "{}",
        note.text
    );
    assert_eq!(note.session.as_deref(), Some("author-2-session"));
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ProposeFiles { .. }))
    );
    assert!(crate::text::corpus_page(&w).contains("temet-work corpus apply 1"));

    let mut w = world();
    let rule = proposed_rule(&mut w);
    let (events, _) = run(&mut w, None, Command::Proposal { rule, keep: true });
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.id),
            _ => None,
        })
        .expect("a keep opens a person's gate");
    reviewed(&mut w, gate, vec![contradiction()]);
    tick(&mut w, NOW);
    assert_eq!(w.gates[&gate].state, GateState::Reverted);
    assert_eq!(w.rules[&rule].state, RuleState::Reverted);
}

/// A rule proposed from an overturn of a choice on watch#1.
fn proposed_rule(w: &mut World) -> RuleId {
    let a = agent(w, "author-9", Role::Author, Some("1"));
    let id = DecisionId(w.next_decision());
    w.apply_at(
        NOW,
        &Event::DecisionMade {
            decision: crate::model::Decision {
                id,
                issue: IssueId::new("watch", "1"),
                by: a,
                kind: DecisionKind::Choice,
                question: "Which bar locks the gate?".into(),
                options: vec!["the wooden bar".into(), "the iron bar".into()],
                chosen: 0,
                reason: "it was nearer".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                cost: Some(crate::model::Cost::Low),
                point: None,
                outcome: None,
                ran_as: None,
            },
        },
    );
    run(
        w,
        None,
        Command::Overturn {
            decision: id,
            option: 2,
            reason: "Nobby forgot it".into(),
        },
    );
    *w.rules.keys().next_back().expect("a rule")
}

#[test]
fn a_kept_rule_whose_live_effect_is_worse_ends_reverted_by_a_gate_decision() {
    let mut w = world();
    let rule = proposed_rule(&mut w);
    let (events, _) = run(&mut w, None, Command::Proposal { rule, keep: true });
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.id),
            _ => None,
        })
        .expect("a keep opens a person's gate");
    assert_eq!(w.rules[&rule].state, RuleState::Kept);
    let text = w.rules[&rule].text.clone();
    let variant = w.gate_variant(gate).expect("the before state as a variant");
    assert_eq!(
        variant.pieces,
        vec![crate::variants::Piece {
            place: crate::variants::Place::Brief,
            path: format!("rule:{}", rule.0),
            action: crate::variants::Do::Withhold,
            text: Some(text.clone()),
        }]
    );
    assert_eq!(variant.check(), Ok(()));
    assert!(
        variant
            .passages()
            .rules_shaped(vec![text.clone()])
            .is_empty()
    );
    reviewed(&mut w, gate, Vec::new());
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    let (events, _) = tick(&mut w, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. })),
        "a person's rule goes live: {events:?}"
    );
    let (ended, _) = live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    let made = ended
        .iter()
        .find(|e| {
            matches!(e, Event::DecisionMade { decision } if decision.kind == DecisionKind::Gate { gate })
        })
        .unwrap_or_else(|| panic!("a revert decision: {ended:?}"));
    assert_eq!(w.stream(made), Stream::Global);
    assert_eq!(w.gates[&gate].state, GateState::Reverted);
    assert_eq!(w.rules[&rule].state, RuleState::Reverted);
}

#[test]
fn a_replayed_brief_withholds_or_adds_one_rule_in_its_rules_passage() {
    use crate::variants::{Do, Passages, Piece, Place, Span, shaped};
    let piece = |action, text: &str| Piece {
        place: Place::Brief,
        path: "rule:1".into(),
        action,
        text: Some(text.into()),
    };
    let head = "Review watch#1.\n";
    let brief =
        format!("{head}\n\nRules from overturned decisions:\n- Lock the gate.\n- Ring the bell.\n");
    let spans = vec![Span {
        passage: "rules".into(),
        start: head.len(),
        end: brief.len(),
    }];
    let withheld = Passages::of(&[piece(Do::Withhold, "Lock the gate.")]);
    let (out, moved) = shaped(&brief, &spans, &withheld, None).expect("shaped");
    assert!(!out.contains("Lock the gate."), "{out}");
    assert!(out.contains("- Ring the bell.\n"), "{out}");
    assert_eq!(moved[0].end, out.len());
    let added = Passages::of(&[piece(Do::Add, "Wake the sergeant.")]);
    let (out, _) = shaped(head, &[], &added, None).expect("shaped");
    assert!(
        out.ends_with("Rules from overturned decisions:\n- Wake the sergeant.\n"),
        "{out}"
    );
    assert_eq!(
        added.rules_shaped(vec!["Lock the gate.".into()]),
        vec![
            "Lock the gate.".to_string(),
            "Wake the sergeant.".to_string()
        ]
    );
}

#[test]
fn a_workflow_stage_proposal_goes_live_with_no_replay() {
    let mut w = world();
    let author = agent(&mut w, "author-1", Role::Author, Some("1"));
    let stages = r#"[{"name":"plan"},{"name":"implement"}]"#;
    let gate = propose(
        &mut w,
        &author,
        PieceKey {
            scope: PieceScope::Stages(watch()),
            path: "stages".into(),
        },
        stages,
    );
    reviewed(&mut w, gate, Vec::new());
    let (events, effects) = tick(&mut w, NOW);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Replay { .. })));
    let started = events
        .iter()
        .find_map(|e| match e {
            Event::ExperimentStarted { experiment } => Some(experiment.variant.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("it goes live: {events:?}"));
    assert!(matches!(started, crate::experiment::Variant::Stages { .. }));
    let (ended, _) = live_end(&mut w, gate, [2, 3, 2, 3, 2], [1, 2, 1, 2, 1]);
    assert!(
        ended.iter().any(|e| matches!(
            e,
            Event::GateMeasured { effect, .. } if effect.source == EffectSource::Live
        )),
        "{ended:?}"
    );
    assert_eq!(w.gates[&gate].state, GateState::Passed);
}

#[test]
fn the_corpus_text_shows_a_gate_record_whole() {
    let mut w = world();
    let mut n = 0;
    author_shows(&mut w, &mut n, NOW, LONG);
    let analyst = agent(&mut w, "analyst-1", Role::Analyst, None);
    let gate = propose(&mut w, &analyst, work_piece("AGENTS.md"), SHORT);
    reviewed(&mut w, gate, vec![contradiction()]);
    tick(&mut w, NOW);
    assert_eq!(w.gates[&gate].state, GateState::Refused);
    let (resumed, _) = run(
        &mut w,
        None,
        Command::CorpusResolve {
            gate,
            conflict: 1,
            reason: "the desk rule is for the day shift".into(),
        },
    );
    for n in [0, 2] {
        let why = w
            .events(
                None,
                &Command::CorpusResolve {
                    gate,
                    conflict: n,
                    reason: "out of range".into(),
                },
            )
            .expect_err("refused");
        assert!(why.contains("has conflicts 1 to 1"), "{why}");
    }
    assert!(
        resumed
            .iter()
            .any(|e| matches!(e, Event::GateResumed { .. }))
    );
    let cache = cache_check(EffectSource::Replay, &sessions(24), &sessions(57));
    replayed(
        &mut w,
        gate,
        replay_effect(vec![diff("rounds", 900, 300, 1500)]),
        Some(cache),
    );
    tick(&mut w, NOW);
    live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    let page = crate::text::gate_page(&w, gate).expect("a page");
    let id = experiment_of(&w, gate);
    for want in [
        "proposed by analyst-1",
        "contradiction AGENTS.md:1 and rules/night.md:4",
        "resolved by person",
        "rounds: +0.900, 95% [+0.300, +1.500]",
        "full sends: 24% of requests without, 57% with",
        &format!("experiment {}: kept", id.0),
        &format!("by experiment-{}: keep the variant; not overturned", id.0),
    ] {
        assert!(page.contains(want), "{want:?} in:\n{page}");
    }
    let corpus = crate::text::corpus_page(&w);
    assert!(
        corpus.contains("gate 1 (AGENTS.md): passed, proposed by analyst-1"),
        "{corpus}"
    );

    let (mut w, gate) = direct();
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    tick(&mut w, NOW);
    let (ended, _) = live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    let decision = ended
        .iter()
        .find_map(|e| match e {
            Event::DecisionMade { decision } => Some(decision.id),
            _ => None,
        })
        .expect("a decision");
    run(
        &mut w,
        None,
        Command::Overturn {
            decision,
            option: 1,
            reason: "the long rota is what the sergeant reads".into(),
        },
    );
    let page = crate::text::gate_page(&w, gate).expect("a page");
    for want in [
        "a person: a direct change",
        "by gate-",
        "overturned by a person to keep the change",
    ] {
        assert!(page.contains(want), "{want:?} in:\n{page}");
    }
}

#[test]
fn a_passed_config_proposal_is_listed_to_apply() {
    let mut w = world();
    let a = agent(&mut w, "author-1", Role::Author, Some("1"));
    shows(&mut w, NOW, &a, Side::Config, &[("WATCH.md", LONG)], None);
    keep_text(&mut w, LONG);
    let piece = PieceKey {
        scope: PieceScope::Config(MachineId::new("morpork"), CONFIG.into()),
        path: "WATCH.md".into(),
    };
    let gate = propose(&mut w, &a, piece, SHORT);
    reviewed(&mut w, gate, Vec::new());
    replayed(
        &mut w,
        gate,
        replay_effect(vec![diff("rounds", 900, 300, 1500)]),
        None,
    );
    tick(&mut w, NOW);
    let (_, effects) = live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    assert_eq!(w.gates[&gate].state, GateState::Passed);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ProposeFiles { .. }))
    );
    let page = crate::text::corpus_page(&w);
    assert!(page.contains("To apply"), "{page}");
    assert!(
        page.contains(&format!("temet-work corpus apply {}", gate.0)),
        "{page}"
    );
}

#[test]
fn with_gate_budget_at_zero_a_proposal_waits() {
    let mut w = world_with(0, 1000, 2000);
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    let gate = propose(&mut w, &author, work_piece("AGENTS.md"), SHORT);
    let (_, effects) = tick(&mut w, NOW);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ReviewCorpus { .. }))
    );
    assert_eq!(w.gates[&gate].state, GateState::Checking);
    assert!(matches!(
        w.gates[&gate].review.state,
        ReviewState::Waiting { .. }
    ));
    let page = crate::text::corpus_page(&w);
    assert!(page.contains("waits on gate_budget"), "{page}");
    w.apply_at(NOW, &set("gate_budget", 100));
    w.apply_at(NOW, &set("experiment_budget", 0));
    let (_, effects) = tick(&mut w, NOW);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ReviewCorpus { .. }))
    );
    let page = crate::text::corpus_page(&w);
    assert!(page.contains("waits on experiment_budget"), "{page}");
}

#[test]
fn a_change_that_raises_full_sends_breaks_the_cache_and_does_not_cut_cost() {
    let (mut w, _, gate) = proposed(SHORT);
    reviewed(&mut w, gate, Vec::new());
    let cache = cache_check(EffectSource::Replay, &sessions(24), &sessions(57));
    replayed(&mut w, gate, replay_effect(vec![spanning()]), Some(cache));
    assert_eq!(w.gates[&gate].cost.breaks_cache, Some(true));
    let (events, _) = tick(&mut w, NOW);
    assert!(
        matches!(judged(&events), Some(Judgement::Refuse(why)) if why.contains("breaks the prompt cache")),
        "{events:?}"
    );
    let page = crate::text::corpus_page(&w);
    assert!(page.contains("breaks the prompt cache"), "{page}");
    assert!(page.contains("24% of requests without, 57% with"), "{page}");
    let mut same = w.gates[&gate].clone();
    let even = cache_check(EffectSource::Live, &sessions(24), &sessions(24));
    same.cost.breaks_cache = breaks_cache(&even);
    same.review.state = ReviewState::Done {
        conflicts: Vec::new(),
        near: Vec::new(),
    };
    same.effect = Some(GateEffect {
        source: EffectSource::Live,
        main: "rounds".into(),
        diffs: vec![spanning()],
    });
    assert_eq!(same.cost.breaks_cache, Some(false));
    assert!(matches!(judge(&same), Judgement::Pass(_)));
}

/// A proposal of SHORT for AGENTS.md, checked and replayed, now live.
fn live_proposal() -> (World, AgentId, GateId) {
    let (mut w, author, gate) = proposed(SHORT);
    reviewed(&mut w, gate, Vec::new());
    replayed(
        &mut w,
        gate,
        replay_effect(vec![diff("rounds", 900, 300, 1500)]),
        None,
    );
    tick(&mut w, NOW);
    assert_eq!(w.gates[&gate].state, GateState::Live);
    (w, author, gate)
}

#[test]
fn a_proposals_variant_arm_start_opens_no_gate() {
    let (mut w, _, gate) = live_proposal();
    let before = w.pieces[&work_piece("AGENTS.md")].clone();
    let variant = agent(&mut w, "author-7", Role::Author, Some("7"));
    w.apply_at(
        NOW + 1,
        &Event::AgentVariant {
            agent: variant.clone(),
            variant: crate::variants::VariantUsed::of(&w.gate_variant(gate).expect("a variant")),
        },
    );
    shows(
        &mut w,
        NOW + 1,
        &variant,
        Side::Work,
        &[("AGENTS.md", SHORT)],
        Some("c1"),
    );
    let control = agent(&mut w, "author-8", Role::Author, Some("8"));
    shows(
        &mut w,
        NOW + 1,
        &control,
        Side::Work,
        &[("AGENTS.md", LONG)],
        Some("c1"),
    );
    let (events, _) = tick(&mut w, NOW + 1);
    assert!(
        !events.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "{events:?}"
    );
    let after = &w.pieces[&work_piece("AGENTS.md")];
    assert_eq!(after.current, before.current);
    assert_eq!(after.hashes, before.hashes);
    assert!(!w.gates[&gate].landed);
}

#[test]
fn a_passed_work_proposal_opens_its_pull_request_and_is_applied_when_its_text_lands() {
    let (mut w, _, gate) = live_proposal();
    let (_, effects) = live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    assert!(effects.contains(&Effect::ProposeFiles { gate, write: 0 }));
    w.apply_at(NOW, &carried(gate, 0, Some("12")));
    let mut n = 10;
    author_shows(&mut w, &mut n, NOW + 2, SHORT);
    let (events, _) = tick(&mut w, NOW + 2);
    assert!(
        !events.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::GateWriteApplied { .. }))
    );
    assert!(w.gates[&gate].writes[0].applied);
    let third = "Ring the bell at midnight.\n";
    author_shows(&mut w, &mut n, NOW + 3, third);
    let (events, _) = tick(&mut w, NOW + 3);
    let opened = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .expect("a person's gate");
    assert!(matches!(opened.proposer, Proposer::Person { .. }));
    assert_eq!(
        opened.changes[0].before.as_ref().map(|t| t.hash.clone()),
        Some(hash(SHORT))
    );
}

#[test]
fn a_proposed_text_that_lands_before_the_gate_passes_is_judged_as_a_direct_change() {
    let (mut w, _, gate) = live_proposal();
    keep_text(&mut w, LONG);
    let first = experiment_of(&w, gate);
    let mut n = 20;
    author_shows(&mut w, &mut n, NOW + 2, SHORT);
    assert!(w.gates[&gate].landed);
    let (events, _) = tick(&mut w, NOW + 2);
    assert!(
        !events.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::ExperimentEnded { experiment, result } if *experiment == first && !result.kept
        )),
        "the experiment that measured the proposal ends: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::DecisionMade { .. }))
    );
    restarted_and_reverted(&mut w, gate, first);
}

/// Gate `gate`, landed, starts an experiment after `first` whose variant puts LONG back
/// in place, and a live effect that finds the landed text worse reverts it by a gate
/// decision.
fn restarted_and_reverted(w: &mut World, gate: GateId, first: ExperimentId) -> Vec<Event> {
    let (events, _) = tick(w, NOW + 3);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. })),
        "{events:?}"
    );
    assert_ne!(experiment_of(w, gate), first);
    let variant = w.gate_variant(gate).expect("a variant");
    assert_eq!(
        variant.pieces,
        vec![crate::variants::Piece {
            place: crate::variants::Place::Work,
            path: "AGENTS.md".into(),
            action: crate::variants::Do::Replace,
            text: Some(LONG.into()),
        }]
    );
    let (ended, _) = live_end(w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    assert!(
        matches!(judged(&ended), Some(Judgement::Revert(_))),
        "{ended:?}"
    );
    ended
}

#[test]
fn a_landed_analyst_proposal_reverted_gets_its_decision_on_the_landing_starts_issue() {
    let mut w = world();
    let mut n = 0;
    author_shows(&mut w, &mut n, NOW, LONG);
    keep_text(&mut w, LONG);
    let analyst = agent(&mut w, "analyst-1", Role::Analyst, None);
    let gate = propose(&mut w, &analyst, work_piece("AGENTS.md"), SHORT);
    reviewed(&mut w, gate, Vec::new());
    replayed(
        &mut w,
        gate,
        replay_effect(vec![diff("rounds", 900, 300, 1500)]),
        None,
    );
    tick(&mut w, NOW);
    let first = experiment_of(&w, gate);
    w.apply_at(
        NOW + 2,
        &Event::IssueSynced {
            issue: IssueId::new("watch", "5"),
            title: "Ring the bells".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 5,
            closed: false,
        },
    );
    let landing = agent(&mut w, "author-50", Role::Author, Some("5"));
    shows(
        &mut w,
        NOW + 2,
        &landing,
        Side::Work,
        &[("AGENTS.md", SHORT)],
        Some("c1"),
    );
    tick(&mut w, NOW + 2);
    assert_eq!(w.gates[&gate].landed_on, Some(IssueId::new("watch", "5")));
    w.agents.remove(&landing);
    let ended = restarted_and_reverted(&mut w, gate, first);
    let decision = ended
        .iter()
        .find_map(|e| match e {
            Event::DecisionMade { decision } if decision.kind == DecisionKind::Gate { gate } => {
                Some(decision)
            }
            _ => None,
        })
        .expect("a gate decision");
    assert_eq!(decision.issue, IssueId::new("watch", "5"));
}

#[test]
fn a_proposal_waiting_on_replay_budget_that_lands_goes_on_as_a_direct_change() {
    let mut w = world_with(500, 1000, 0);
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    keep_text(&mut w, LONG);
    let gate = propose(&mut w, &author, work_piece("AGENTS.md"), SHORT);
    let (events, _) = tick(&mut w, NOW);
    assert!(events.is_empty(), "it waits on replay_budget: {events:?}");
    assert!(matches!(
        w.gates[&gate].review.state,
        ReviewState::Waiting { .. }
    ));
    author_shows(&mut w, &mut n, NOW + 1, SHORT);
    assert!(w.gates[&gate].landed);
    assert_eq!(
        w.gates[&gate].review.state,
        ReviewState::Queued { tries: 0 }
    );
    assert!(matches!(
        w.gates[&gate].replay.state,
        ReplayState::Skipped { .. }
    ));
    reviewed(&mut w, gate, Vec::new());
    let (events, _) = tick(&mut w, NOW + 2);
    let started = events
        .iter()
        .find_map(|e| match e {
            Event::ExperimentStarted { experiment } => Some(experiment.variant.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("it goes live: {events:?}"));
    assert_eq!(
        started,
        crate::experiment::Variant::Corpus {
            role: Role::Author,
            name: name(gate),
        },
        "the authors loaded AGENTS.md, so the implement stage's role runs it"
    );
    assert_eq!(
        w.gate_variant(gate).map(|v| v.pieces[0].text.clone()),
        Some(Some(LONG.to_string()))
    );
}

#[test]
fn a_passed_work_write_lost_to_a_restart_is_asked_for_again() {
    let (mut w, _, gate) = live_proposal();
    live_end(&mut w, gate, [4, 5, 4, 5, 4], [1, 2, 1, 2, 1]);
    assert_eq!(w.gates[&gate].state, GateState::Passed);
    assert!(
        w.missing()
            .start
            .contains(&Effect::ProposeFiles { gate, write: 0 }),
        "{:?}",
        w.missing().start
    );
    w.apply_at(NOW, &carried(gate, 0, Some("12")));
    assert!(
        !w.missing()
            .start
            .contains(&Effect::ProposeFiles { gate, write: 0 })
    );
}

/// The code host carried out gate `gate`'s write `write`, with pull request `pull`.
fn carried(gate: GateId, write: usize, pull: Option<&str>) -> Event {
    Event::FilesProposed {
        gate,
        write,
        pull: pull.map(|n| GatePull {
            number: n.into(),
            address: format!("https://example.com/city/watch/pull/{n}"),
        }),
    }
}

#[test]
fn a_pull_request_opened_while_a_person_overturned_goes_on_its_own_write() {
    let (mut w, gate) = direct();
    reviewed_conflict_revert(&mut w, gate);
    let decision = w.gates[&gate].decision.expect("a decision");
    let (_, effects) = run(
        &mut w,
        None,
        Command::Overturn {
            decision,
            option: 1,
            reason: "the long rota is what the sergeant reads".into(),
        },
    );
    assert!(
        effects.contains(&Effect::Withdraw { gate, write: 1 }),
        "{effects:?}"
    );
    w.apply_at(NOW, &carried(gate, 0, Some("12")));
    let writes = &w.gates[&gate].writes;
    assert_eq!(
        writes[0].pull.as_ref().map(|p| p.number.as_str()),
        Some("12")
    );
    assert_eq!(writes[1].pull, None);
    assert!(
        w.missing()
            .start
            .contains(&Effect::Withdraw { gate, write: 1 }),
        "a withdrawal lost to a restart is asked for again"
    );
    w.apply_at(NOW, &carried(gate, 1, None));
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ProposeFiles { .. } | Effect::Withdraw { .. })),
        "a withdrawal that closed the pull request is carried out"
    );
}

#[test]
fn a_superseded_gates_experiment_ends_and_gets_no_judgement() {
    let (mut w, gate) = direct();
    keep_text(&mut w, SHORT);
    replayed(&mut w, gate, replay_effect(vec![spanning()]), None);
    tick(&mut w, NOW);
    let id = experiment_of(&w, gate);
    let mut n = 60;
    author_shows(&mut w, &mut n, NOW + 2, "A third beat.\n");
    let (events, _) = tick(&mut w, NOW + 2);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::GateSuperseded { gate: g, .. } if *g == gate))
    );
    let mut scores = Vec::new();
    for (arm, tag) in [(Arm::Control, "c"), (Arm::Variant, "v")] {
        for k in 0..5 {
            let issue = IssueId::new("watch", format!("{tag}{k}"));
            w.apply_at(
                NOW + 2,
                &Event::ExperimentAssigned {
                    experiment: id,
                    issue: issue.clone(),
                    arm,
                },
            );
            scores.push(score(&issue, if tag == "c" { 4 } else { 1 }));
        }
    }
    let late = w.experiment_end(id, &scores);
    assert!(
        late.iter()
            .any(|e| matches!(e, Event::ExperimentEnded { result, .. } if !result.kept)),
        "{late:?}"
    );
    assert!(
        !late.iter().any(|e| matches!(
            e,
            Event::GateJudged { .. } | Event::GateMeasured { .. }
        ) || matches!(e, Event::DecisionMade { decision } if decision.kind == DecisionKind::Gate { gate })),
        "{late:?}"
    );
    let (events, _) = tick(&mut w, NOW + 3);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::ExperimentEnded { experiment, result } if *experiment == id && !result.kept
        )),
        "{events:?}"
    );
    assert_eq!(w.experiments[&id].state, crate::experiment::State::Reverted);
}

#[test]
fn a_check_whose_gate_budget_went_to_zero_waits_or_is_skipped() {
    let (mut w, _, gate) = proposed(SHORT);
    assert_eq!(
        w.gates[&gate].review.state,
        ReviewState::Queued { tries: 0 }
    );
    w.apply_at(NOW, &set("gate_budget", 0));
    let (events, effects) = tick(&mut w, NOW);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ReviewCorpus { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CorpusReviewWaits { .. }))
    );
    assert_eq!(
        w.gates[&gate].review.state,
        ReviewState::Waiting {
            setting: "gate_budget".into()
        }
    );

    let mut w = world();
    let mut n = 0;
    author_shows(&mut w, &mut n, NOW, LONG);
    author_shows(&mut w, &mut n, NOW + 1, SHORT);
    let (events, _) = tick(&mut w, NOW + 1);
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.id),
            _ => None,
        })
        .expect("a gate");
    w.apply_at(NOW + 1, &set("gate_budget", 0));
    let (_, effects) = tick(&mut w, NOW + 1);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ReviewCorpus { .. }))
    );
    assert_eq!(
        w.gates[&gate].review.state,
        ReviewState::Skipped {
            setting: "gate_budget".into()
        }
    );
}

#[test]
fn a_proposal_that_mixes_stages_with_other_pieces_is_refused() {
    let mut w = world();
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    let why = w
        .events(
            Some(&author),
            &Command::Propose {
                texts: vec![
                    ProposedText {
                        piece: work_piece("AGENTS.md"),
                        text: Some(SHORT.into()),
                    },
                    ProposedText {
                        piece: PieceKey {
                            scope: PieceScope::Stages(watch()),
                            path: "stages".into(),
                        },
                        text: Some(r#"[{"name":"plan"}]"#.into()),
                    },
                ],
                why: "plan first".into(),
            },
        )
        .expect_err("refused");
    assert!(why.contains("proposed alone"), "{why}");
}

#[test]
fn a_reviewer_that_never_appears_counts_as_ended_and_frees_its_group() {
    let (mut w, _, gate) = proposed(SHORT);
    let (events, _) = tick(&mut w, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CorpusReviewStarted { tries: 1, .. }))
    );
    assert_eq!(
        w.gate_due_ms(NOW),
        Some(NOW + REVIEWER_START_MS),
        "the daemon wakes when the reviewer's wait ends"
    );
    let (events, _) = tick(&mut w, NOW + REVIEWER_START_MS - 1);
    assert!(events.is_empty(), "{events:?}");
    let (events, _) = tick(&mut w, NOW + REVIEWER_START_MS);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CorpusReviewEnded { gate: g, tries: 1 } if *g == gate)),
        "{events:?}"
    );
    let (events, _) = tick(&mut w, NOW + REVIEWER_START_MS);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::CorpusReviewStarted { tries: 2, .. })),
        "{events:?}"
    );
}

#[test]
fn a_known_hash_from_an_older_base_does_not_move_current() {
    let mut w = world();
    let mut n = 0;
    for (t, text) in [
        (1, "A rule.\n"),
        (2, "B rule.\n"),
        (3, "A rule.\n"),
        (4, "C rule.\n"),
    ] {
        author_shows(&mut w, &mut n, NOW + t, text);
    }
    let older = agent(&mut w, "author-99", Role::Author, Some("1"));
    shows(
        &mut w,
        NOW + 5,
        &older,
        Side::Work,
        &[("AGENTS.md", "D rule from an older base.\n")],
        Some("c0"),
    );
    let (events, _) = tick(&mut w, NOW + 5);
    let changes: Vec<(String, String)> = events
        .iter()
        .filter_map(|e| match e {
            Event::GateOpened { gate } => Some((
                gate.changes[0]
                    .before
                    .as_ref()
                    .map(|t| t.hash.clone())
                    .unwrap_or_default(),
                gate.changes[0]
                    .after
                    .as_ref()
                    .map(|t| t.hash.clone())
                    .unwrap_or_default(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        changes,
        vec![
            (hash("A rule.\n"), hash("B rule.\n")),
            (hash("B rule.\n"), hash("C rule.\n"))
        ]
    );
    assert_eq!(
        w.pieces[&work_piece("AGENTS.md")].current,
        Some(hash("C rule.\n"))
    );
}

#[test]
fn a_config_text_put_back_by_hand_is_seen_and_an_older_start_moves_nothing() {
    let start = |w: &mut World, id: &str, t: u64, text: &str| {
        let a = agent(w, id, Role::Author, Some("1"));
        shows(w, t, &a, Side::Config, &[("WATCH.md", text)], None);
    };
    let piece = PieceKey {
        scope: PieceScope::Config(MachineId::new("morpork"), CONFIG.into()),
        path: "WATCH.md".into(),
    };
    let mut w = world();
    start(&mut w, "author-1", NOW + 1, "A");
    start(&mut w, "author-2", NOW + 2, "B");
    start(&mut w, "author-3", NOW + 3, "A");
    let pending: Vec<(String, String)> = w.pieces[&piece]
        .pending
        .iter()
        .map(|c| (c.before.clone(), c.after.clone()))
        .collect();
    assert_eq!(
        pending,
        vec![(hash("A"), hash("B")), (hash("B"), hash("A"))]
    );
    let mut w = world();
    start(&mut w, "author-1", NOW + 1, "A");
    start(&mut w, "author-3", NOW + 3, "A");
    start(&mut w, "author-2", NOW + 2, "B");
    assert_eq!(w.pieces[&piece].current, Some(hash("A")));
    assert!(w.pieces[&piece].pending.is_empty());
}

#[test]
fn a_start_on_an_older_base_that_shows_an_unseen_text_opens_no_gate() {
    let mut w = world();
    let mut n = 0;
    author_shows(&mut w, &mut n, NOW, LONG);
    let older = agent(&mut w, "author-5", Role::Author, Some("1"));
    shows(
        &mut w,
        NOW + 1,
        &older,
        Side::Work,
        &[("AGENTS.md", SHORT)],
        Some("c0"),
    );
    let (events, _) = tick(&mut w, NOW + 1);
    assert!(!events.iter().any(|e| matches!(e, Event::GateOpened { .. })));
    let p = &w.pieces[&work_piece("AGENTS.md")];
    assert_eq!(p.current, Some(hash(LONG)));
    let loads: u64 = p.loads.iter().flat_map(|d| d.by_project.values()).sum();
    assert_eq!(loads, 2, "the older start still counts as a load");
}

#[test]
fn a_reviewer_at_gate_budget_is_stopped_and_not_started_again() {
    let mut w = world_with(150, 1000, 2000);
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    let gate = propose(&mut w, &author, work_piece("AGENTS.md"), SHORT);
    let (events, _) = tick(&mut w, NOW);
    let reviewer = events
        .iter()
        .find_map(|e| match e {
            Event::CorpusReviewStarted { agent, .. } => Some(agent.clone()),
            _ => None,
        })
        .expect("a reviewer");
    agent(&mut w, &reviewer.0, Role::CorpusReviewer, None);
    for cents in [0, 80] {
        w.readings.insert(reviewer.clone(), reading(cents));
        let (events, _) = tick(&mut w, NOW);
        assert!(events.is_empty(), "{events:?}");
    }
    w.readings.insert(reviewer.clone(), reading(160));
    let (events, effects) = tick(&mut w, NOW);
    assert!(matches!(
        events.as_slice(),
        [Event::CorpusReviewStopped {
            spent_cents: 160,
            ..
        }]
    ));
    assert!(effects.contains(&Effect::StopAgent {
        agent: reviewer.clone()
    }));
    assert!(matches!(
        w.gates[&gate].review.state,
        ReviewState::NotReviewed { .. }
    ));
    let (events, _) = tick(&mut w, NOW);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::CorpusReviewStarted { .. }))
    );
    assert_eq!(w.gates[&gate].state, GateState::Refused);
}

fn reading(cents: u64) -> crate::model::Reading {
    crate::model::Reading {
        context_tokens: 1,
        context_window: None,
        total_tokens: 1,
        cost_cents: Some(cents),
        requests: 0,
        full_requests: 0,
    }
}

#[test]
fn a_corpus_reviewer_on_a_runtime_without_a_running_cost_does_not_start() {
    let mut w = world();
    w.cost_runtimes.clear();
    let mut n = 0;
    let author = author_shows(&mut w, &mut n, NOW, LONG);
    let gate = propose(&mut w, &author, work_piece("AGENTS.md"), SHORT);
    let (_, effects) = tick(&mut w, NOW);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ReviewCorpus { .. }))
    );
    assert!(crate::text::corpus_page(&w).contains(&format!("waits on {NO_REVIEWER}")));
    author_shows(&mut w, &mut n, NOW + 1, "A new beat.\n");
    let (events, _) = tick(&mut w, NOW + 1);
    let direct = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.clone()),
            _ => None,
        })
        .expect("a person's gate");
    assert!(matches!(
        &direct.review.state,
        ReviewState::Skipped { setting } if setting == NO_REVIEWER
    ));
    let _ = gate;
}

#[test]
fn a_reviewer_that_ends_twice_without_a_report_refuses_a_proposal_and_keeps_a_direct_change() {
    let end = |w: &mut World, gate: GateId, tries: u32| {
        let (events, _) = tick(w, NOW);
        let reviewer = events
            .iter()
            .find_map(|e| match e {
                Event::CorpusReviewStarted {
                    gate: g,
                    agent,
                    tries: t,
                    ..
                } if *g == gate => {
                    assert_eq!(*t, tries);
                    Some(agent.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("a reviewer starts: {events:?}"));
        agent(w, &reviewer.0, Role::CorpusReviewer, None);
        w.apply_at(
            NOW,
            &Event::AgentChanged {
                agent: reviewer,
                state: AgentState::Ended,
                lost: false,
            },
        );
        let (events, _) = tick(w, NOW);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::CorpusReviewEnded { gate: g, .. } if *g == gate)),
            "{events:?}"
        );
    };
    let (mut w, _, gate) = proposed(SHORT);
    end(&mut w, gate, 1);
    end(&mut w, gate, 2);
    assert!(matches!(
        &w.gates[&gate].review.state,
        ReviewState::NotReviewed { why } if why.contains("twice")
    ));
    tick(&mut w, NOW);
    assert_eq!(w.gates[&gate].state, GateState::Refused);

    let mut w = world_with(500, 0, 2000);
    w.takes_replays = false;
    let mut n = 0;
    author_shows(&mut w, &mut n, NOW, LONG);
    author_shows(&mut w, &mut n, NOW + 1, SHORT);
    let (events, _) = tick(&mut w, NOW + 1);
    let gate = events
        .iter()
        .find_map(|e| match e {
            Event::GateOpened { gate } => Some(gate.id),
            _ => None,
        })
        .expect("a gate");
    end(&mut w, gate, 1);
    end(&mut w, gate, 2);
    tick(&mut w, NOW);
    assert_eq!(w.gates[&gate].state, GateState::Kept);
}

#[test]
fn a_merged_revert_opens_no_gate_and_marks_it_applied() {
    let (mut w, gate) = direct();
    reviewed_conflict_revert(&mut w, gate);
    let mut n = 30;
    author_shows(&mut w, &mut n, NOW + 5, LONG);
    let (events, _) = tick(&mut w, NOW + 5);
    assert!(
        !events.iter().any(|e| matches!(e, Event::GateOpened { .. })),
        "{events:?}"
    );
    assert!(w.gates[&gate].writes.last().is_some_and(|x| x.applied));
}

/// Gate `gate`'s replay found the change worse, so it is reverted.
fn reviewed_conflict_revert(w: &mut World, gate: GateId) {
    replayed(
        w,
        gate,
        replay_effect(vec![diff("rounds", 900, 300, 1500)]),
        None,
    );
    let (events, effects) = tick(w, NOW);
    assert!(
        matches!(judged(&events), Some(Judgement::Revert(_))),
        "{events:?}"
    );
    assert!(effects.contains(&Effect::ProposeFiles { gate, write: 0 }));
}

#[test]
fn an_overturn_after_the_revert_merged_proposes_the_change_back() {
    let (mut w, gate) = direct();
    reviewed_conflict_revert(&mut w, gate);
    let mut n = 40;
    author_shows(&mut w, &mut n, NOW + 5, LONG);
    tick(&mut w, NOW + 5);
    let decision = w.gates[&gate].decision.expect("a decision");
    let (_, effects) = run(
        &mut w,
        None,
        Command::Overturn {
            decision,
            option: 1,
            reason: "the short rota is enough".into(),
        },
    );
    assert!(
        effects.contains(&Effect::Withdraw { gate, write: 1 }),
        "{effects:?}"
    );
    assert_eq!(w.gates[&gate].state, GateState::Kept);
    assert_eq!(
        w.gates[&gate].writes.last().map(|x| (x.text, x.applied)),
        Some((WriteText::After, false))
    );
}

#[test]
fn a_reworded_list_item_is_a_near_duplicate_and_an_unrelated_one_is_not() {
    let after = "# Night\n\n- Walk the beat every night and check each door on the street before the bells ring.\n";
    let corpus = vec![
        (
            "rules/night.md".to_string(),
            "Intro.\n\n- Walk the beat every night and check each door on the street before the bell rings.\n"
                .to_string(),
        ),
        (
            "rules/day.md".to_string(),
            "- Feed the swamp dragons twice a day and clean out their pens with a long rake.\n"
                .to_string(),
        ),
    ];
    let changed = vec![("AGENTS.md".to_string(), after.to_string())];
    let mut with_change = corpus.clone();
    with_change.push(changed[0].clone());
    let found = near_duplicates(&changed, &with_change);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].a.line, 3);
    assert_eq!(found[0].b.path, "rules/night.md");
    assert_eq!(found[0].b.line, 3);
    assert!(found[0].similarity_milli >= NEAR_MILLI);
    assert!(near_duplicates(&changed, &with_change[1..]).is_empty());
}

#[test]
fn a_proposal_of_a_file_or_text_a_variant_may_not_hold_is_refused() {
    let (w, author, _) = proposed(SHORT);
    let refused = |piece: PieceKey, text: &str| {
        w.events(
            Some(&author),
            &Command::Propose {
                texts: vec![ProposedText {
                    piece,
                    text: Some(text.into()),
                }],
                why: "the night shift forgets the beat".into(),
            },
        )
        .expect_err("refused")
    };
    assert!(refused(work_piece("settings.json"), "{}").contains("no file a runtime loads"));
    assert!(refused(work_piece("../escape.md"), "x").contains("no file a runtime loads"));
    let big = "x".repeat(200 * 1024);
    let why = refused(work_piece("AGENTS.md"), &big);
    assert!(why.contains("over the 102400 a variant holds"), "{why}");
    let other = PieceKey {
        scope: PieceScope::Config(MachineId::new("morpork"), "/home/vimes/.other".into()),
        path: "WATCH.md".into(),
    };
    assert!(refused(other, "x").contains("no start has shown that config folder"));
}

#[test]
fn a_host_opens_a_gate_for_a_change_two_starts_show() {
    let mut host = crate::host::Host::new(world(), Vec::new());
    host.handle(
        NOW,
        Event::IssueSynced {
            issue: IssueId::new("watch", "1"),
            title: "Mend the gate".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
    )
    .expect("logged");
    for (n, at, text) in [(1, NOW, LONG), (2, NOW + 1, SHORT)] {
        let agent = AgentId::new(format!("author-{n}"));
        host.handle(
            at,
            Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: agent.clone(),
                group: night(),
                role: Role::Author,
                issue: Some(IssueId::new("watch", "1")),
                machine: MachineId::new("morpork"),
                folder: None,
                secret_digest: None,
                runtime: Some("clacks".into()),
                model: None,
                session_id: None,
            },
        )
        .expect("logged");
        host.handle(
            at,
            Event::CorpusRead {
                subject: Subject::Agent { agent },
                side: Side::Work,
                half: Half {
                    from: "watch at c1".into(),
                    files: vec![file("AGENTS.md", text)],
                    why: None,
                    commit: Some("c1".into()),
                },
            },
        )
        .expect("logged");
    }
    let logged = host.logged();
    assert!(
        logged
            .iter()
            .any(|(_, e)| matches!(e, Event::GateOpened { gate } if matches!(gate.proposer, Proposer::Person { .. }))),
        "{logged:?}"
    );
}

#[test]
fn the_gate_events_and_a_gate_decision_go_to_the_global_stream() {
    let (mut w, _, gate) = proposed(SHORT);
    let opened = Event::GateJudged {
        gate,
        judgement: Judgement::Pending("waits".into()),
        at_ms: NOW,
    };
    assert_eq!(w.stream(&opened), Stream::Global);
    let reviewer = reviewed(&mut w, gate, Vec::new());
    assert_eq!(
        w.stream(&Event::CorpusReviewEnded { gate, tries: 1 }),
        Stream::Global
    );
    let _ = reviewer;
}
