//! What runtimes and runners hand each other through the daemon: the program to
//! start, and the brief an agent starts with. Runtimes make a [`Program`] from a
//! [`Brief`]; runners start it. Neither names the other.

pub use temet_work_model::launch::{
    AGENT_VAR, AgentFile, BIN_VAR, Brief, Builders, Continues, Fresh, InitialInput, InputBox,
    InputCheck, Launch, PERSON_VAR, Program, Readiness, Resume, ResumeRun, SECRET_VAR, Sandbox,
    ScheduleBrief, ScheduleProgram, SignIn, WarmBrief, WarmBuilders, person_token_path,
};
