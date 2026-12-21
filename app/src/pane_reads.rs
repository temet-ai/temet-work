//! Reads held for the issue open in one window.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use temet_work_view::Command;
use temet_work_view::ids::IssueId;
use temet_work_view::pane::{FilesRead, IssueRead, Label, PullChecks, TimelineRead};

use crate::activity::told;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReadKind {
    Issue,
    Ci,
    Files,
    Activity,
}

impl ReadKind {
    pub const ALL: [Self; 4] = [Self::Issue, Self::Ci, Self::Files, Self::Activity];
    pub fn name(self) -> &'static str {
        match self {
            Self::Issue => "Description",
            Self::Ci => "Pull request",
            Self::Files => "Changed files",
            Self::Activity => "Activity",
        }
    }
    pub fn command(self, issue: IssueId, before: Option<String>) -> Command {
        match self {
            Self::Issue => Command::Issue { issue, json: true },
            Self::Ci => Command::Ci { issue, json: true },
            Self::Files => Command::Change {
                issue,
                json: true,
                project: None,
                by_commit: false,
                hide: Vec::new(),
            },
            Self::Activity => Command::Timeline {
                issue,
                json: true,
                before,
                after: None,
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadState {
    pub pending: bool,
    pub error: Option<String>,
    pub value: Option<serde_json::Value>,
    asked_ms: Option<u64>,
    version: Option<u64>,
}

impl ReadState {
    pub fn data<T: DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.value.clone()?).ok()
    }
    fn begin(&mut self, now: u64, version: Option<u64>, retry: bool) -> bool {
        if self.pending || (!retry && self.error.is_some()) {
            return false;
        }
        if !retry
            && self
                .asked_ms
                .is_some_and(|at| self.version == version || now.saturating_sub(at) < 10_000)
        {
            return false;
        }
        self.pending = true;
        self.error = None;
        self.asked_ms = Some(now);
        self.version = version;
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneReads {
    pub id: Option<IssueId>,
    pub since_ms: u64,
    pub reads: BTreeMap<ReadKind, ReadState>,
    pub picker_open: bool,
    pub labels: Vec<Label>,
    pub(crate) label_base: Vec<String>,
    pub(crate) label_version: Option<temet_work_view::version::Version>,
    pub(crate) label_write: Option<Command>,
    pub picker_error: Option<String>,
    pub picker_pending: bool,
    pub write_pending: bool,
    pub expanded: Option<(String, String)>,
}

impl PaneReads {
    pub fn open(&mut self, id: IssueId, now: u64) {
        if self.id.as_ref() == Some(&id) {
            return;
        }
        *self = Self {
            id: Some(id),
            since_ms: now,
            ..Self::default()
        };
    }
    pub fn ask(
        &mut self,
        kind: ReadKind,
        now: u64,
        version: Option<u64>,
        retry: bool,
        before: Option<String>,
    ) -> Option<Command> {
        let id = self.id.clone()?;
        self.reads
            .entry(kind)
            .or_default()
            .begin(now, version, retry)
            .then(|| kind.command(id, before))
    }
    /// Keeps `answer` to the read of `kind`, after what is held when `append`. Gives the read of
    /// the page before it when the answer is an Activity page that shows nothing and has one.
    pub fn answered(
        &mut self,
        kind: ReadKind,
        answer: Result<String, String>,
        append: bool,
    ) -> Option<Command> {
        let state = self.reads.entry(kind).or_default();
        state.pending = false;
        let data = answer.and_then(|text| {
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let valid = match kind {
                ReadKind::Issue => serde_json::from_value::<IssueRead>(value.clone()).map(|_| ()),
                ReadKind::Ci => {
                    serde_json::from_value::<Vec<PullChecks>>(value.clone()).map(|_| ())
                }
                ReadKind::Files => serde_json::from_value::<FilesRead>(value.clone()).map(|_| ()),
                ReadKind::Activity => {
                    serde_json::from_value::<TimelineRead>(value.clone()).map(|_| ())
                }
            };
            valid.map_err(|e| e.to_string())?;
            Ok(value)
        });
        let before = match &data {
            Ok(value) if kind == ReadKind::Activity => {
                serde_json::from_value::<TimelineRead>(value.clone())
                    .ok()
                    .filter(|page| {
                        page.earlier > 0 && !page.entries.iter().any(|e| told(e).is_some())
                    })
                    .and_then(|page| page.before)
            }
            _ => None,
        };
        match data {
            Err(why) => state.error = Some(why),
            Ok(mut value) => {
                if append
                    && let Some(mut old) = state.data::<TimelineRead>()
                    && let Ok(next) = serde_json::from_value::<TimelineRead>(value.clone())
                {
                    old.entries.extend(next.entries);
                    old.earlier = next.earlier;
                    old.before = next.before;
                    value = serde_json::to_value(old).expect("activity data");
                }
                state.value = Some(value);
                state.error = None;
            }
        }
        let (now, version) = (state.asked_ms.unwrap_or_default(), state.version);
        before.and_then(|before| self.ask(kind, now, version, true, Some(before)))
    }
    pub fn data<T: DeserializeOwned>(&self, kind: ReadKind) -> Option<T> {
        self.reads.get(&kind)?.data()
    }
}
