//! What temet-work reads from its machine file, project files and records on disk, and the
//! parts, runtimes and extensions a configuration gives it.

mod each;

#[path = "configuration/cases.rs"]
mod cases;
#[path = "configuration/codehosts.rs"]
mod codehosts;
#[path = "configuration/documented_example.rs"]
mod documented_example;
#[path = "configuration/extensions.rs"]
mod extensions;
#[path = "configuration/mix.rs"]
mod mix;
#[path = "configuration/own_files.rs"]
mod own_files;
#[path = "configuration/settings.rs"]
mod settings;
#[path = "configuration/starts.rs"]
mod starts;
