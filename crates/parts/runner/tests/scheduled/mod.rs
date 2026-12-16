use temet_work_core::ids::{MachineId, ProjectId};
use temet_work_core::schedule::{Cause, Change};
use temet_work_core::schedule_run::{Key, Target};
use temet_work_core::{Effect, Event, Outcome, Part, World};

pub fn requested(w: &mut World, runner: &str, machine: &str, options: &str) -> (Key, Effect) {
    let p = ProjectId::new("watch");
    if !w.projects.contains_key(&p) {
        w.apply(&Event::ProjectAdded {
            project: p.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
    }
    let text = format!("[[schedule]]\nname='bell'\non='closed'\noverlap='allow'\n{options}");
    w.apply(&Event::ProjectFileRead {
        project: p.clone(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: [(temet_work_core::flow::FILE.into(), text)].into(),
    });
    let event = |change| Event::ScheduleChanged {
        project: p.clone(),
        name: "bell".into(),
        change: Box::new(change),
    };
    w.apply(&event(Change::Triggered {
        cause: Cause::Signal("yard".into()),
    }));
    let session = options.contains("brief=");
    let machine = MachineId::new(machine);
    let account = session.then(|| temet_work_core::model::Account {
        machine: machine.clone(),
        runtime: "quill".into(),
        name: None,
    });
    w.apply(&event(Change::Placed {
        target: Box::new(Target {
            runner: runner.into(),
            machine,
            account,
            plugins: vec![],
            session,
            routed: None,
        }),
    }));
    let id = w.schedule_queues[&p].serial + 1;
    let effect = w.apply(&event(Change::Requested { id })).pop().unwrap();
    ((p, id), effect)
}

pub fn settle(w: &mut World, part: &mut dyn Part, mut result: Outcome, now: u64) -> Vec<Effect> {
    while let Outcome::Later { events, work } = result {
        for e in events {
            w.apply(&e);
        }
        result = part.settled(work.wait(), w, now);
    }
    let Outcome::Done { events, effects } = result else {
        panic!("{result:?}")
    };
    for e in events {
        w.apply(&e);
    }
    effects
}
