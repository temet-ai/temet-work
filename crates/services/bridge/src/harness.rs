//! A runtime from outside the repository: a program that answers the harness
//! contract (`harness::wire`) over JSON-RPC lines ([`crate::rpc`]), asked for
//! its programs away from the daemon's loop.

use std::path::Path;

use harness::wire::{self, Reply, Request};
use harness::{Blocking, Brief, Harness, Program, Resume, Takes};
use serde_json::Value;

use crate::launch::Launch;
use crate::rpc::{self, Failed, Rpc};

/// A bridged runtime. Cloning shares its program.
#[derive(Clone)]
pub struct Bridged {
    rpc: Rpc,
    takes: Takes,
    takes_session_id: bool,
    minor: u32,
    features: Vec<String>,
    small_model: Option<String>,
}

/// The folder `request` is about, if it is about one.
fn folder_of(request: &Request) -> Option<&Path> {
    match request {
        Request::Program { brief } | Request::ResumeProgram { brief, .. } => {
            brief.folder.as_deref()
        }
        Request::ScheduleProgram { brief } => Some(&brief.folder),
        Request::Trust { folder, .. }
        | Request::TrustProgram { folder }
        | Request::HasSession { folder, .. }
        | Request::HasSessionProgram { folder, .. } => Some(folder),
        _ => None,
    }
}

/// Starts the runtime extension `id` as `launch` says, asks it what it is, and
/// what it takes: an extension of another family or another major version is
/// refused, naming both.
pub fn start(id: &str, launch: impl Into<Launch>) -> Result<Bridged, String> {
    let rpc = Rpc::new(id, wire::FAMILY, wire::MAJOR, wire::MINOR, launch);
    let found = rpc.discover()?;
    let minor = found
        .protocol
        .split_once('.')
        .and_then(|(_, minor)| minor.parse::<u32>().ok())
        .unwrap_or_default();
    let mut bridged = Bridged {
        rpc,
        takes: Takes::default(),
        takes_session_id: false,
        minor,
        small_model: (minor >= 12)
            .then(|| {
                found.features.iter().find_map(|s| {
                    s.strip_prefix("one_shot:")
                        .filter(|m| !m.is_empty())
                        .map(str::to_owned)
                })
            })
            .flatten(),
        features: found.features,
    };
    bridged.takes = match bridged.ask(&Request::Takes)? {
        Reply::Takes(t) => t,
        other => return Err(bridged.wrong("takes", &other)),
    };
    bridged.takes_session_id = match bridged.ask(&Request::TakesSessionId)? {
        Reply::TakesSessionId(t) => t,
        other => return Err(bridged.wrong("takes_session_id", &other)),
    };
    Ok(bridged)
}

impl Bridged {
    /// The transport, for a test that records what crosses it.
    pub fn rpc(&self) -> &Rpc {
        &self.rpc
    }

    /// The features its `discover` named.
    pub fn features(&self) -> &[String] {
        &self.features
    }

    /// This runtime as a read-only run may use it ([`Rpc::read_only`]).
    #[must_use]
    pub fn read_only(&self) -> Self {
        Self {
            rpc: self.rpc.read_only(),
            ..self.clone()
        }
    }

    /// Sends `request`, to a child in the folder it is about when the extension has a
    /// manifest ([`Rpc::in_folder`]), and gives its reply, or why there is none in one line.
    pub fn ask(&self, request: &Request) -> Result<Reply, String> {
        let id = self.rpc.id();
        let (method, params) = rpc::split(request)?;
        let placed = folder_of(request).and_then(|folder| self.rpc.in_folder(folder));
        match placed
            .as_ref()
            .unwrap_or(&self.rpc)
            .call(&method, params, rpc::WAIT)
        {
            Ok(result) => rpc::joined(&method, result).map_err(|e| format!("extension {id}: {e}")),
            Err(Failed::Answered { message, data }) => Err(match data {
                Some(Value::String(why)) => format!("extension {id}: {method}: {why}"),
                _ => format!("extension {id}: {method}: {message}"),
            }),
            Err(Failed::Unanswered(why) | Failed::Stopped(why) | Failed::Refused(why)) => Err(why),
        }
    }

    fn wrong(&self, method: &str, reply: &Reply) -> String {
        format!(
            "extension {}: {method} was answered as another method: {reply:?}",
            self.rpc.id()
        )
    }

    /// An optional program the runtime answers, or none when it fails, with
    /// why on the daemon's standard error.
    fn maybe(
        &self,
        request: &Request,
        take: fn(Reply) -> Option<Option<Program>>,
    ) -> Option<Program> {
        let method = rpc::split(request).map(|(m, _)| m).unwrap_or_default();
        match self.ask(request) {
            Ok(reply) => take(reply.clone()).unwrap_or_else(|| {
                eprintln!("{}", self.wrong(&method, &reply));
                None
            }),
            Err(why) => {
                eprintln!("{why}");
                None
            }
        }
    }
}

impl Harness for Bridged {
    fn small_model(&self) -> Option<&str> {
        self.small_model.as_deref()
    }

    fn one_shot(
        &self,
        model: &str,
        prompt: &str,
        _: &dyn harness::Execute,
    ) -> Result<String, harness::Failure> {
        use harness::Failure;
        self.small_model().ok_or(Failure::NotOffered)?;
        let request = Request::OneShot {
            model: model.into(),
            prompt: prompt.into(),
        };
        let (method, params) = rpc::split(&request).map_err(|_| Failure::Invalid)?;
        let (value, _) = self
            .rpc
            .call_bounded(&method, params, std::time::Duration::from_secs(30))
            .map_err(|e| match e {
                Failed::Unanswered(why)
                    if why.contains("no answer within") || why.contains("deadline expired") =>
                {
                    Failure::Timeout
                }
                _ => Failure::Exit,
            })?;
        match rpc::joined(&method, value) {
            Ok(Reply::OneShot(text)) if text.len() <= 32768 => Ok(text),
            _ => Err(Failure::Invalid),
        }
    }

    fn schedule_program(&self, brief: &harness::ScheduleBrief) -> Result<Program, String> {
        if self.minor < 14 {
            return Err(format!(
                "{} speaks harness/1.{} and schedule_program needs harness/1.14",
                self.id(),
                self.minor
            ));
        }
        if !self.features.iter().any(|f| f == "schedule_program") {
            return Err(format!("{} does not advertise schedule_program", self.id()));
        }
        match self.ask(&Request::ScheduleProgram {
            brief: brief.clone(),
        })? {
            Reply::ScheduleProgram(p) => Ok(p),
            other => Err(self.wrong("schedule_program", &other)),
        }
    }

    fn id(&self) -> &'static str {
        self.rpc.id()
    }

    /// The program, or one with no name when the extension gave none, which
    /// no runner starts. The part asks [`Blocking::try_program`] instead,
    /// which says why.
    fn program(&self, brief: &Brief) -> Program {
        self.try_program(brief).unwrap_or_else(|why| {
            eprintln!("{why}");
            Program::default()
        })
    }

    fn signed_in(&self) -> Result<harness::SignIn, String> {
        match self.ask(&Request::SignedIn)? {
            Reply::SignedIn(s) => Ok(s),
            other => Err(self.wrong("signed_in", &other)),
        }
    }

    fn takes(&self) -> Takes {
        self.takes.clone()
    }

    fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
        match self.ask(&Request::Trust {
            folder: folder.into(),
            home: home.into(),
        })? {
            Reply::Trust => Ok(()),
            other => Err(self.wrong("trust", &other)),
        }
    }

    fn trust_program(&self, folder: &Path) -> Option<Program> {
        self.maybe(
            &Request::TrustProgram {
                folder: folder.into(),
            },
            |r| match r {
                Reply::TrustProgram(p) => Some(p),
                _ => None,
            },
        )
    }

    fn takes_session_id(&self) -> bool {
        self.takes_session_id
    }

    fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
        self.maybe(
            &Request::ResumeProgram {
                brief: brief.clone(),
                resume: resume.clone(),
            },
            |r| match r {
                Reply::ResumeProgram(p) => Some(p),
                _ => None,
            },
        )
    }

    fn has_session(&self, folder: &Path, id: &str) -> Result<(), String> {
        match self.ask(&Request::HasSession {
            folder: folder.into(),
            id: id.into(),
        })? {
            Reply::HasSession => Ok(()),
            other => Err(self.wrong("has_session", &other)),
        }
    }

    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        self.maybe(
            &Request::HasSessionProgram {
                folder: folder.into(),
                id: id.into(),
            },
            |r| match r {
                Reply::HasSessionProgram(p) => Some(p),
                _ => None,
            },
        )
    }
}

impl Blocking for Bridged {
    fn try_program(&self, brief: &Brief) -> Result<Program, String> {
        match self.ask(&Request::Program {
            brief: brief.clone(),
        })? {
            Reply::Program(p) if !p.argv.is_empty() => Ok(p),
            Reply::Program(_) => Err(format!(
                "extension {}: program gave a program with no name",
                self.rpc.id()
            )),
            other => Err(self.wrong("program", &other)),
        }
    }
}
