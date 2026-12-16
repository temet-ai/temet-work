//! The edits a person makes to the machine's projects, groups and agents with a command
//! instead of in the machine file, and the view of what the machine file lists.

pub use temet_work_view::machine::MachineView;

pub use temet_work_command::machine::machine_refusal;

pub use temet_work_model::machine::{
    Limits, ListedAgent, MachineAgent, MachineChange, MachineGroup, MachineProject,
};
