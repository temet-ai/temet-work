//! The Project page's milestone runs: the run button's state, shown before the daemon's view
//! carries it, the menu that runs a milestone to a stage, the milestone's page in the right-hand
//! column, and the times a person sets for Run, Pause and Stop.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Context, FocusHandle, IntoElement, Pixels, Point, SharedString, WeakEntity, Window,
};
use temet_work_view::Command;
use temet_work_view::ids::{MilestoneId, ProjectId};
use temet_work_view::milestone_run::{Action, RunState};
use temet_work_view::view::StageWord;

use super::{Milestone, Project, SAMPLE_DATA, Toasted, open_url, opener};
use crate::components::Intent;
use crate::components::labels::stage_tag::Stage;
use crate::components::motion::{self, clock};
use crate::composites::issues::issue_table::IssueSummary;
use crate::composites::milestones::milestone_page::{AtRow, MilestoneFacts, MilestonePage};
use crate::composites::milestones::milestone_panel::progress;
use crate::composites::milestones::run_menu::{RunMenu, RunPick, picks};
use crate::list_state::{self, number_of, order_apply};
use crate::pages::part::Build;
use crate::repo_state::ClosedIssue;
use crate::runs::{self, QueueIssue};

/// What a milestone's card draws of its run: the state the button shows, and its tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct RunFacts {
    pub state: RunState,
    pub tip: SharedString,
}

/// Where the menu's stage under the pointer would stop a run, drawn on the card's head: the stage
/// word (none for the end) and the stages of the milestone's open issues in their order.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFacts {
    pub until: Option<StageWord>,
    pub stages: Vec<Stage>,
}

/// A command the window has sent for a milestone: the state the button shows until the view
/// carries it, and whether the daemon has answered.
pub(super) struct Ask {
    state: RunState,
    answered: bool,
}

/// The menu a right click opened.
pub(super) struct MenuUi {
    milestone: SharedString,
    at: Point<Pixels>,
    cursor: Option<usize>,
    opened: Instant,
}

/// What a person has typed in the field of a time, and why it was not taken.
#[derive(Default)]
pub(super) struct TimeField {
    text: SharedString,
    version: Option<u64>,
    why: Option<SharedString>,
}

/// What the page holds of how milestones are run.
#[derive(Default)]
pub(super) struct RunUi {
    asks: HashMap<SharedString, Ask>,
    menu: Option<MenuUi>,
    focus: Option<FocusHandle>,
    pub page: Option<SharedString>,
    fields: BTreeMap<(SharedString, Action), TimeField>,
}

impl RunUi {
    /// Lets go of the milestone runs asked for, the open menu, and what the times typed were read
    /// against. The times stay for a person to send.
    pub(super) fn forget_asks(&mut self) {
        self.asks.clear();
        self.menu = None;
        for field in self.fields.values_mut() {
            field.version = None;
            field.why = None;
        }
    }

    /// Whether a time is typed that no command took.
    pub(super) fn typing(&self) -> bool {
        self.fields.values().any(|f| !f.text.is_empty())
    }
}

fn verb_of(action: Action) -> &'static str {
    match action {
        Action::Run => "Runs",
        Action::Resume => "Resumes",
        Action::Pause => "Pauses",
        Action::Stop => "Stops",
    }
}

fn label_of(action: Action) -> &'static str {
    match action {
        Action::Run => "Run at",
        Action::Resume => "Resume at",
        Action::Pause => "Pause at",
        Action::Stop => "Stop at",
    }
}

/// The web address of a milestone on its tracker from the address of the project's issues: its own
/// page when its number is known, else the list of milestones. GitHub's `/milestone/N`, GitLab's
/// `/-/milestones/N`.
pub fn tracker_url(issues_url: &str, number: Option<u64>) -> Option<String> {
    let base = issues_url.trim_end_matches('/');
    let (project, listed, one) = match base.strip_suffix("/-/issues") {
        Some(project) => (project, "/-/milestones", "/-/milestones/"),
        None => (base.strip_suffix("/issues")?, "/milestones", "/milestone/"),
    };
    Some(match number {
        Some(n) => format!("{project}{one}{n}"),
        None => format!("{project}{listed}"),
    })
}

impl Project {
    /// The state a milestone's run button shows: the window's own copy while a command of the
    /// person's is on its way or the view does not carry it yet, else the view's.
    pub fn run_shown(&self, name: &str) -> RunState {
        self.run
            .asks
            .get(name)
            .map(|a| a.state)
            .or_else(|| {
                self.view
                    .milestones
                    .iter()
                    .find(|m| m.name == name)
                    .map(|m| m.run.state)
            })
            .unwrap_or_default()
    }

    /// The milestone shown in the right-hand column.
    pub fn milestone_shown(&self) -> Option<&SharedString> {
        self.run.page.as_ref()
    }

    /// The milestone whose run menu is open, and the line the pointer or keyboard is on.
    pub fn run_menu_open(&self) -> Option<(&SharedString, Option<usize>)> {
        self.run.menu.as_ref().map(|m| (&m.milestone, m.cursor))
    }

    /// The title of the toast on show, such as "Hogswatch did not pause".
    pub fn toast_title(&self) -> Option<&SharedString> {
        self.toast.as_ref().and_then(|t| t.title.as_ref())
    }

    /// What the field of a time holds, and why the last thing typed was not a time.
    pub fn time_field(&self, name: &str, action: Action) -> (SharedString, Option<SharedString>) {
        self.run
            .fields
            .iter()
            .find(|((n, a), _)| n == name && *a == action)
            .map(|(_, f)| (f.text.clone(), f.why.clone()))
            .unwrap_or_default()
    }

    /// Drops the states the window kept for milestones whose view now carries them, or whose
    /// command the daemon answered.
    pub(super) fn settle_runs(&mut self) {
        let view = &self.view;
        self.run.asks.retain(|name, ask| {
            !ask.answered
                && view
                    .milestones
                    .iter()
                    .find(|m| m.name == *name)
                    .is_some_and(|m| m.run.state != ask.state)
        });
    }

    /// The milestones whose rows draw their squares dimmed: those that are paused.
    pub(super) fn paused_milestones(&self) -> HashSet<SharedString> {
        self.view
            .milestones
            .iter()
            .filter(|m| self.run_shown(&m.name) == RunState::Paused)
            .map(|m| m.name.clone())
            .collect()
    }

    fn ids(&self, name: &str) -> (ProjectId, MilestoneId) {
        (
            ProjectId::new(self.view.project.to_string()),
            MilestoneId::new(name),
        )
    }

    /// The times set for a milestone, in words.
    fn set_times(&self, m: &Milestone, now_ms: u64) -> Vec<(Action, String)> {
        m.run
            .pending
            .iter()
            .map(|(action, p)| (*action, runs::scheduled(p, now_ms)))
            .collect()
    }

    /// What a card draws of its run: the run button's state and tooltip, and the preview of the
    /// stop the menu points at; none for the milestone of the issues that name none.
    pub(super) fn run_card(
        &self,
        m: &Milestone,
        stages: Vec<Stage>,
        now_ms: u64,
    ) -> (Option<RunFacts>, Option<PreviewFacts>) {
        if m.name == "No milestone" {
            return (None, None);
        }
        let state = self.run_shown(&m.name);
        let tip = runs::run_tip(&m.name, state, &self.set_times(m, now_ms));
        let preview = self
            .run
            .menu
            .as_ref()
            .filter(|menu| menu.milestone == m.name)
            .and_then(|menu| menu.cursor)
            .and_then(|at| match picks(state).get(at) {
                Some(RunPick::Until(until)) => Some(PreviewFacts {
                    until: *until,
                    stages,
                }),
                _ => None,
            });
        (
            Some(RunFacts {
                state,
                tip: tip.into(),
            }),
            preview,
        )
    }

    /// Sends a run command for the milestone `name`. With `shows`, the button shows that state at
    /// once; a refusal puts the view's state back and says why in a danger toast titled "NAME did
    /// not VERB".
    fn send_run(
        &mut self,
        name: &SharedString,
        verb: &'static str,
        shows: Option<RunState>,
        mut command: Command,
        cx: &mut Context<Self>,
    ) {
        if self.run.asks.get(name).is_some_and(|a| !a.answered) {
            return;
        }
        let Some(run) = self
            .view
            .milestones
            .iter()
            .find(|m| &m.name == name)
            .map(|m| &m.run)
        else {
            return;
        };
        use temet_work_view::version::{Guard, Version};
        let action = match &command {
            Command::RunMilestone { at_ms: Some(_), .. } => Some(Action::Run),
            Command::PauseMilestone { at_ms: Some(_), .. } => Some(Action::Pause),
            Command::ResumeMilestone { at_ms: Some(_), .. } => Some(Action::Resume),
            Command::StopMilestone { at_ms: Some(_), .. } => Some(Action::Stop),
            _ => None,
        };
        let field = action.map(|action| (name.clone(), action));
        let original = field
            .as_ref()
            .and_then(|key| self.run.fields.get(key))
            .map(|field| field.text.clone());
        let version = field
            .as_ref()
            .and_then(|key| self.run.fields.get(key))
            .and_then(|field| field.version)
            .unwrap_or(run.revision);
        command
            .set_guard(Guard {
                expect: Some(Version::Revision(version)),
                force: false,
            })
            .expect("a milestone run command carries a guard");
        if let Some(state) = shows {
            self.run.asks.insert(
                name.clone(),
                Ask {
                    state,
                    answered: false,
                },
            );
        }
        self.dirty = true;
        let Some(sender) = self.sender.clone() else {
            self.run_answered(name, verb, Err(SAMPLE_DATA.into()));
            return;
        };
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        let name = name.clone();
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                if let Some((key, original)) = field.zip(original)
                    && let Some(field) = page.run.fields.get_mut(&key)
                    && field.text == original
                {
                    match &answer {
                        Ok(_) => {
                            page.run.fields.remove(&key);
                        }
                        Err(why) => {
                            field.version = None;
                            field.why = Some(why.clone().into());
                        }
                    }
                }
                page.run_answered(&name, verb, answer);
                page.apply(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_answered(&mut self, name: &SharedString, verb: &str, answer: Result<String, String>) {
        self.dirty = true;
        match answer {
            Ok(_) => {
                if let Some(ask) = self.run.asks.get_mut(name) {
                    ask.answered = true;
                }
            }
            Err(why) => {
                self.run.asks.remove(name);
                self.toast = Some(Toasted {
                    title: Some(format!("{name} did not {verb}").into()),
                    message: why.into(),
                    intent: Intent::Danger,
                });
            }
        }
    }

    /// A click on the run button: pauses a milestone that runs, resumes one that is paused, runs
    /// one that is stopped.
    pub fn click_run(&mut self, name: &SharedString, cx: &mut Context<Self>) {
        let (project, milestone) = self.ids(name);
        let (verb, shows, command) = match self.run_shown(name) {
            RunState::WithGroup | RunState::Running => (
                "pause",
                RunState::Paused,
                Command::PauseMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    at_ms: None,
                },
            ),
            RunState::Paused => (
                "resume",
                RunState::Running,
                Command::ResumeMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    at_ms: None,
                },
            ),
            RunState::Stopped => (
                "run",
                RunState::Running,
                Command::RunMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    until: None,
                    at_ms: None,
                },
            ),
        };
        self.send_run(name, verb, Some(shows), command, cx);
    }

    /// Runs the milestone up to the stage `until`, or to the end for none.
    pub fn run_until(
        &mut self,
        name: &SharedString,
        until: Option<StageWord>,
        cx: &mut Context<Self>,
    ) {
        let (project, milestone) = self.ids(name);
        let command = Command::RunMilestone {
            guard: Default::default(),
            project,
            milestone,
            until: until.map(|word| word.name().into()),
            at_ms: None,
        };
        self.send_run(name, "run", Some(RunState::Running), command, cx);
    }

    /// Stops the milestone: its open issues wait for a person.
    pub fn stop_milestone(&mut self, name: &SharedString, cx: &mut Context<Self>) {
        let (project, milestone) = self.ids(name);
        let command = Command::StopMilestone {
            guard: Default::default(),
            project,
            milestone,
            at_ms: None,
        };
        self.send_run(name, "stop", Some(RunState::Stopped), command, cx);
    }

    /// Shows the milestone `name` in the right-hand column, in place of an issue.
    pub fn open_milestone(&mut self, name: &SharedString) {
        self.close();
        self.run.page = Some(name.clone());
        self.dirty = true;
    }

    /// Opens the run menu of the milestone `name` with its top left at `at`, and takes the
    /// keyboard for it.
    pub fn open_run_menu(
        &mut self,
        name: &SharedString,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self
            .run
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        window.focus(&focus, cx);
        self.run.menu = Some(MenuUi {
            milestone: name.clone(),
            at,
            cursor: None,
            opened: motion::now(cx),
        });
        self.dirty = true;
    }

    /// Closes the run menu.
    pub fn close_run_menu(&mut self) {
        self.run.menu = None;
        self.dirty = true;
    }

    /// Puts the menu's cursor on a line, or on none.
    pub fn run_menu_cursor(&mut self, cursor: Option<usize>) {
        if let Some(menu) = self.run.menu.as_mut()
            && menu.cursor != cursor
        {
            menu.cursor = cursor;
            self.dirty = true;
        }
    }

    /// Takes a key press in the menu: Up and Down move the cursor, Enter picks the line it is on,
    /// Escape closes the menu.
    pub fn run_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(menu) = self.run.menu.as_ref() else {
            return;
        };
        let name = menu.milestone.clone();
        let lines = picks(self.run_shown(&name));
        let last = lines.len() - 1;
        match (key, menu.cursor) {
            ("down", None) => self.run_menu_cursor(Some(0)),
            ("down", Some(at)) => self.run_menu_cursor(Some((at + 1).min(last))),
            ("up", None) => self.run_menu_cursor(Some(last)),
            ("up", Some(at)) => self.run_menu_cursor(Some(at.saturating_sub(1))),
            ("enter", Some(at)) => {
                self.pick(&name, lines[at], cx);
            }
            ("escape", _) => self.close_run_menu(),
            _ => {}
        }
    }

    /// Does what a line of the menu says to the milestone `name`, and closes the menu. New issue
    /// sends nothing: its form is another part of the window.
    pub fn pick(&mut self, name: &SharedString, pick: RunPick, cx: &mut Context<Self>) {
        self.close_run_menu();
        match pick {
            RunPick::Until(until) => self.run_until(name, until, cx),
            RunPick::Toggle => self.click_run(name, cx),
            RunPick::Stop => self.stop_milestone(name, cx),
            RunPick::NewIssue => {
                self.open_issue(Some(name), crate::components::motion::clock::epoch_ms(cx))
            }
        }
    }

    /// Keeps what is typed in the field of a time.
    pub fn type_at(&mut self, name: &SharedString, action: Action, text: &SharedString) {
        let version = self
            .view
            .milestones
            .iter()
            .find(|m| &m.name == name)
            .map(|m| m.run.revision);
        let field = self.run.fields.entry((name.clone(), action)).or_default();
        if field.text != *text {
            field.version.get_or_insert(version.unwrap_or_default());
            field.text = text.clone();
            field.why = None;
            self.dirty = true;
        }
    }

    /// Empties the field of a time.
    pub fn clear_at(&mut self, name: &SharedString, action: Action) {
        self.run.fields.remove(&(name.clone(), action));
        self.dirty = true;
    }

    /// Reads what is typed in the field of a time as the Enter key does: a time sets the action
    /// for it and empties the field, anything else says why it is not a time beside the field.
    pub fn set_at(
        &mut self,
        name: &SharedString,
        action: Action,
        text: &SharedString,
        cx: &mut Context<Self>,
    ) {
        let now = clock::epoch_ms(cx);
        let at = match runs::parse_at(text.trim(), now) {
            Ok(at) => at,
            Err(why) => {
                let field = self.run.fields.entry((name.clone(), action)).or_default();
                field.text = text.clone();
                field.why = Some(why.into());
                self.dirty = true;
                return;
            }
        };
        self.type_at(name, action, text);
        let (project, milestone) = self.ids(name);
        let at_ms = Some(at);
        let (verb, command) = match action {
            Action::Run => (
                "run",
                Command::RunMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    until: None,
                    at_ms,
                },
            ),
            Action::Resume => (
                "resume",
                Command::ResumeMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    at_ms,
                },
            ),
            Action::Pause => (
                "pause",
                Command::PauseMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    at_ms,
                },
            ),
            Action::Stop => (
                "stop",
                Command::StopMilestone {
                    guard: Default::default(),
                    project,
                    milestone,
                    at_ms,
                },
            ),
        };
        self.send_run(name, verb, None, command, cx);
    }

    /// Takes back the time set for an action.
    pub fn cancel_at(&mut self, name: &SharedString, action: Action, cx: &mut Context<Self>) {
        let (project, milestone) = self.ids(name);
        let command = Command::CancelMilestoneAt {
            guard: Default::default(),
            project,
            milestone,
            action,
        };
        self.send_run(name, "cancel", None, command, cx);
    }

    /// What the milestone's page draws, while one is shown and the view lists it.
    pub(super) fn milestone_facts(&self, now_ms: u64) -> Option<MilestoneFacts> {
        let name = self.run.page.as_ref()?;
        let m = self.view.milestones.iter().find(|m| &m.name == name)?;
        let state = self.run_shown(name);
        let id = self.milestone_id(name);
        let ordered = order_apply(
            &m.issues,
            |i| number_of(&i.key).map(|n| n.to_string()).unwrap_or_default(),
            &self.list.kept.issue_order(&id),
        );
        let number = self.list.repo.number_of(name);
        let closed = self.closed_issues(m, number);
        let state_word = match state {
            RunState::WithGroup => "with its group",
            other => other.name(),
        };
        let mut meta = format!(
            "{state_word} \u{b7} {} open \u{b7} {} closed",
            m.issues.len(),
            m.done
        );
        if let Some(due) = &m.due {
            meta.push_str(&format!(" \u{b7} due {due}"));
        }
        let tracker = self
            .view
            .issues_url
            .as_ref()
            .and_then(|base| tracker_url(base, number))
            .map(|url| {
                let host = url
                    .split("//")
                    .nth(1)
                    .and_then(|rest| rest.split('/').next())
                    .unwrap_or("its tracker")
                    .to_string();
                (
                    SharedString::from(format!("Milestone on {host}")),
                    url.into(),
                )
            });
        let queue = matches!(state, RunState::WithGroup | RunState::Running).then(|| {
            let issues: Vec<QueueIssue> = ordered
                .iter()
                .map(|i| QueueIssue {
                    number: number_of(&i.key).map_or_else(String::new, |n| n.to_string()),
                    stage: i.stage,
                    at_work: i.status == list_state::IssueStatus::Busy || !i.agents.is_empty(),
                    waits_for: self.waits_for(&i.key),
                })
                .collect();
            SharedString::from(runs::queue_words(&issues))
        });
        let set = |action: Action| {
            m.run.pending.get(&action).map(|p| {
                SharedString::from(format!(
                    "{} at {}",
                    verb_of(action),
                    runs::scheduled(p, now_ms)
                ))
            })
        };
        let first = match state {
            RunState::Paused => Some(Action::Resume),
            RunState::Stopped => Some(Action::Run),
            _ => None,
        };
        let at_rows = first
            .into_iter()
            .chain([Action::Pause, Action::Stop])
            .map(|action| {
                let (typed, why) = self.time_field(name, action);
                AtRow {
                    action,
                    label: label_of(action).into(),
                    typed,
                    why,
                    set: set(action),
                }
            })
            .collect();
        Some(MilestoneFacts {
            name: name.clone(),
            state,
            tip: runs::run_tip(name, state, &self.set_times(m, now_ms)).into(),
            meta: meta.into(),
            progress: progress(m.done, m.total),
            tracker,
            run_words: runs::state_words(
                state,
                m.run.since_ms,
                m.run.until,
                m.run.until_stage.as_deref(),
                now_ms,
            )
            .into(),
            queue,
            at_rows,
            issues: ordered,
            closed_count: m.done,
            closed,
            folded: self.folded().clone(),
        })
    }

    /// The numbers of the issues an issue waits for, from its pane's facts.
    fn waits_for(&self, key: &SharedString) -> Vec<String> {
        self.view
            .details
            .get(key)
            .into_iter()
            .flat_map(|d| d.facts.iter())
            .filter(|f| f.label == "Waits for")
            .filter_map(|f| match &f.value {
                super::FactValue::Keys(keys) => Some(keys),
                _ => None,
            })
            .flatten()
            .filter_map(|k| number_of(k).map(|n| n.to_string()))
            .collect()
    }

    /// The issues the repository closed this week in the milestone `m`, as list rows.
    pub(super) fn closed_issues(&self, m: &Milestone, number: Option<u64>) -> Vec<IssueSummary> {
        let closed = self.list.repo.done.iter();
        closed
            .filter(|d| number.is_some() && d.milestone == number)
            .map(|d| self.closed_row(d, Some(m.name.clone())))
            .collect()
    }

    /// The row of the issue `key`, when the repository closed it this week.
    pub(super) fn closed_issue(&self, key: &str) -> Option<IssueSummary> {
        let (project, number) = key.rsplit_once('#')?;
        let number: u64 = number.parse().ok()?;
        let closed = self.list.repo.done.iter().find(|d| d.number == number)?;
        (project == self.view.project.as_ref()).then(|| self.closed_row(closed, None))
    }

    fn closed_row(&self, d: &ClosedIssue, milestone: Option<SharedString>) -> IssueSummary {
        let columns = self.view.columns.iter().flatten().filter(|c| c.in_flow);
        IssueSummary {
            key: format!("{}#{}", self.view.project, d.number).into(),
            title: d.title.clone().into(),
            stage: Stage::Done,
            squares: columns
                .map(|column| crate::components::lists::issue_line::LineSquare {
                    name: column.name.clone(),
                    look: crate::components::labels::stage_square::SquareLook::Done,
                    color: column.color,
                })
                .collect(),
            failed: None,
            group: None,
            milestone,
            agents: Vec::new(),
            updated: SharedString::default(),
            decisions: 0,
            status: list_state::IssueStatus::Done,
        }
    }

    /// The run menu, while one is open.
    pub(super) fn run_menu_view(&self, page: &WeakEntity<Project>) -> Option<RunMenu> {
        let menu = self.run.menu.as_ref()?;
        let focus = self.run.focus.clone()?;
        let name = menu.milestone.clone();
        let (on_pick, on_hover, on_key, on_close) =
            (page.clone(), page.clone(), page.clone(), page.clone());
        let picked = name.clone();
        Some(
            RunMenu::new(self.run_shown(&name), menu.at, menu.opened, focus)
                .cursor(menu.cursor)
                .on_pick(move |pick, _: &mut Window, cx: &mut App| {
                    on_pick
                        .update(cx, |p, cx| {
                            p.pick(&picked, pick, cx);
                            p.changed(cx);
                        })
                        .ok();
                })
                .on_hover(move |cursor, _: &mut Window, cx: &mut App| {
                    on_hover
                        .update(cx, |p, cx| {
                            p.run_menu_cursor(cursor);
                            p.changed(cx);
                        })
                        .ok();
                })
                .on_key(move |key: &str, _: &mut Window, cx: &mut App| {
                    on_key
                        .update(cx, |p, cx| {
                            p.run_menu_key(key, cx);
                            p.changed(cx);
                        })
                        .ok();
                })
                .on_close(move |_: &mut Window, cx: &mut App| {
                    on_close
                        .update(cx, |p, cx| {
                            p.close_run_menu();
                            p.changed(cx);
                        })
                        .ok();
                }),
        )
    }
}

/// The milestone's page, from its facts.
pub(super) fn milestone_build(page: WeakEntity<Project>) -> Build<MilestoneFacts> {
    Rc::new(move |f: &MilestoneFacts, _: &mut Window, _: &mut App| {
        let name = f.name.clone();
        let on = |page: &WeakEntity<Project>| page.clone();
        let (run, stop, close, typed, set, clear, cancel) = (
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
        );
        let (run_name, stop_name, typed_name, set_name, clear_name, cancel_name) = (
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name.clone(),
            name,
        );
        let add = page.clone();
        let fold = page.clone();
        let target = f.name.clone();
        MilestonePage::new(f.clone())
            .on_new_issue(move |_, cx| {
                add.update(cx, |p, cx| {
                    p.open_issue(
                        Some(&target),
                        crate::components::motion::clock::epoch_ms(cx),
                    );
                    p.changed(cx);
                })
                .ok();
            })
            .on_run(move |_: &mut Window, cx: &mut App| {
                run.update(cx, |p, cx| {
                    p.click_run(&run_name, cx);
                    p.changed(cx);
                })
                .ok();
            })
            .on_stop(move |_: &mut Window, cx: &mut App| {
                stop.update(cx, |p, cx| {
                    p.stop_milestone(&stop_name, cx);
                    p.changed(cx);
                })
                .ok();
            })
            .on_close(move |window: &mut Window, cx: &mut App| {
                close.update(cx, |p, cx| p.close_pane(window, cx)).ok();
            })
            .on_fold(move |title, _: &mut Window, cx: &mut App| {
                fold.update(cx, |p, cx| {
                    p.toggle_section(title);
                    p.changed(cx);
                })
                .ok();
            })
            .on_typed(
                move |action, text: &SharedString, _: &mut Window, cx: &mut App| {
                    typed
                        .update(cx, |p, cx| {
                            p.type_at(&typed_name, action, text);
                            p.apply(cx);
                        })
                        .ok();
                },
            )
            .on_set(
                move |action, text: &SharedString, _: &mut Window, cx: &mut App| {
                    set.update(cx, |p, cx| {
                        p.set_at(&set_name, action, text, cx);
                        p.changed(cx);
                    })
                    .ok();
                },
            )
            .on_clear(move |action, _: &mut Window, cx: &mut App| {
                clear
                    .update(cx, |p, cx| {
                        p.clear_at(&clear_name, action);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_cancel(move |action, _: &mut Window, cx: &mut App| {
                cancel
                    .update(cx, |p, cx| {
                        p.cancel_at(&cancel_name, action, cx);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_url(|url: &SharedString, cx: &mut App| open_url(url, cx))
            .on_open({
                let open = opener(&page);
                move |key, window, cx| open(key, window, cx)
            })
            .into_any_element()
    })
}
