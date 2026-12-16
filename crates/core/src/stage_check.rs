//! Work on the author's commit before a round reaches its reviewers.

pub use temet_work_model::stage_check::{Action, Job, Preparation, ResultOf, Update};

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_command::fixture::stage_check::add_check;

    pub(crate) use temet_work_world::fixture::stage_check::{check, finish, submit, watch};
}
