use super::{Project, ProjectView};
use crate::components::{
    labels::icon::{Icon, IconName},
    lists::issue_line::Moving,
    motion::clock,
    overlays::tooltip::Tooltip,
};
use crate::composites::{
    issues::new_issue_form::{Draft, Edit, NewIssueForm},
    milestones::new_milestone_field::NewMilestoneField,
};
use crate::theme::{colour, text};
use gpui::{
    App, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use temet_work_view::{
    Command, Reply,
    ids::{MilestoneId, ProjectId},
    view::{WriteLine, WriteState},
    write::{Progress, Write, Written},
};

#[derive(Default)]
pub(super) struct Creation {
    drafts: HashMap<SharedString, Draft>,
    issue: Option<u64>,
    milestone: bool,
    local: Vec<WriteLine>,
    /// What each issue the daemon has not taken was written as, by its write's id.
    written: HashMap<String, (SharedString, Draft)>,
}

impl Creation {
    pub(super) fn issue_open(&self) -> bool {
        self.issue.is_some()
    }
    /// Whether a form for a new issue or milestone is open, or a closed one kept its text.
    pub(super) fn unsent(&self) -> bool {
        let typed = |d: &Draft| !d.title.is_empty() || !d.body.is_empty();
        self.issue.is_some()
            || self.milestone
            || !self.written.is_empty()
            || self.drafts.values().any(typed)
    }
    pub(super) fn close(&mut self) {
        self.issue = None;
        self.milestone = false;
    }
    /// Lets go of what was sent and is not on the board yet.
    pub(super) fn forget_sent(&mut self) {
        self.local.clear();
    }
    pub(super) fn reconcile(&mut self, view: &ProjectView) {
        self.local
            .retain(|w| !view.writes.iter().any(|line| line.id == w.id));
        for line in &view.writes {
            if matches!(line.state, WriteState::Done { .. }) {
                self.written.remove(&line.id);
            }
        }
    }
}

impl Project {
    pub(super) fn issue_repo(&self) -> Option<&str> {
        self.view
            .tracker_name
            .as_deref()
            .filter(|_| self.view.tracker_id.as_deref() == Some("github"))
    }

    pub(super) fn creations(&self) -> impl Iterator<Item = &WriteLine> {
        self.view.writes.iter().chain(
            self.creation
                .local
                .iter()
                .filter(|w| w.project.0 == self.view.project.as_ref()),
        )
    }

    pub(super) fn creation_mark(&self, key: &str) -> Option<Moving> {
        let id = key.strip_prefix("write:")?;
        match &self.creations().find(|w| w.id == id)?.state {
            WriteState::Pending => Some(Moving::Pending),
            WriteState::Failed { why } => Some(Moving::Failed(why.clone().into())),
            _ => None,
        }
    }

    pub fn open_issue(&mut self, milestone: Option<&str>, now: u64) {
        self.close();
        self.creation.issue = Some(now);
        let draft = self
            .creation
            .drafts
            .entry(self.view.project.clone())
            .or_default();
        draft.picker = false;
        if let Some(name) = milestone {
            draft.milestone = (name != "No milestone").then(|| name.to_owned());
        }
    }

    /// Opens the form again with what the refused issue of the row `key` was written as.
    pub(super) fn write_again(&mut self, key: &str, now: u64) {
        let Some(id) = key.strip_prefix("write:") else {
            return;
        };
        let refused = |w: &&WriteLine| matches!(w.state, WriteState::Failed { .. });
        if !self.creations().filter(refused).any(|w| w.id == id) {
            return;
        }
        let Some((project, draft)) = self.creation.written.remove(id) else {
            return;
        };
        self.creation.local.retain(|w| w.id != id);
        self.close();
        self.creation.issue = Some(now);
        self.creation.drafts.insert(project, draft);
    }

    /// Opens the form again on the issue the write `id` was refused for, with why, unless the
    /// person has gone on to something else. Whether it did.
    fn refuse_draft(&mut self, id: &str, why: &str, cx: &mut Context<Self>) -> bool {
        let here = self.creation.written.get(id);
        let here = here.is_some_and(|(project, _)| *project == self.view.project);
        if !here || !self.on_project() || self.shown().is_some() || self.creation.issue_open() {
            return false;
        }
        self.write_again(&format!("write:{id}"), clock::epoch_ms(cx));
        let project = self.view.project.clone();
        match self.creation.drafts.get_mut(&project) {
            Some(draft) if self.creation.issue.is_some() => {
                draft.refused = Some(why.to_string().into());
                self.dirty = true;
                true
            }
            _ => false,
        }
    }

    pub fn issue_draft(&self) -> Option<&Draft> {
        self.creation.issue?;
        self.creation.drafts.get(&self.view.project)
    }

    pub fn set_issue_draft(&mut self, draft: Draft) {
        self.open_issue(None, 0);
        self.creation
            .drafts
            .insert(self.view.project.clone(), draft);
    }

    pub(super) fn issue_form(&self, page: &WeakEntity<Project>) -> Option<NewIssueForm> {
        let page = page.clone();
        Some(NewIssueForm {
            project: self
                .view
                .tracker_name
                .clone()
                .unwrap_or_else(|| self.view.project.to_string()),
            milestones: self.view.open_milestones.clone(),
            labels: if self.issue_repo().is_some() {
                self.list.repo.labels.clone()
            } else {
                vec![]
            },
            since: self.creation.issue?,
            draft: self.issue_draft()?.clone(),
            change: Rc::new(move |edit, cx| {
                page.update(cx, |p, cx| {
                    p.edit_issue(edit, cx);
                    cx.notify();
                })
                .ok();
            }),
        })
    }

    fn edit_issue(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if !self.creation.issue_open() {
            return;
        }
        let project = self.view.project.clone();
        let Some(d) = self.creation.drafts.get_mut(&project) else {
            return;
        };
        match edit {
            Edit::Title(v) => {
                d.title = v;
                d.invalid = false;
                d.refused = None;
            }
            Edit::Body(v) => d.body = v,
            Edit::Milestone(m) => d.milestone = m,
            Edit::Picker(open) => d.picker = open,
            Edit::Label(name) => {
                if let Some(i) = d.labels.iter().position(|l| *l == name) {
                    d.labels.remove(i);
                } else {
                    d.labels.push(name);
                }
            }
            Edit::Cancel => self.creation.close(),
            Edit::Create if d.title.trim().is_empty() => d.invalid = true,
            Edit::Create => {
                let draft = d.clone();
                let written = draft.clone();
                let title = draft.title.trim().to_owned();
                let body = draft.body.to_string();
                let milestone = draft.milestone;
                let labels = draft.labels;
                let write = Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title,
                    body,
                    labels,
                    milestone: None,
                    milestone_name: milestone,
                };
                self.submit_creation(write, cx);
                if !self.creation.issue_open() {
                    self.creation.drafts.remove(&project);
                    if let Some(line) = self.creation.local.last() {
                        let id = line.id.clone();
                        self.creation.written.insert(id, (project, written));
                    }
                }
            }
        }
    }

    fn submit_creation(&mut self, write: Write, cx: &mut Context<Self>) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!(
            "app-{}-{}-{}",
            std::process::id(),
            clock::epoch_ms(cx),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let project = ProjectId::new(self.view.project.to_string());
        let (title, milestone) = match &write {
            Write::Issue {
                title,
                milestone_name,
                ..
            } => (title.clone(), milestone_name.clone()),
            Write::Milestone { title, .. } => (title.clone(), None),
            _ => return,
        };
        let line = WriteLine {
            id: id.clone(),
            project: project.clone(),
            kind: write.kind().into(),
            title,
            milestone: milestone.map(MilestoneId::new),
            state: WriteState::Pending,
        };
        let command = if let Some(repo) = self.issue_repo() {
            Command::Write {
                guard: Default::default(),
                repo: repo.into(),
                id: id.clone(),
                write,
            }
        } else if let Write::Issue {
            title,
            body,
            labels,
            milestone_name,
            ..
        } = write
        {
            Command::File {
                project,
                title,
                body,
                labels,
                milestone: milestone_name,
                depends_on: vec![],
                part_of: None,
            }
        } else {
            return;
        };
        let file = matches!(command, Command::File { .. });
        if self.ask(command, cx, move |page, answer, cx| {
            let result = if file {
                answer.map(Some)
            } else {
                answer.and_then(|text| match serde_json::from_str::<Reply>(&text) {
                    Ok(Reply::Write { id: sent, progress }) if sent == id => match progress {
                        Progress::Failed { why, .. } => Err(why),
                        Progress::Done {
                            done:
                                Written::Issue { issue: made, .. }
                                | Written::Milestone {
                                    milestone: made, ..
                                },
                        } => {
                            if let Some(line) = page.creation.local.iter_mut().find(|w| w.id == id)
                            {
                                line.state = WriteState::Done { made };
                            }
                            page.creation.written.remove(&id);
                            Ok(None)
                        }
                        _ => Ok(None),
                    },
                    _ => Err("Could not read the creation reply".into()),
                })
            };
            match result {
                Ok(Some(text)) => {
                    page.creation.local.retain(|w| w.id != id);
                    page.creation.written.remove(&id);
                    page.sent(Ok(text));
                }
                Ok(None) => return,
                Err(why) => {
                    if let Some(line) = page.creation.local.iter_mut().find(|w| w.id == id) {
                        line.state = WriteState::Failed { why: why.clone() };
                    }
                    if !page.refuse_draft(&id, &why, cx) {
                        page.sent(Err(why));
                    }
                }
            }
            cx.notify();
        }) {
            self.creation.local.push(line);
            self.creation.close();
            self.dirty = true;
        } else {
            self.sent(Err("Connect to the daemon to create this".into()));
        }
    }

    pub(super) fn creation_foot(&self, page: &WeakEntity<Project>, cx: &App) -> gpui::Div {
        let muted = colour::muted(cx);
        let hover = colour::hover(cx);
        let text = colour::text(cx);
        let link = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(34.))
                .px(px(10.))
                .cursor_pointer()
                .text_size(text::body(cx))
                .text_color(muted)
                .hover(move |s| s.bg(hover).text_color(text))
                .child(Icon::new(IconName::Add).standard_at(px(12.)))
                .child(label)
        };
        let mut foot = div().flex().flex_col().w_full();
        for line in self.creations().filter(|w| w.kind == "milestone") {
            let word = match &line.state {
                WriteState::Pending => div().text_color(muted).child("pending").into_any_element(),
                WriteState::Failed { why } => {
                    Tooltip::new(format!("failed-{}", line.id), why.clone())
                        .child(div().text_color(colour::attention(cx)).child("failed"))
                        .into_any_element()
                }
                _ => continue,
            };
            let id = line.id.clone();
            foot = foot.child(
                div()
                    .debug_selector(move || format!("milestone-write-{id}"))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(38.))
                    .px(px(10.))
                    .child(line.title.clone())
                    .child(word),
            );
        }
        if self.issue_repo().is_some() {
            let target = page.clone();
            if self.creation.milestone {
                foot = foot.child(NewMilestoneField {
                    finish: Rc::new(move |value, cx| {
                        target
                            .update(cx, |p, cx| {
                                if !p.creation.milestone {
                                    return;
                                }
                                if let Some(title) = value {
                                    if title.trim().is_empty() {
                                        return;
                                    }
                                    p.submit_creation(
                                        Write::Milestone {
                                            title: title.trim().into(),
                                            description: String::new(),
                                            due: None,
                                        },
                                        cx,
                                    );
                                } else {
                                    p.creation.close();
                                }
                                p.changed(cx);
                            })
                            .ok();
                    }),
                });
            } else {
                foot = foot.child(link("new-milestone", "New milestone").on_click(
                    move |_, _, cx| {
                        target
                            .update(cx, |p, cx| {
                                p.creation.close();
                                p.creation.milestone = true;
                                cx.notify();
                            })
                            .ok();
                    },
                ));
            }
        }
        let target = page.clone();
        foot.child(link("new-issue", "New issue").on_click(move |_, _, cx| {
            target
                .update(cx, |p, cx| {
                    p.open_issue(None, clock::epoch_ms(cx));
                    p.changed(cx);
                })
                .ok();
        }))
    }
}
