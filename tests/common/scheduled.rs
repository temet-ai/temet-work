use super::schedule_core::{
    Effect, Event, World,
    ids::{MachineId, ProjectId},
    schedule::{Cause, Change},
    schedule_run::{Execution, Phase, Target},
};

pub fn live() -> (World, Execution) {
    let p = ProjectId::new("watch");
    let mut w = World {
        worktrees: Some("/watch".into()),
        ..World::default()
    };
    w.apply(&Event::ProjectAdded {
        project: p.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: p.clone(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: [(
            super::schedule_core::flow::FILE.into(),
            "[[schedule]]\nname='lamps'\non='closed'\nbrief='Count the lamps'".into(),
        )]
        .into(),
    });
    let event = |change| Event::ScheduleChanged {
        project: p.clone(),
        name: "lamps".into(),
        change: Box::new(change),
    };
    w.apply(&event(Change::Triggered {
        cause: Cause::Signal("watch".into()),
    }));
    w.apply(&event(Change::Placed {
        target: Box::new(Target {
            machine: MachineId::new("tower"),
            runner: "watch".into(),
            account: Some(super::schedule_core::model::Account {
                machine: MachineId::new("tower"),
                runtime: "quill".into(),
                name: None,
            }),
            plugins: vec![],
            routed: None,
            session: true,
        }),
    }));
    let id = w.schedule_queues[&p].serial + 1;
    let Effect::RunSchedule { run, .. } = w.apply(&event(Change::Requested { id })).pop().unwrap()
    else {
        panic!()
    };
    let mut e = w.execution(&p, &run, 1).unwrap();
    e.phase = Phase::Running;
    e.commit = Some("b".repeat(40));
    e.terminal = Some("t8".into());
    e.secret = Some(super::schedule_core::sender::Digest("a".repeat(64)));
    (w, e)
}
