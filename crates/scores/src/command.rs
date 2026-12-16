//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

pub use temet_work_view::command::{
    COMMAND_DEADLINE, FIRST_VIEW_DEADLINE, RECONNECT_FROM, RECONNECT_UP_TO, Request,
};

pub use temet_work_command::command::taken_off;
pub use temet_work_command::command::{Commands, depending, filing};
#[cfg(test)]
pub use temet_work_command::fixture::command_plan_settings::plan as test_plan;

#[cfg(test)]
pub use temet_work_world::fixture::command_plan_settings::refining;

pub use temet_work_model::command::{At, Command, PERSON};
