//! The Project page's milestone list: what it keeps at the daemon (order, folds, hidden statuses),
//! what it reads (the stored records and the repository's state), the moves it asks for, and the
//! plan of which cards and rows it draws.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use gpui::{Context, EntityId, SharedString};
use serde_json::Value;
use temet_work_view::ids::ProjectId;
use temet_work_view::records::Record;
use temet_work_view::write::{Progress, Write};
use temet_work_view::{Command, Reply};

use super::{Milestone, PreviewFacts, Project, RunFacts};
use crate::components::lists::issue_line::Moving;
use crate::components::lists::work_line::WorkFacts;
use crate::components::motion::clock;
use crate::composites::issues::issue_table::IssueSummary;
use crate::composites::milestones::filter_bar::FilterFacts;
use crate::list_state::{
    self, IssueStatus, MILESTONES, ORDER, VIEW, hidden_body, matches, moved_before, number_of,
    order_apply, order_body, record_id,
};
use crate::repo_state::RepoFacts;
use temet_work_view::milestone_run::RunState;

/// How long the list waits before it asks for a write again, in seconds.
pub const ASK_EVERY: u64 = 5;
/// How many times it asks again.
pub const ASK_TIMES: u32 = 12;

/// A move of an issue to another milestone that the view does not show yet.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MoveState {
    id: String,
    version: temet_work_view::version::Version,
    pub target: SharedString,
    pub state: Moving,
    repeats: u32,
    finished: bool,
}

/// What the list holds between frames.
#[derive(Default)]
pub(super) struct ListState {
    pub query: String,
    pub kept: list_state::Kept,
    pub repo: RepoFacts,
    /// The project the records and repository were read for.
    pub read_for: Option<SharedString>,
    pub panel_open: bool,
    pub moves: HashMap<SharedString, MoveState>,
}

/// The rows a card shows, in its place in the reach window.
#[derive(Default)]
pub(super) struct Reach {
    pub top: Cell<f32>,
    pub built: RefCell<Range<usize>>,
    pub me: Cell<Option<EntityId>>,
}

/// One card of the list, as its panel holds it: figures and the keys of what it lists.
#[derive(Clone, Debug, PartialEq)]
pub struct ListCard {
    pub name: SharedString,
    pub id: String,
    pub words: SharedString,
    pub folded: bool,
    pub empty: Option<SharedString>,
    pub lines: Vec<SharedString>,
    pub rows: Vec<SharedString>,
    /// The run button's state and tooltip; none for the issues that name no milestone.
    pub run: Option<RunFacts>,
    /// The stop the run menu points at, drawn on the head while the menu is open.
    pub preview: Option<PreviewFacts>,
}

/// Which cards and rows the list draws.
pub(super) struct Plan {
    pub cards: Vec<(Milestone, ListCard)>,
    pub rows: Vec<IssueSummary>,
    pub lines: Vec<WorkFacts>,
    pub filter: FilterFacts,
}

fn words(work: usize, waiting: usize, open: usize) -> String {
    let mut parts = Vec::new();
    if work > 0 {
        parts.push(format!("{work} at work"));
    }
    if waiting > 0 {
        parts.push(format!("{waiting} waiting"));
    }
    if parts.is_empty() {
        format!("{open} open")
    } else {
        parts.join(" \u{b7} ")
    }
}

impl Project {
    /// The project's id as the daemon's commands name it, when the window asks the daemon for the
    /// list's records: a project named `OWNER/NAME` with a daemon to ask.
    fn list_project(&self) -> Option<ProjectId> {
        let id = self.view.project.as_ref();
        (!self.blank && self.sender.is_some() && id.contains('/')).then(|| ProjectId::new(id))
    }

    pub(super) fn milestone_id(&self, name: &str) -> String {
        if name == "No milestone" {
            return "none".into();
        }
        record_id(name, self.list.repo.number_of(name))
    }

    /// Sends `command` and hands the answer to `done`, unless another run answers by then; false
    /// when there is no daemon to ask.
    pub(super) fn ask(
        &mut self,
        command: Command,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<String, String>, &mut Context<Self>) + 'static,
    ) -> bool {
        let Some(sender) = self.sender.clone() else {
            return false;
        };
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                done(page, answer, cx);
                page.apply(cx);
            })
            .ok();
        })
        .detach();
        true
    }

    /// Reads the list again when it next shows a project, and asks for no move again.
    pub(super) fn forget_list(&mut self) {
        self.list.read_for = None;
        self.list.moves.clear();
    }

    /// Reads what the list shows when it first shows a project: its order and view records and
    /// its repository's state. A page across every project reads nothing.
    pub(super) fn read_list(&mut self, cx: &mut Context<Self>) {
        let project = self.list_project();
        let repo = self
            .issue_repo()
            .map(str::to_owned)
            .or_else(|| project.as_ref().map(|p| p.0.clone()));
        if self.sender.is_none() || self.blank || !self.on_project() || repo.is_none() {
            return;
        }
        if self.list.read_for.as_ref() == Some(&self.view.project) {
            return;
        }
        self.list.read_for = Some(self.view.project.clone());
        self.list.kept = list_state::Kept::default();
        self.list.repo = RepoFacts::default();
        self.list.moves.clear();
        if let Some(project) = project {
            for kind in [ORDER, VIEW] {
                self.read_records(&project, kind, cx);
            }
        }
        let shown = self.view.project.clone();
        self.ask(
            Command::Repo {
                repo: repo.unwrap_or_default(),
            },
            cx,
            move |page, answer, _| {
                if page.view.project != shown {
                    return;
                }
                if let Some(facts) = answer.ok().and_then(|text| RepoFacts::parse(&text)) {
                    page.list.repo = facts;
                }
            },
        );
    }

    fn read_records(&mut self, project: &ProjectId, kind: &str, cx: &mut Context<Self>) {
        let shown = self.view.project.clone();
        self.ask(
            Command::Records {
                project: project.clone(),
                kind: kind.to_string(),
                prefix: None,
                after: None,
            },
            cx,
            move |page, answer, _| {
                if page.view.project == shown
                    && let Some(text) = answer.ok()
                {
                    page.take_records(&text);
                }
            },
        );
    }

    fn take_records(&mut self, text: &str) {
        if let Ok(Reply::Records { records, .. }) = serde_json::from_str(text) {
            for record in &records {
                self.list.kept.apply(record);
            }
        }
    }

    /// Takes records another window set or removed, for the project the page shows.
    pub fn records_news(&mut self, records: &[Record], cx: &mut Context<Self>) {
        let mut changed = false;
        for record in records.iter().filter(|r| r.project.0 == *self.view.project) {
            self.list.kept.apply(record);
            changed = true;
        }
        if changed {
            self.apply(cx);
        }
    }

    /// Sets (or removes, for `None`) a record the list keeps: it shows at once, and a refusal puts
    /// it back and says why.
    fn keep_record(&mut self, kind: &str, key: &str, body: Option<Value>, cx: &mut Context<Self>) {
        let Some(project) = self.list_project() else {
            self.list.kept.show(kind, key, body);
            return;
        };
        let command = match &body {
            Some(body) => self.list.kept.set(&project, kind, key, body.clone()),
            None => self.list.kept.remove(&project, kind, key),
        };
        let before = self.list.kept.body(kind, key).cloned();
        self.list.kept.show(kind, key, body);
        let (kind, key) = (kind.to_string(), key.to_string());
        let shown = self.view.project.clone();
        self.ask(command, cx, move |page, answer, cx| {
            if page.view.project != shown {
                return;
            }
            match answer {
                Ok(text) => page.take_records(&text),
                Err(why) => {
                    page.list.kept.show(&kind, &key, before);
                    page.sent(Err(why));
                    if let Some(project) = page.list_project() {
                        page.read_records(&project, &kind, cx);
                    }
                }
            }
        });
    }

    /// Sets what the search field holds.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.list.query != query {
            self.list.query = query.to_string();
            self.apply(cx);
        }
    }

    pub fn set_status_panel(&mut self, open: bool, cx: &mut Context<Self>) {
        self.list.panel_open = open;
        self.apply(cx);
    }

    fn hide_statuses(
        &mut self,
        hidden: std::collections::BTreeSet<IssueStatus>,
        cx: &mut Context<Self>,
    ) {
        self.keep_record(VIEW, list_state::HIDDEN, Some(hidden_body(&hidden)), cx);
        self.apply(cx);
    }

    /// Shows or hides the issues of `status`.
    pub fn toggle_status(&mut self, status: IssueStatus, cx: &mut Context<Self>) {
        let mut hidden = self.list.kept.hidden();
        if !hidden.remove(&status) {
            hidden.insert(status);
        }
        self.hide_statuses(hidden, cx);
    }

    /// Keeps only `status`, or shows every status when it is the only one shown.
    pub fn only_status(&mut self, status: IssueStatus, cx: &mut Context<Self>) {
        let hidden = self.list.kept.hidden();
        let alone = IssueStatus::ALL
            .iter()
            .all(|s| *s == status || hidden.contains(s))
            && !hidden.contains(&status);
        let hidden = if alone {
            Default::default()
        } else {
            IssueStatus::ALL
                .into_iter()
                .filter(|s| *s != status)
                .collect()
        };
        self.hide_statuses(hidden, cx);
    }

    pub fn show_all_statuses(&mut self, cx: &mut Context<Self>) {
        self.hide_statuses(Default::default(), cx);
    }

    /// Folds or opens the card of the milestone `name`.
    pub fn toggle_fold(&mut self, name: &str, cx: &mut Context<Self>) {
        let id = self.milestone_id(name);
        self.set_fold(&id, !self.list.kept.folded(&id), cx);
        self.apply(cx);
    }

    fn set_fold(&mut self, id: &str, fold: bool, cx: &mut Context<Self>) {
        let key = format!("folded/{id}");
        let kept = self.list.kept.body(VIEW, &key).is_some();
        if fold {
            self.keep_record(VIEW, &key, Some(Value::Bool(true)), cx);
        } else if kept {
            self.keep_record(VIEW, &key, None, cx);
        }
    }

    /// Folds every card, or opens every card when all are folded.
    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .view
            .milestones
            .iter()
            .map(|m| self.milestone_id(&m.name))
            .collect();
        let fold = !ids.iter().all(|id| self.list.kept.folded(id));
        for id in ids {
            if self.list.kept.folded(&id) != fold {
                self.set_fold(&id, fold, cx);
            }
        }
        self.apply(cx);
    }

    /// The milestones in the stored order.
    fn ordered(&self) -> Vec<Milestone> {
        order_apply(
            &self.view.milestones,
            |m| self.milestone_id(&m.name),
            &self.list.kept.milestone_order(),
        )
    }

    /// The numbers of a milestone's issues in the stored order.
    fn issue_numbers(&self, milestone: &Milestone) -> Vec<String> {
        let id = self.milestone_id(&milestone.name);
        order_apply(
            &milestone.issues,
            |i| number_of(&i.key).map(|n| n.to_string()).unwrap_or_default(),
            &self.list.kept.issue_order(&id),
        )
        .iter()
        .filter_map(|i| number_of(&i.key).map(|n| n.to_string()))
        .collect()
    }

    /// Puts the milestone `moved` before `target`, or after it when `lower`.
    pub fn drop_milestone(
        &mut self,
        moved: &SharedString,
        target: &SharedString,
        lower: bool,
        cx: &mut Context<Self>,
    ) {
        if moved == target {
            return;
        }
        let ids: Vec<String> = self
            .ordered()
            .iter()
            .map(|m| self.milestone_id(&m.name))
            .collect();
        let target_id = self.milestone_id(target);
        let before = if lower {
            ids.iter()
                .position(|i| *i == target_id)
                .and_then(|at| ids.get(at + 1).cloned())
        } else {
            Some(target_id)
        };
        let new = moved_before(&ids, &self.milestone_id(moved), before.as_deref());
        if new != ids {
            self.keep_record(ORDER, MILESTONES, Some(order_body(&new)), cx);
            self.apply(cx);
        }
    }

    /// Puts the issue `key` in the milestone `to`, before the row `before` or last, in the
    /// milestone it is in or another.
    pub fn drop_issue(
        &mut self,
        key: &SharedString,
        to: &SharedString,
        before: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(number) = number_of(key) else {
            return;
        };
        let Some(from) = self
            .view
            .milestones
            .iter()
            .find(|m| m.issues.iter().any(|i| &i.key == key))
            .cloned()
        else {
            return;
        };
        let Some(target) = self.view.milestones.iter().find(|m| &m.name == to).cloned() else {
            return;
        };
        let across = from.name != target.name;
        let target_number = if target.name == "No milestone" {
            None
        } else {
            self.list.repo.number_of(&target.name)
        };
        if across && self.list_project().is_none() {
            self.sent(Err(
                "this project's issues cannot be moved from here: the window has no repository to ask"
                    .into(),
            ));
            return;
        }
        if across && target.name != "No milestone" && target_number.is_none() {
            self.sent(Err(format!(
                "{} has no number the daemon gave: the issue stays in {}",
                target.name, from.name
            )));
            return;
        }
        let number = number.to_string();
        let mut dst = self.issue_numbers(&target);
        dst.retain(|n| *n != number);
        let at = before
            .and_then(|b| number_of(b))
            .and_then(|b| dst.iter().position(|n| *n == b.to_string()))
            .unwrap_or(dst.len());
        dst.insert(at, number.clone());
        let dst_id = self.milestone_id(&target.name);
        self.keep_record(
            ORDER,
            &format!("issues/{dst_id}"),
            Some(order_body(&dst)),
            cx,
        );
        if across {
            let mut src = self.issue_numbers(&from);
            src.retain(|n| *n != number);
            let src_id = self.milestone_id(&from.name);
            self.keep_record(
                ORDER,
                &format!("issues/{src_id}"),
                Some(order_body(&src)),
                cx,
            );
            self.start_move(
                key,
                number.parse().unwrap_or(0),
                target_number,
                &target.name,
                cx,
            );
        }
        self.apply(cx);
    }

    fn start_move(
        &mut self,
        key: &SharedString,
        issue: u64,
        milestone: Option<u64>,
        target: &SharedString,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.list_project() else {
            return;
        };
        let Some(version) = self.list.repo.versions.get(&issue).cloned() else {
            self.sent(Err(
                "the repository has not returned this issue's version".into()
            ));
            return;
        };
        use std::sync::atomic::{AtomicU64, Ordering};
        static MOVE_ID: AtomicU64 = AtomicU64::new(0);
        let id = format!(
            "move-{}-{}-{}-{issue}",
            std::process::id(),
            clock::epoch_ms(cx),
            MOVE_ID.fetch_add(1, Ordering::Relaxed)
        );
        self.list.moves.insert(
            key.clone(),
            MoveState {
                id: id.clone(),
                version,
                target: target.clone(),
                state: Moving::Pending,
                repeats: 0,
                finished: false,
            },
        );
        self.ask_move(key.clone(), project.0, issue, milestone, cx);
    }

    pub(super) fn move_progress(&mut self, id: &str, result: &Result<(), String>) -> bool {
        let Some(moving) = self.list.moves.values_mut().find(|moving| moving.id == id) else {
            return false;
        };
        moving.finished = true;
        if let Err(why) = result {
            moving.state = Moving::Failed(why.clone().into());
        }
        true
    }

    fn ask_move(
        &mut self,
        key: SharedString,
        repo: String,
        issue: u64,
        milestone: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let Some(moving) = self
            .list
            .moves
            .get(&key)
            .filter(|m| m.state == Moving::Pending && !m.finished)
        else {
            return;
        };
        let command = Command::Write {
            guard: temet_work_view::version::Guard {
                expect: Some(moving.version.clone()),
                force: false,
            },
            repo: repo.clone(),
            id: moving.id.clone(),
            write: Write::Move { issue, milestone },
        };
        self.ask(command, cx, move |page, answer, cx| {
            let Some(state) = page.list.moves.get_mut(&key) else {
                return;
            };
            let failed = match answer {
                Err(why) => Some(why),
                Ok(text) => match serde_json::from_str::<Reply>(&text) {
                    Ok(Reply::Write {
                        progress: Progress::Failed { why, .. },
                        ..
                    }) => Some(why),
                    Ok(Reply::Write {
                        progress: Progress::Done { .. },
                        ..
                    }) => {
                        state.finished = true;
                        return;
                    }
                    _ => None,
                },
            };
            if let Some(why) = failed {
                state.state = Moving::Failed(why.into());
                return;
            }
            if state.repeats >= ASK_TIMES {
                page.list.moves.remove(&key);
                return;
            }
            state.repeats += 1;
            cx.spawn(async move |page, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(ASK_EVERY))
                    .await;
                page.update(cx, |page, cx| {
                    page.ask_move(key, repo, issue, milestone, cx);
                })
                .ok();
            })
            .detach();
        });
    }

    /// Forgets the moves the view shows done.
    pub(super) fn clear_moves(&mut self) {
        let view = &self.view;
        self.list.moves.retain(|key, mv| {
            view.milestones
                .iter()
                .find(|m| m.issues.iter().any(|i| &i.key == key))
                .is_some_and(|m| m.name != mv.target)
        });
    }

    /// Which cards and rows the list draws, from the view, the stored records and the filter.
    /// Opens the first issue the search found, as a press on its row does.
    pub fn open_first_match(&mut self, cx: &mut Context<Self>) {
        if self.list.query.trim().is_empty() {
            return;
        }
        let found = self.plan(clock::epoch_ms(cx)).rows.into_iter().next();
        if let Some(issue) = found {
            self.select(&issue.key);
            self.changed(cx);
        }
    }

    pub(super) fn plan(&self, now_ms: u64) -> Plan {
        let hidden = self.list.kept.hidden();
        let query = self.list.query.as_str();
        let filtering =
            !query.trim().is_empty() || (self.list.kept.filters() && !hidden.is_empty());
        let mut counts: Vec<(IssueStatus, usize)> =
            IssueStatus::ALL.iter().map(|s| (*s, 0)).collect();
        let mut total = 0;
        let mut shown_total = 0;
        let mut cards = Vec::new();
        let mut rows = Vec::new();
        let mut lines = Vec::new();
        for m in crate::view_map::with_creations(self.ordered(), self.creations()) {
            let id = self.milestone_id(&m.name);
            let number = if m.name == "No milestone" {
                None
            } else {
                self.list.repo.number_of(&m.name)
            };
            let ordered = order_apply(
                &m.issues,
                |i| number_of(&i.key).map(|n| n.to_string()).unwrap_or_default(),
                &self.list.kept.issue_order(&id),
            );
            let done_rows: Vec<IssueSummary> = self.closed_issues(&m, number);
            let total_here = ordered.len() + done_rows.len();
            total += total_here;
            let matching = |i: &&IssueSummary| matches(query, &i.key, &i.title);
            let open: Vec<IssueSummary> = ordered.iter().filter(matching).cloned().collect();
            let done: Vec<IssueSummary> = done_rows.iter().filter(matching).cloned().collect();
            for i in open.iter().chain(&done) {
                if let Some(c) = counts.iter_mut().find(|(s, _)| *s == i.status) {
                    c.1 += 1;
                }
            }
            let shown: Vec<IssueSummary> = open
                .iter()
                .chain(&done)
                .filter(|i| !hidden.contains(&i.status))
                .cloned()
                .collect();
            let folded = self.list.kept.folded(&id);
            let work: Vec<WorkFacts> = m
                .work
                .iter()
                .filter(|w| folded || !shown.iter().any(|i| i.key == w.key))
                .cloned()
                .collect();
            let left_out = total_here > 0 || !query.trim().is_empty();
            if filtering && left_out && shown.is_empty() && work.is_empty() {
                continue;
            }
            shown_total += shown.len();
            let waiting = m
                .issues
                .iter()
                .filter(|i| i.status == IssueStatus::Waits)
                .count();
            let empty = m.issues.is_empty().then(|| {
                SharedString::from(if m.total > 0 && m.done == m.total {
                    format!("all {} done", m.total)
                } else {
                    "no issues yet".to_string()
                })
            });
            let (run, preview) =
                self.run_card(&m, ordered.iter().map(|i| i.stage).collect(), now_ms);
            let untaken = |run: &RunFacts| m.note.is_some() && run.state == RunState::WithGroup;
            let run = run.filter(|run| !untaken(run));
            let card = ListCard {
                name: m.name.clone(),
                id,
                run,
                preview,
                words: {
                    let words = words(m.work.len(), waiting, m.issues.len());
                    let note = m.note.as_ref().and_then(|n| n.split(" \u{b7} ").next());
                    match note {
                        Some(note) => format!("{words} \u{b7} {note}").into(),
                        None => words.into(),
                    }
                },
                folded,
                empty,
                lines: work.iter().map(|w| w.key.clone()).collect(),
                rows: if folded {
                    Vec::new()
                } else {
                    shown.iter().map(|i| i.key.clone()).collect()
                },
            };
            if !folded {
                rows.extend(shown);
            }
            lines.extend(work);
            cards.push((m, card));
        }
        let all_folded = !cards.is_empty() && cards.iter().all(|(_, c)| c.folded);
        Plan {
            filter: FilterFacts {
                query: query.to_string().into(),
                shown: shown_total,
                total,
                hidden,
                counts,
                panel_open: self.list.panel_open,
                all_folded,
            },
            cards,
            rows,
            lines,
        }
    }

    /// Puts the issue `dragged` before the row `target`, or after it when `lower`, in the
    /// milestone `target` is in.
    pub fn drop_on_row(
        &mut self,
        dragged: &SharedString,
        target: &SharedString,
        lower: bool,
        cx: &mut Context<Self>,
    ) {
        if dragged == target {
            return;
        }
        let Some(m) = self
            .view
            .milestones
            .iter()
            .find(|m| m.issues.iter().any(|i| &i.key == target))
            .cloned()
        else {
            return;
        };
        let id = self.milestone_id(&m.name);
        let ordered = order_apply(
            &m.issues,
            |i| number_of(&i.key).map(|n| n.to_string()).unwrap_or_default(),
            &self.list.kept.issue_order(&id),
        );
        let at = ordered.iter().position(|i| &i.key == target).unwrap_or(0);
        let before = if lower {
            ordered.get(at + 1).map(|i| i.key.clone())
        } else {
            Some(target.clone())
        };
        self.drop_issue(dragged, &m.name, before.as_ref(), cx);
    }

    /// What the list says when it draws no card.
    pub(super) fn nothing(&self) -> &'static str {
        if !self.list.query.trim().is_empty() {
            "No issue matches the filter."
        } else if self.list.kept.filters() && !self.list.kept.hidden().is_empty() {
            "No issue has a status the list shows."
        } else {
            "No open issues."
        }
    }

    /// What became of the move of the issue `key` to another milestone, while the view does not
    /// show it done.
    pub fn move_of(&self, key: &str) -> Option<Moving> {
        self.list.moves.get(key).map(|m| m.state.clone())
    }

    /// What a row says of its move to another milestone.
    pub(super) fn moving_of(&self, key: &SharedString) -> Option<Moving> {
        self.list.moves.get(key).map(|m| m.state.clone())
    }
}
