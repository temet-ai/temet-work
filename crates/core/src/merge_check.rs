//! One issue at a time checks its change and merges in each repository.

pub use temet_work_model::merge_check::MergeCheck;

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_view::fixture::merge_check::{start, waiting};

    pub(crate) use temet_work_command::fixture::merge_check::{ready, run};
}
