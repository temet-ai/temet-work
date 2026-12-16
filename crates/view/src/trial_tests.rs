//! Rules on trial: a rule on trial is kept when the issues it reaches merge no
//! worse than as many the group merged before, else reverted. A person's keep or
//! drop wins over either.

pub(crate) use temet_work_command::fixture::trial::Run;
pub use temet_work_command::fixture::trial::{before, watch};

use super::*;
use crate::model::Role;

#[test]
fn status_shows_issues_left_on_trial_and_a_finished_trials_numbers() {
    let status = |run: &Run| crate::text::text(&run.w, &Default::default());
    let mut run = before();
    assert!(status(&run).contains("  1 proposed: "), "{}", status(&run));
    run.trial(1).expect("a person may");
    let line = "; on trial in core: 2 of 2 issues left, none in it yet\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    run.merged(&watch("3"), 0, 0);
    run.sync(&watch("4"), false);
    run.start(Role::Refiner, &watch("4"));
    let line = "; on trial in core: 1 of 2 issues left (watch#3, watch#4 in it)\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    assert!(status(&run).contains("  1 on trial: "), "{}", status(&run));
    run.apply(Event::RuleAnswered {
        rule: RuleId(1),
        keep: true,
    });
    let line = " (from decision 3 on watch#1, decided by refiner-1, overturned by person); a person answered it during its trial\n";
    assert!(status(&run).contains("  1 kept: "), "{}", status(&run));
    assert!(status(&run).contains(line), "{}", status(&run));
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.merged(&watch("4"), 0, 0);
    run.end_trials();
    let line = "; trial over 2 issues: 0 overturned and 2 review rounds, against 2 and 4 in the 2 before\n";
    assert!(status(&run).contains(line), "{}", status(&run));
    assert!(status(&run).contains("  1 kept: "), "{}", status(&run));
}
