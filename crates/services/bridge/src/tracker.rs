//! A tracker from outside the repository, answering `tracker::wire` over JSON-RPC lines
//! ([`crate::rpc`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use tracker::wire::{self, Reply, Request};
use tracker::{Call, Comment, Draft, TrackedIssue, TrackedMilestone, Tracker, TrackerError};

use crate::launch::Launch;
use crate::rpc::{self, Failed, Rpc};
use crate::secret::Secret;
pub use crate::secret::resolve;

/// The addresses the program gave for one project: of its issues, and the
/// template of one issue's.
type Addresses = (Option<String>, Option<String>);

/// A bridged tracker. Cloning shares its program and the addresses it gave.
#[derive(Clone)]
pub struct Bridged {
    rpc: Rpc,
    addresses: Arc<Mutex<BTreeMap<String, Addresses>>>,
    /// The minor version of the contract the program says it speaks: the
    /// bridge calls no method added after it (`docs/extensions.md`).
    minor: u32,
}

/// Starts the tracker extension `id` as `command` and asks it what it is: an
/// extension of another family or another major version is refused, naming
/// both. `secret` says where its one token is, for a program with no manifest.
pub fn start(
    id: &str,
    launch: impl Into<Launch>,
    secret: Option<String>,
) -> Result<Bridged, String> {
    let mut launch = launch.into();
    launch.secrets.extend(secret.map(|reference| Secret {
        name: None,
        alone: true,
        reference,
    }));
    let rpc = Rpc::new(id, wire::FAMILY, wire::MAJOR, wire::MINOR, launch);
    let minor = rpc
        .discover()?
        .protocol
        .rsplit_once('.')
        .and_then(|(_, m)| m.parse().ok())
        .unwrap_or(0);
    Ok(Bridged {
        rpc,
        addresses: Arc::default(),
        minor,
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Bridged {
    /// The transport, for a test that records what crosses it.
    pub fn rpc(&self) -> &Rpc {
        &self.rpc
    }

    /// This tracker as a read-only run may use it ([`Rpc::read_only`]).
    #[must_use]
    pub fn read_only(&self) -> Self {
        Self {
            rpc: self.rpc.read_only(),
            ..self.clone()
        }
    }

    /// Sends `request` and gives its reply, or why there is none.
    pub fn ask(&self, request: &Request) -> Result<Reply, TrackerError> {
        let id = self.rpc.id();
        let (method, params) =
            rpc::split(request).map_err(|e| TrackerError::Other(format!("extension {id}: {e}")))?;
        match self.rpc.call(&method, params, rpc::WAIT) {
            Ok(result) => rpc::joined(&method, result)
                .map_err(|e| TrackerError::Other(format!("extension {id}: {e}"))),
            Err(Failed::Answered { message, data }) => Err(data
                .and_then(|d| serde_json::from_value::<TrackerError>(d).ok())
                .unwrap_or_else(|| {
                    TrackerError::Other(format!("extension {id}: {method}: {message}"))
                })),
            Err(Failed::Refused(why)) => Err(TrackerError::Denied(why)),
            Err(Failed::Unanswered(why) | Failed::Stopped(why)) => Err(TrackerError::Other(why)),
        }
    }

    /// The reply to `request`, as `take` picks it out, or an error naming the
    /// method when the program answered another.
    fn ask_for<T>(
        &self,
        request: &Request,
        take: fn(Reply) -> Option<T>,
    ) -> Result<T, TrackerError> {
        let reply = self.ask(request)?;
        take(reply.clone()).ok_or_else(|| {
            let method = rpc::split(request).map(|(m, _)| m).unwrap_or_default();
            TrackerError::Other(format!(
                "extension {}: {method} was answered as another method: {reply:?}",
                self.rpc.id()
            ))
        })
    }

    fn keeps_comments(&self, method: &str) -> Result<(), TrackerError> {
        if self.minor < 12 {
            return Err(TrackerError::NotOffered(method.into()));
        }
        Ok(())
    }

    /// Asks for `project`'s addresses once, and keeps them, so the loop reads
    /// them without calling the program. A failed ask is tried at the next
    /// read.
    fn remember(&self, project: &str) {
        if lock(&self.addresses).contains_key(project) {
            return;
        }
        let address = self.ask_for(
            &Request::Address {
                project: project.into(),
            },
            |r| match r {
                Reply::Address(a) => Some(a),
                _ => None,
            },
        );
        let issue_address = self.ask_for(
            &Request::IssueAddress {
                project: project.into(),
            },
            |r| match r {
                Reply::IssueAddress(a) => Some(a),
                _ => None,
            },
        );
        if let (Ok(a), Ok(i)) = (address, issue_address) {
            lock(&self.addresses).insert(project.to_string(), (a, i));
        }
    }
}

impl Tracker for Bridged {
    fn plan_issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, tracker::Document> {
        Box::pin(async move {
            if self.minor < 10 {
                return Err(TrackerError::NotOffered("plan publication".into()));
            }
            self.issue(project, key)
                .await?
                .map(tracker::Document::from)
                .ok_or_else(|| TrackerError::NotFound(key.into()))
        })
    }
    fn add_labels<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        labels: &'a [String],
    ) -> Call<'a, ()> {
        Box::pin(async move {
            if self.minor < 10 {
                return Err(TrackerError::NotOffered("add_labels".into()));
            }
            self.ask_for(
                &Request::AddLabels {
                    project: project.into(),
                    key: key.into(),
                    labels: labels.to_owned(),
                },
                |r| match r {
                    Reply::AddLabels => Some(()),
                    _ => None,
                },
            )
        })
    }
    fn unblock<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            if self.minor < 10 {
                return Err(TrackerError::NotOffered("unblock".into()));
            }
            self.ask_for(
                &Request::Unblock {
                    project: project.into(),
                    key: key.into(),
                    on: on.to_owned(),
                },
                |r| match r {
                    Reply::Unblock => Some(()),
                    _ => None,
                },
            )
        })
    }
    fn plan_block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, bool> {
        Box::pin(async move {
            if self.minor < 10 {
                return Err(TrackerError::NotOffered("plan_block".into()));
            }
            self.ask_for(
                &Request::PlanBlock {
                    project: project.into(),
                    key: key.into(),
                    on: on.to_owned(),
                },
                |r| match r {
                    Reply::PlanBlock(created) => Some(created),
                    _ => None,
                },
            )
        })
    }
    fn edit_lines<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        _document: &'a tracker::Document,
        edit: &'a tracker::LineEdit,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            if self.minor < 10 {
                return Err(TrackerError::NotOffered("edit_lines".into()));
            }
            if self.minor < 11 && !edit.reject_existing.is_empty() {
                return Err(TrackerError::NotOffered("edit_lines precondition".into()));
            }
            self.ask_for(
                &Request::EditLines {
                    project: project.into(),
                    key: key.into(),
                    edit: edit.to_owned(),
                },
                |r| match r {
                    Reply::EditLines => Some(()),
                    _ => None,
                },
            )
        })
    }

    fn id(&self) -> &'static str {
        self.rpc.id()
    }

    fn issues<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedIssue>> {
        Box::pin(async move {
            self.remember(project);
            self.ask_for(
                &Request::Issues {
                    project: project.into(),
                },
                |r| match r {
                    Reply::Issues(i) => Some(i),
                    _ => None,
                },
            )
        })
    }

    fn milestones<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedMilestone>> {
        Box::pin(async move {
            self.remember(project);
            self.ask_for(
                &Request::Milestones {
                    project: project.into(),
                },
                |r| match r {
                    Reply::Milestones(m) => Some(m),
                    _ => None,
                },
            )
        })
    }

    /// As the program gave it at the project's first read; none before.
    fn address(&self, project: &str) -> Option<String> {
        lock(&self.addresses).get(project)?.0.clone()
    }

    /// As the program gave it at the project's first read; none before.
    fn issue_address(&self, project: &str) -> Option<String> {
        lock(&self.addresses).get(project)?.1.clone()
    }

    fn closed<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, bool> {
        Box::pin(async move {
            self.ask_for(
                &Request::Closed {
                    project: project.into(),
                    key: key.into(),
                },
                |r| match r {
                    Reply::Closed(c) => Some(c),
                    _ => None,
                },
            )
        })
    }

    /// Asked only of a program that speaks tracker 1.1 or later.
    fn issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Option<TrackedIssue>> {
        Box::pin(async move {
            if self.minor < 1 {
                return Err(TrackerError::Other(format!(
                    "extension {} speaks {}/{}.{}, which reads no single issue; {}/{}.1 added it",
                    self.rpc.id(),
                    wire::FAMILY,
                    wire::MAJOR,
                    self.minor,
                    wire::FAMILY,
                    wire::MAJOR
                )));
            }
            self.ask_for(
                &Request::Issue {
                    project: project.into(),
                    key: key.into(),
                },
                |r| match r {
                    Reply::Issue(i) => Some(i),
                    _ => None,
                },
            )
        })
    }

    fn comment<'a>(&'a self, project: &'a str, key: &'a str, text: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.ask_for(
                &Request::Comment {
                    project: project.into(),
                    key: key.into(),
                    text: text.into(),
                },
                |r| matches!(r, Reply::Comment).then_some(()),
            )
        })
    }

    /// Asked only of a program that speaks tracker 1.12 or later, as are the next two.
    fn post_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        Box::pin(async move {
            self.keeps_comments("post_comment")?;
            self.ask_for(
                &Request::PostComment {
                    project: project.into(),
                    key: key.into(),
                    text: text.into(),
                },
                |r| match r {
                    Reply::PostComment(id) => Some(id),
                    _ => None,
                },
            )
        })
    }

    fn find_comments<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        Box::pin(async move {
            self.keeps_comments("find_comments")?;
            self.ask_for(
                &Request::FindComments {
                    project: project.into(),
                    key: key.into(),
                    marker: marker.into(),
                    id: id.map(String::from),
                },
                |r| match r {
                    Reply::FindComments(found) => Some(found),
                    _ => None,
                },
            )
        })
    }

    fn edit_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            self.keeps_comments("edit_comment")?;
            self.ask_for(
                &Request::EditComment {
                    project: project.into(),
                    key: key.into(),
                    id: id.into(),
                    text: text.into(),
                },
                |r| matches!(r, Reply::EditComment).then_some(()),
            )
        })
    }

    fn close<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.ask_for(
                &Request::Close {
                    project: project.into(),
                    key: key.into(),
                },
                |r| matches!(r, Reply::Close).then_some(()),
            )
        })
    }

    fn reopen<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.ask_for(
                &Request::Reopen {
                    project: project.into(),
                    key: key.into(),
                },
                |r| matches!(r, Reply::Reopen).then_some(()),
            )
        })
    }

    fn retitle<'a>(&'a self, project: &'a str, key: &'a str, title: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.ask_for(
                &Request::Retitle {
                    project: project.into(),
                    key: key.into(),
                    title: title.into(),
                },
                |r| matches!(r, Reply::Retitle).then_some(()),
            )
        })
    }

    /// A program that speaks tracker 1.2 or later links issues.
    fn links(&self) -> bool {
        self.minor >= 2
    }

    /// Asked only of a program that speaks tracker 1.2 or later.
    fn block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            if self.minor < 2 {
                return Err(TrackerError::Other(format!(
                    "extension {} speaks {}/{}.{}, which cannot link an issue as blocked by \
                     another; {}/{}.2 added it",
                    self.rpc.id(),
                    wire::FAMILY,
                    wire::MAJOR,
                    self.minor,
                    wire::FAMILY,
                    wire::MAJOR
                )));
            }
            self.ask_for(
                &Request::Block {
                    project: project.into(),
                    key: key.into(),
                    on: on.into(),
                },
                |r| matches!(r, Reply::Block).then_some(()),
            )
        })
    }

    fn create<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
    ) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            self.ask_for(
                &Request::Create {
                    project: project.into(),
                    title: title.into(),
                    body: body.into(),
                    milestone: milestone.map(String::from),
                },
                |r| match r {
                    Reply::Create(i) => Some(i),
                    _ => None,
                },
            )
        })
    }

    /// Asked only of a program that speaks tracker 1.13 or later. An earlier one can still file
    /// an issue with neither labels nor a milestone.
    fn open<'a>(&'a self, project: &'a str, draft: &'a Draft) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            if self.minor < 13 {
                if draft.labels.is_empty() && draft.milestone.is_none() {
                    return self.create(project, &draft.title, &draft.body, None).await;
                }
                return Err(TrackerError::NotOffered(format!(
                    "labels or a milestone on a new issue, which extension {} lacks at \
                     {}/{}.{} and {}/{}.13 added,",
                    self.rpc.id(),
                    wire::FAMILY,
                    wire::MAJOR,
                    self.minor,
                    wire::FAMILY,
                    wire::MAJOR
                )));
            }
            self.ask_for(
                &Request::Open {
                    project: project.into(),
                    draft: draft.clone(),
                },
                |r| match r {
                    Reply::Open(i) => Some(i),
                    _ => None,
                },
            )
        })
    }

    fn blocks(&self) -> bool {
        true
    }
}
