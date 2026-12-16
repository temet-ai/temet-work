use temet_work_command::fixture::world_moves::Logged;
use temet_work_command::fixture::world_moves::fixing;
use temet_work_command::fixture::world_moves::twelve;
use temet_work_model::event::Event;

/// In review with two rounds, then closed by a person in the tracker: a done
/// issue with a plan and rounds, which a reopen works again.
pub fn closed_by_a_person() -> Logged {
    let mut l = fixing();
    l.apply(Event::IssueSynced {
        labels: None,
        issue: twelve(),
        title: "issue watch#12".into(),
        milestone: None,
        depends_on: vec![],
        order: 12,
        from_outside: false,
        closed: true,
    });
    l
}
