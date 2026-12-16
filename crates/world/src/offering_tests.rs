use super::*;
pub(crate) use crate::fixture::offering::watch;
use crate::settings::Value;

#[test]
fn an_analyst_is_held_to_its_cost_and_time_allowance() {
    eval_cost_ratio_reads_in_thousandths();
}

pub fn eval_cost_ratio_reads_in_thousandths() {
    assert_eq!(crate::settings::ratio_milli("1.0"), Some(1000));
    assert_eq!(crate::settings::ratio_milli("1.25"), Some(1250));
    assert_eq!(crate::settings::ratio_milli("2"), Some(2000));
    assert_eq!(crate::settings::ratio_milli("0.5"), Some(500));
    assert_eq!(crate::settings::ratio_milli("1.2345"), None);
    assert_eq!(crate::settings::ratio_milli("-1"), None);
    assert_eq!(
        crate::settings::parse_value("eval_cost_ratio", "1.5"),
        Ok(Value::Text("1.5".into()))
    );
    assert!(crate::settings::parse_value("eval_cost_ratio", "lots").is_err());
    let w = World::default();
    assert_eq!(w.cost_ratio_milli(&Scope::Global), 1000);
    assert_eq!(w.analyst_budget(&watch()), 0);
    assert_eq!(w.main_score(&Scope::Global), "rounds_after");
    assert_eq!(w.analyse_every(&watch()), 7);
}
