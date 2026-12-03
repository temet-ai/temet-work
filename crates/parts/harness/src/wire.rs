//! The harness (runtime) contract as it crosses a process boundary: one
//! [`Request`] for each [`Harness`](crate::Harness) method a runtime outside
//! this process answers, the [`Reply`] to it, and a line of text when it fails,
//! as [`Harness::trust`](crate::Harness::trust) gives one. The methods in
//! [`IN_PROCESS`] stay in this process. [`schema`] writes them as one JSON
//! Schema document, committed at `schema/harness/v<MAJOR>.json`.
//!
//! Removing or renaming a method or a field, making a field required, or
//! changing a field's type raises [`MAJOR`]; adding a method or an optional
//! field raises [`MINOR`] (`docs/extensions.md`, "The contracts").

use std::path::PathBuf;

use crate::{Brief, Program, Reading, Resume, Session, Takes};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "harness";

/// The contract's major version.
pub const MAJOR: u32 = 1;

/// The contract's minor version.
pub const MINOR: u32 = 0;

/// The trait methods no request names: the runtime's id, and whether it is
/// the build's default, which the build decides.
pub const IN_PROCESS: &[&str] = &["id", "is_default"];

/// A call to a runtime, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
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
}

/// A runtime's answer to a [`Request`] of the same method.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum Reply {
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
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_core::wire::document::<Request, Reply, String>(FAMILY, MAJOR, MINOR, IN_PROCESS)
}
