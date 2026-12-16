//! Eval cases: the split, the canaries, the versions, a new merge, the build
//! slot and who may read them.

pub(crate) use crate::fixture::cases::{HOLDOUT, WORKING, ankh, run};

use super::*;
use crate::tests_changed::RunOutcome;

#[test]
fn each_case_is_on_the_side_its_fixed_hash_gives_and_the_judge_keeps_only_a_test_that_fails_at_the_base_and_passes_at_the_head()
 {
    for k in HOLDOUT {
        assert_eq!(side(&ankh(), k), Side::Holdout, "ankh#{k}");
    }
    for k in WORKING {
        assert_eq!(side(&ankh(), k), Side::Working, "ankh#{k}");
    }
    for n in 0..200 {
        let k = n.to_string();
        assert_eq!(side(&ankh(), &k), side(&ankh(), &k));
    }
    let holdout = (0..1000)
        .filter(|n| side(&ankh(), &n.to_string()) == Side::Holdout)
        .count();
    assert!((150..=250).contains(&holdout), "{holdout} of 1000");

    use RunOutcome::{Failed, NotRun, Passed};
    assert_eq!(judge(&run(Failed, Passed)), Ok(()));
    assert_eq!(judge(&run(Passed, Passed)), Err(Refusal::PassesAtBase));
    assert_eq!(
        judge(&run(Failed, Failed)),
        Err(Refusal::FailsAtHead {
            tail: "the head said so".into()
        })
    );
    let not_run = judge(&run(NotRun, NotRun)).unwrap_err();
    assert!(!not_run.is_final(), "{not_run:?}");
    let mut cut = run(Failed, NotRun);
    cut.at_head.tail = "Compiling ankh\n  SIGTERM (1/2) watch::rota\n\nit ran over its limit of 600 s and was ended\n".into();
    assert_eq!(
        judge(&cut).unwrap_err().reason(),
        "not run: at the head: it ran over its limit of 600 s and was ended"
    );
    assert!(!judge(&run(Failed, NotRun)).unwrap_err().is_final());
    assert_eq!(Refusal::PassesAtBase.reason(), "passes at the base commit");
}
