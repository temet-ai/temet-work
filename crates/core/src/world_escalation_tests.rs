//! The escalation ladder: an issue that keeps going back to be fixed
//! steps its author's effort up, then switches it to the agent its agent
//! escalates to, and never before the second send-back.

pub(crate) use temet_work_command::fixture::world_escalation::{
    Run, catalog, climb, climber, group, runs, spec, watch44, worked,
};

use super::*;
use crate::settings::Scope;

#[test]
fn an_arbiters_send_back_escalates_a_move_restarts_the_ladder_and_a_replay_keeps_its_steps() {
    a_replay_of_the_log_gives_the_same_steps_runtime_model_effort_and_text();
    a_step_before_the_model_rule_stays_and_a_later_author_keeps_its_stages_model();
    a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream();
}

fn a_replay_of_the_log_gives_the_same_steps_runtime_model_effort_and_text() {
    let mut run = worked(climber(), &[]);
    run.block();
    run.block();
    run.end(&AgentId::new("author-1"));
    run.start_author();
    run.block();
    run.end(&AgentId::new("author-2"));
    run.start_author();
    run.block();
    let (replayed, _) = World {
        catalog: catalog(),
        ..World::default()
    }
    .replay_onto(&run.log);
    assert_eq!(replayed.issues, run.w.issues);
    assert_eq!(
        replayed.chosen(&group(), Role::Author, Some(&watch44())),
        run.w.chosen(&group(), Role::Author, Some(&watch44()))
    );
    let status = crate::text::text(&run.w, &BTreeMap::new());
    assert_eq!(crate::text::text(&replayed, &BTreeMap::new()), status);
    assert!(
        status.contains("; author agent deep (escalated at round 4: review block)"),
        "{status}"
    );
    let read = Ok(crate::IssueText {
        meta: None,
        from: "the tracker".into(),
        text: String::new(),
    });
    let issue = crate::text::issue(&run.w, &watch44(), &read).expect("known");
    assert_eq!(
        crate::text::issue(&replayed, &watch44(), &read),
        Some(issue.clone())
    );
    for line in [
        "Escalations:\n  - effort medium (escalated at round 2: review block)\n  \
         - effort high (escalated at round 3: review block)\n  \
         - agent deep (escalated at round 4: review block)\n",
        "  author: deep (escalated at round 4: review block) of group watch: beta, gpt-5, \
         effort high\n",
    ] {
        assert!(issue.contains(line), "{line} is not in {issue}");
    }
    let mut run = worked(climber(), &[]);
    run.block();
    run.block();
    let issue = crate::text::issue(&run.w, &watch44(), &read).expect("known");
    assert!(
        issue.contains(
            "  author: coder of group watch: alpha, sonnet, effort medium (escalated at \
             round 2: review block)\n"
        ),
        "{issue}"
    );
    let settings = run.w.in_effect(&Scope::Task(watch44()), Some(Role::Author));
    let effort = settings
        .iter()
        .find(|(k, _)| *k == "effort")
        .map(|(_, r)| r.by.clone());
    assert_eq!(
        effort,
        Some(Some("escalation at round 2 (review block)".into()))
    );
}

fn a_step_before_the_model_rule_stays_and_a_later_author_keeps_its_stages_model() {
    let counters = serde_json::to_string(&World::default().counters).expect("counters");
    assert!(!counters.contains("stage_models_kept"), "{counters}");
    let mut run = worked(spec("coder", "alpha", "sonnet", Some("high")), &[]);
    run.set_stage("model = 'opus'");
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
    run.ci_fails();
    run.ci_fails();
    let step = run.w.issues[&watch44()].escalations.last().cloned();
    assert_eq!(
        step.and_then(|e| e.agent).map(|a| a.id),
        Some("coder".into())
    );
    run.apply(Event::StageModelsKept);
    assert_eq!(run.author(), runs("alpha", "sonnet", Some("high")));
    let replayed = |run: &Run| {
        let empty = World {
            catalog: catalog(),
            ..World::default()
        };
        let (w, _) = empty.replay_onto(&run.log);
        assert_eq!(w.issues, run.w.issues);
        assert!(w.counters.stage_models_kept);
    };
    replayed(&run);
    run.apply(Event::Moved {
        issue: watch44(),
        stage: Stage::Ready,
    });
    replayed(&run);
    let steps = climb(&mut run);
    assert!(steps.is_empty(), "{steps:?}");
    assert_eq!(run.author(), runs("alpha", "opus", Some("high")));
}

fn a_daemon_records_the_model_rule_once_while_it_decides_the_global_stream() {
    let claims = |global| {
        Some(crate::Claims {
            daemon: "vimes".into(),
            global,
            ..Default::default()
        })
    };
    let recorded = |host: &crate::Host| {
        host.logged()
            .iter()
            .filter(|(_, e)| matches!(e, Event::StageModelsKept))
            .count()
    };
    let mut host = crate::Host::new(World::default(), Vec::new());
    host.set_claims(claims(false));
    host.keep_stage_models(1).expect("a start");
    host.recover(2).expect("a round");
    assert_eq!(recorded(&host), 0, "another daemon decides the stream");
    host.set_claims(claims(true));
    host.recover(3).expect("a round");
    host.recover(4).expect("a round");
    assert_eq!(recorded(&host), 1, "it took the stream over");
    host.reload(World::default());
    host.recover(5).expect("a round");
    host.recover(6).expect("a round");
    assert_eq!(recorded(&host), 1, "the commit that held it failed");
}
