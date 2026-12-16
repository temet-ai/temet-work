//! The harness contract across a process boundary: one [`Request`] for each
//! [`Harness`] method a runtime outside this process answers, the [`Reply`] to
//! it, and a line of text when it fails. [`IN_PROCESS`] methods stay here.

use std::path::PathBuf;

use crate::{Brief, Harness, Program, Reading, Resume, Session, Takes};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "harness";

/// The contract's major version. Raised when a method or field is removed or renamed, a field
/// becomes required, or a field's type changes.
pub const MAJOR: u32 = 1;

/// The contract's minor version, raised for any change that is not major, such as an added
/// method or optional field or a changed description.
pub const MINOR: u32 = 15;

/// The trait methods no request names: the runtime's id, whether it is the
/// build's default, its input box check, its instruction-file rules and
/// whether it resumes sessions.
pub const IN_PROCESS: &[&str] = &[
    "id",
    "small_model",
    "is_default",
    "input_check",
    "interactive",
    "agent_directory",
    "corpus",
    "resumes",
    "agent_args",
    "reports_cost",
    "opened",
    "project_sessions",
    "transcript",
];

/// A call to a runtime, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    /// A single prompt without a terminal, when discovery advertises one_shot.
    OneShot {
        model: String,
        prompt: String,
    },
    ScheduleProgram {
        brief: crate::ScheduleBrief,
    },
    /// The program that starts an agent with this brief.
    Program {
        /// The brief.
        brief: Brief,
    },
    /// The models, efforts and permissions an agent of it may name.
    Takes,
    /// Marks a folder as one agents may work in, in the runtime's user files.
    Trust {
        /// The folder.
        folder: PathBuf,
        /// The folder the runtime's user files are in.
        home: PathBuf,
    },
    /// The program that does what `trust` does, on the folder's machine.
    TrustProgram {
        /// The folder.
        folder: PathBuf,
    },
    /// Whether it takes the id its session is to have.
    TakesSessionId,
    /// The latest reading of a session from the runtime's own files.
    Usage {
        /// The session.
        session: Session,
    },
    /// The program that reads a session on the agent's machine.
    UsageProgram {
        /// The session.
        session: Session,
    },
    /// The id a session has in the runtime's own files.
    FoundSessionId {
        /// The session.
        session: Session,
    },
    /// The program that carries on a session in place of a lost agent.
    ResumeProgram {
        /// The brief of the agent that carries it on.
        brief: Brief,
        /// The session to carry on, and what it is told.
        resume: Resume,
    },
    /// Whether a session can be resumed in a folder.
    HasSession {
        /// The folder.
        folder: PathBuf,
        /// The session's id.
        id: String,
    },
    /// The program that runs `has_session` on the agent's machine.
    HasSessionProgram {
        /// The folder.
        folder: PathBuf,
        /// The session's id.
        id: String,
    },
    /// The variable that names the folder of an account's sign-in.
    AccountVar,
    /// Where the runtime's user files are on this machine.
    Home,
    /// Whether it trusts a folder only for an agent under an account.
    TrustsOnlyAccounts,
    /// Whether the account whose folder the variable names is signed in.
    SignedIn,
}

/// A runtime's answer to a [`Request`] of the same method.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum Reply {
    /// The final text of a one-shot prompt.
    OneShot(String),
    ScheduleProgram(Program),
    /// The program.
    Program(Program),
    /// What it takes.
    Takes(Takes),
    /// The folder is trusted.
    Trust,
    /// The program, when the runtime needs a folder trusted.
    TrustProgram(Option<Program>),
    /// Whether it takes a session id.
    TakesSessionId(bool),
    /// The reading, when its files say anything about the session.
    Usage(Option<Reading>),
    /// The program, when the runtime has a reader.
    UsageProgram(Option<Program>),
    /// The id, when it is found.
    FoundSessionId(Option<String>),
    /// The program, when the runtime resumes sessions.
    ResumeProgram(Option<Program>),
    /// The session can be resumed there.
    HasSession,
    /// The program, when the runtime resumes sessions.
    HasSessionProgram(Option<Program>),
    /// The variable, when the runtime takes accounts.
    AccountVar(Option<String>),
    /// The folder, when it has one.
    Home(Option<PathBuf>),
    /// Whether it trusts only accounts' folders.
    TrustsOnlyAccounts(bool),
    /// Whether it is signed in, and why not.
    SignedIn(crate::SignIn),
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side.
pub fn answer(adapter: &dyn Harness, request: Request) -> Result<Reply, String> {
    Ok(match request {
        Request::OneShot { model, prompt } => Reply::OneShot(
            adapter
                .one_shot(&model, &prompt, &crate::Process)
                .map_err(|e| e.reason().to_string())?,
        ),
        Request::ScheduleProgram { brief } => {
            Reply::ScheduleProgram(adapter.schedule_program(&brief)?)
        }
        Request::Program { brief } => Reply::Program(adapter.program(&brief)),
        Request::Takes => Reply::Takes(adapter.takes()),
        Request::Trust { folder, home } => {
            adapter.trust(&folder, &home)?;
            Reply::Trust
        }
        Request::TrustProgram { folder } => Reply::TrustProgram(adapter.trust_program(&folder)),
        Request::TakesSessionId => Reply::TakesSessionId(adapter.takes_session_id()),
        Request::Usage { session } => Reply::Usage(adapter.usage(&session)),
        Request::UsageProgram { session } => Reply::UsageProgram(adapter.usage_program(&session)),
        Request::FoundSessionId { session } => {
            Reply::FoundSessionId(adapter.found_session_id(&session))
        }
        Request::ResumeProgram { brief, resume } => {
            Reply::ResumeProgram(adapter.resume_program(&brief, &resume))
        }
        Request::HasSession { folder, id } => {
            adapter.has_session(&folder, &id)?;
            Reply::HasSession
        }
        Request::HasSessionProgram { folder, id } => {
            Reply::HasSessionProgram(adapter.has_session_program(&folder, &id))
        }
        Request::AccountVar => Reply::AccountVar(adapter.account_var()),
        Request::Home => Reply::Home(adapter.home()),
        Request::TrustsOnlyAccounts => Reply::TrustsOnlyAccounts(adapter.trusts_only_accounts()),
        Request::SignedIn => Reply::SignedIn(adapter.signed_in()?),
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_world::wire::document::<Request, Reply, String>(FAMILY, MAJOR, MINOR, IN_PROCESS)
}
