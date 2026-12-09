//! Runs several cases in one test, each to its end, and fails naming every case that failed.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// Runs each named case in order; a panicking case is named and the rest still run.
pub fn run(cases: &[(&str, fn())]) {
    let failed: Vec<&str> = cases
        .iter()
        .filter(|(_, case)| catch_unwind(AssertUnwindSafe(case)).is_err())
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
