use temet_work_core::{Effect, Event, Outcome, Part, World};

pub fn carry_out_here(part: &mut dyn Part, effect: &Effect, world: &World, now: u64) -> Outcome {
    if !matches!(effect, Effect::Merge { .. }) {
        return temet_work_core::host::carry_out_here(part, effect, world, now);
    }
    let mut current = world.clone();
    let mut outcome = part.carry_out(effect, &current, now);
    let mut issued = None;
    while let Outcome::Later { events, work } = outcome {
        for e in &events {
            let Event::MergeIssued { issue, attempt } = e else {
                panic!("{e:?}")
            };
            assert!(issued.replace((issue.clone(), attempt.clone())).is_none());
            current.apply(e);
            assert_eq!(
                current.issues[issue].selection.issued.as_ref(),
                Some(attempt)
            );
        }
        outcome = part.settled(work.wait(), &current, now);
    }
    if let Outcome::Done { events, .. } = &mut outcome
        && let Some((issue, attempt)) = issued
    {
        assert_eq!(events.remove(0), Event::MergeSettled { issue, attempt });
    }
    outcome
}
