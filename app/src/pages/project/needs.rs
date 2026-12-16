//! What needs the person over every project, the issue each project can start next, and what the
//! page sends for them: an overturn, a start again and the start of one issue's stage.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{App, Context, IntoElement, SharedString, WeakEntity, Window};
use temet_work_view::Command;
use temet_work_view::attention::{Attention, AttentionKind};
use temet_work_view::ids::{DecisionId, IssueId};
use temet_work_view::version::{Guard, Version};

use super::{IssueDetail, Project, keep};
use crate::composites::decisions::decision_row::OverturnChoice;
use crate::composites::decisions::needs_you::NeedsYou;
use crate::composites::decisions::next_work::NextWork;
use crate::composites::decisions::work_row::{OnWork, WorkRowFacts};
use crate::composites::issues::issue_pane::IssueDecision;
use crate::pages::part::{Build, Slot};

/// Why a stage can't start, for a tooltip: the daemon's words, as a sentence.
pub(super) fn barred(why: SharedString) -> SharedString {
    let mut letters = why.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    format!("{}{}", first.unwrap_or_default(), letters.as_str()).into()
}

/// What the person asked for and the daemon has not answered, or refused.
#[derive(Default)]
pub(super) struct Asked {
    /// Each overturn by its decision: none while it is on its way, else why it was refused.
    overturns: HashMap<SharedString, Option<SharedString>>,
    /// The issues whose start is on its way.
    starts: HashSet<SharedString>,
    /// Whether every row that needs the person is drawn.
    all: bool,
}

/// What NeedsYou draws.
#[derive(Clone, PartialEq)]
pub(super) struct NeedsFacts {
    work: Vec<WorkRowFacts>,
    decisions: Vec<IssueDecision>,
    all: bool,
}

impl Project {
    /// Whether the start of the issue `key` is on its way.
    pub(super) fn starting(&self, key: &SharedString) -> bool {
        self.asked.starts.contains(key)
    }

    /// `detail` with what became of the person's overturns of its decisions.
    pub(super) fn with_overturns(&self, mut detail: IssueDetail) -> IssueDetail {
        for d in detail.decisions.iter_mut().flatten() {
            self.mark(d);
        }
        detail
    }

    fn mark(&self, d: &mut IssueDecision) {
        if let Some(refused) = self.asked.overturns.get(&d.id) {
            d.pending = refused.is_none();
            d.error = refused.clone();
        }
    }

    /// Overturns the decision `id` as `choice` says. A refusal shows under the decision with the
    /// draft kept.
    pub fn overturn(&mut self, id: &SharedString, choice: &OverturnChoice, cx: &mut Context<Self>) {
        let (Ok(decision), Ok(option)) = (id.parse(), choice.option.parse()) else {
            return;
        };
        let command = Command::Overturn {
            decision: DecisionId(decision),
            option,
            reason: choice.reason.to_string(),
        };
        let key = id.clone();
        let sent = self.ask(command, cx, move |p, answer, _| {
            match answer {
                Ok(text) => {
                    p.asked.overturns.remove(&key);
                    p.sent(Ok(text));
                }
                Err(why) => {
                    p.asked.overturns.insert(key, Some(why.into()));
                }
            }
            p.dirty = true;
        });
        let refused = (!sent).then(|| "No daemon to send to".into());
        self.asked.overturns.insert(id.clone(), refused);
        self.dirty = true;
    }

    /// Starts `stage` of the issue `key` alone, as it was read at `version`.
    pub fn start_issue(
        &mut self,
        key: &SharedString,
        stage: &str,
        version: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(issue) = IssueId::parse(key) else {
            return;
        };
        let command = Command::StartStage {
            issue,
            stage: stage.to_string(),
            guard: Guard {
                expect: Some(Version::Revision(version)),
                force: false,
            },
        };
        let (done, asked) = (key.clone(), format!("Start {key}"));
        let sent = self.ask(command, cx, move |p, answer, _| {
            p.asked.starts.remove(&done);
            p.sent(answer.map_err(|why| format!("{asked}: {why}")));
            p.dirty = true;
        });
        if sent {
            self.asked.starts.insert(key.clone());
        } else {
            self.sent(Err("Connect to the daemon to start this".into()));
        }
        self.dirty = true;
    }

    fn act_on(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        let found = self.view.all.attention.iter();
        let Some((_, a)) = found.clone().find(|(_, a)| a.issue == key.as_ref()) else {
            return;
        };
        match (a.kind, &a.stage) {
            (AttentionKind::Stopped, _) => {
                if let Some(issue) = IssueId::parse(key) {
                    let asked = format!("Start {issue} again");
                    self.send(Command::Start { issue }, Some(asked), cx);
                }
            }
            (AttentionKind::Next | AttentionKind::Waits, Some(stage)) if a.refusal.is_none() => {
                let (stage, version) = (stage.clone(), a.version);
                self.start_issue(key, &stage, version, cx);
            }
            _ => {
                let project = found
                    .clone()
                    .find(|(_, a)| a.issue == key.as_ref())
                    .map(|(project, _)| project.clone());
                if let Some(project) = project {
                    self.show_issue(&project, key);
                }
            }
        }
    }

    fn row(&self, project: &SharedString, a: &Attention) -> WorkRowFacts {
        let agent = a.agent.as_ref().map_or("Its agent", |a| a.0.as_str());
        let mut words: Vec<SharedString> = Vec::new();
        let action = match a.kind {
            AttentionKind::Stopped => {
                words.push("Stopped by you".into());
                "Start again"
            }
            AttentionKind::Blocked => {
                words.push(format!("{agent} waits for an answer").into());
                "Open"
            }
            AttentionKind::Errored => {
                words.push(format!("{agent} stopped on an error").into());
                "Open"
            }
            AttentionKind::Waits => {
                let why = a.why.clone().unwrap_or_else(|| "waits for you".into());
                words.push(barred(why.into()));
                if a.refusal.is_none() { "Start" } else { "Open" }
            }
            AttentionKind::Next | AttentionKind::Unknown => "Start",
        };
        if let Some(milestone) = &a.milestone {
            words.push(milestone.0.clone().into());
        }
        if action == "Start"
            && let Some(stage) = &a.stage
        {
            words.push(stage.clone().into());
        }
        match a.holds {
            0 => {}
            1 => words.push("1 issue waits for it".into()),
            n => words.push(format!("{n} issues wait for it").into()),
        }
        let key: SharedString = a.issue.clone().into();
        WorkRowFacts {
            project: project.clone(),
            title: a.title.clone().into(),
            words,
            action: action.into(),
            barred: (a.refusal.clone())
                .filter(|_| a.kind == AttentionKind::Next)
                .map(|why| barred(why.into())),
            pending: self.starting(&key),
            key,
        }
    }

    /// Gives NeedsYou and NextWork what the projects on show list, while `shown`.
    pub(super) fn sync_needs(
        &mut self,
        page: &WeakEntity<Project>,
        shown: bool,
        drawing: bool,
        cx: &mut Context<Self>,
    ) {
        let cards = if shown {
            self.placed_cards()
        } else {
            Vec::new()
        };
        let on_show = |project: &str| cards.iter().any(|c| c.id.as_ref() == project);
        let all = &self.view.all;
        let listed: Vec<_> = all.attention.iter().filter(|(p, _)| on_show(p)).collect();
        let rows = |next: bool| -> Vec<WorkRowFacts> {
            let of = listed.iter().filter(|(_, a)| match a.kind {
                AttentionKind::Next => next,
                AttentionKind::Unknown => false,
                _ => !next,
            });
            of.map(|(project, a)| self.row(project, a)).collect()
        };
        let mut decisions: Vec<IssueDecision> = all
            .decisions
            .iter()
            .filter(|d| {
                let key = d.decision.issue.as_ref();
                key.and_then(|key| key.rsplit_once('#'))
                    .is_some_and(|(project, _)| on_show(project))
            })
            .cloned()
            .collect();
        for d in &mut decisions {
            self.mark(d);
        }
        let (work, next) = (rows(false), rows(true));
        if work.is_empty() && decisions.is_empty() {
            self.parts.needs = None;
        } else {
            let facts = NeedsFacts {
                work,
                decisions,
                all: self.asked.all,
            };
            let build = || needs_build(page.clone());
            keep(
                &mut self.parts.needs,
                facts,
                drawing,
                Slot::Cached,
                build,
                cx,
            );
        }
        if next.is_empty() {
            self.parts.next = None;
        } else {
            let build = || next_build(page.clone());
            keep(&mut self.parts.next, next, drawing, Slot::Cached, build, cx);
        }
    }
}

/// What a press on a row and its button do.
fn presses(page: &WeakEntity<Project>) -> (OnWork, OnWork) {
    let on = |act: fn(&mut Project, &WorkRowFacts, &mut Context<Project>)| -> OnWork {
        let page = page.clone();
        Rc::new(move |row, _: &mut Window, cx: &mut App| {
            page.update(cx, |p, cx| {
                act(p, row, cx);
                p.changed(cx);
            })
            .ok();
        })
    };
    (
        on(|p, row, _| p.show_issue(&row.project, &row.key)),
        on(|p, row, cx| p.act_on(&row.key, cx)),
    )
}

fn needs_build(page: WeakEntity<Project>) -> Build<NeedsFacts> {
    Rc::new(move |f: &NeedsFacts, _, _| {
        let (open, act) = presses(&page);
        let (toggles, overturns) = (page.clone(), page.clone());
        NeedsYou::new(f.decisions.clone())
            .work(f.work.clone(), open, act)
            .open(f.all, move |_, cx| {
                toggles
                    .update(cx, |p, cx| {
                        p.asked.all = !p.asked.all;
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_overturn(move |id, choice, _, cx| {
                overturns
                    .update(cx, |p, cx| {
                        p.overturn(id, choice, cx);
                        p.changed(cx);
                    })
                    .ok();
            })
            .into_any_element()
    })
}

fn next_build(page: WeakEntity<Project>) -> Build<Vec<WorkRowFacts>> {
    Rc::new(move |rows: &Vec<WorkRowFacts>, _, _| {
        let (open, start) = presses(&page);
        NextWork::new(rows.clone(), open, start).into_any_element()
    })
}
