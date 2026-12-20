//! The two configuration files, a project's `.temet-work/config.toml` and a
//! machine's `~/.config/temet-work/config.toml`, and [`KEYS`], the one table of
//! every key they hold with the comment that says what it does.

pub(crate) use temet_work_model::files::without_commit;
pub use temet_work_model::files::{
    AddAnswers, Authors, File, Given, KEYS, Key, Lacks, MachineProject, NewAgent, NewGroup,
    PROJECT_FILE, ProjectAnswers, ProjectFile, ProjectFileState, QUESTIONS, Question, RepoSays,
    comment, commented_keys, find, home, misplaced, of_a_project_file, parse_project, quote,
    settings_table, unknown, write_agent, write_group, write_machine_project, write_project,
    written,
};
