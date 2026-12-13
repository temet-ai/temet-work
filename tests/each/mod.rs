//! Runs several cases in one test, each to its end, and fails naming every case that failed.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs each named case in order; a panicking case is named and the rest still run.
pub fn run(cases: &[(&str, fn())]) {
    let failed: Vec<&str> = cases
        .iter()
        .filter(|(name, case)| {
            let began = std::time::Instant::now();
            let result = catch_unwind(AssertUnwindSafe(case));
            eprintln!("check: {name} took {} ms", began.elapsed().as_millis());
            result.is_err()
        })
        .map(|(name, _)| *name)
        .collect();
    assert!(failed.is_empty(), "failed cases: {failed:?}");
}

/// Runs related checks against one fixture while retaining a diagnostic for each check.
pub fn run_with(cases: &[(&str, &dyn Fn())]) {
    let failed: Vec<&str> = cases
        .iter()
        .filter(|(name, case)| {
            let began = std::time::Instant::now();
            let result = catch_unwind(AssertUnwindSafe(|| case()));
            eprintln!("check: {name} took {} ms", began.elapsed().as_millis());
            result.is_err()
        })
        .map(|(name, _)| *name)
        .collect();
    assert!(failed.is_empty(), "failed cases: {failed:?}");
}

/// Runs the listed case functions through [`run`], each named by its function's name.
macro_rules! cases {
    ($($(#[$attr:meta])* $case:ident),+ $(,)?) => {{
        let mut list: Vec<(&str, fn())> = Vec::new();
        $(
            $(#[$attr])*
            list.push((stringify!($case), $case));
        )+
        $crate::each::run(&list);
    }};
}

pub(crate) use cases;
