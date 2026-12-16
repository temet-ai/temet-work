//! What `temet-work` prints and does for one command, run as the built binary or called in
//! the test's process.

mod each;
mod short_dir;

#[path = "command_line/agent_usage.rs"]
mod agent_usage;
#[path = "command_line/brief_print.rs"]
mod brief_print;
#[path = "command_line/cli.rs"]
mod cli;
#[path = "command_line/corpus.rs"]
mod corpus;
#[path = "command_line/trust_folder.rs"]
mod trust_folder;
