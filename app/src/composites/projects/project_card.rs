//! ProjectCard: how one project stands: its tile and name, its counts, and each open milestone
//! on a line with its issues at work as squares. A click opens the project, or a square's issue.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::feedback::progress_bar::ProgressBar;
use crate::components::labels::heading_title::HeadingTitle;
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::reveal::ROW_GROUP;
use crate::components::nav::project_colour::ProjectColour;
use crate::components::nav::project_tile::ProjectTile;
use crate::components::nav::waiting_count::WaitingCount;
use crate::components::overlays::tooltip::Tooltip;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::composites::milestones::milestone_panel::progress;
use crate::composites::projects::project_work::{ProjectWork, ProjectWorkFacts};
use crate::theme::values::Rgba;
use crate::theme::{Intent, size, space};

/// An issue at work, drawn as the square of its stage.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectCardIssue {
    /// The issue's key, such as `ankh-morpork/watch#12`.
    pub key: SharedString,
    pub title: SharedString,
    /// The stage it is at, as its project names it.
    pub stage: SharedString,
    /// The stage's colour from the project's flow, when it gives one.
    pub colour: Option<Rgba>,
    pub look: SquareLook,
}

impl ProjectCardIssue {
    /// What its square says on hover: its number and title.
    pub fn tip(&self) -> String {
        let number = self.key.rsplit('#').next().unwrap_or(&self.key);
        format!("#{number} {}", self.title)
    }
}

/// A line of the card: an open milestone, or the issues at work in none.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectCardMilestone {
    pub name: SharedString,
    /// How many of its issues are done, and how many it has; none for the issues in no milestone.
    pub figures: Option<(usize, usize)>,
    pub issues: Vec<ProjectCardIssue>,
}

/// What a [`ProjectCard`] shows of a project.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectCardFacts {
    pub id: SharedString,
    pub name: SharedString,
    /// The area it is in, whose page lists it.
    pub area: Option<SharedString>,
    pub icon: Option<IconName>,
    /// Its colour and its tile's letters, as SideNav draws them.
    pub colour: ProjectColour,
    pub letters: SharedString,
    /// The issues an agent works on.
    pub at_work: usize,
    /// The decisions that wait on the person.
    pub waiting: usize,
    /// The issues done.
    pub done: usize,
    pub milestones: Vec<ProjectCardMilestone>,
    /// Whether it works by itself.
    pub work: ProjectWorkFacts,
}

type OnOpen = Rc<dyn Fn(&mut Window, &mut App)>;
type OnIssue = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProjectCard {
    facts: ProjectCardFacts,
    on_open: Option<OnOpen>,
    on_issue: Option<OnIssue>,
    work: Option<ProjectWork>,
}

impl ProjectCard {
    /// What pauses and starts the project's automatic work.
    pub fn work(mut self, work: ProjectWork) -> Self {
        self.work = Some(work.in_card());
        self
    }

    pub fn new(facts: ProjectCardFacts) -> Self {
        Self {
            facts,
            on_open: None,
            on_issue: None,
            work: None,
        }
    }

    /// Called when the card is clicked anywhere but on a square.
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Called with an issue's key when its square is clicked.
    pub fn on_issue(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_issue = Some(Rc::new(handler));
        self
    }
}

/// An issue's square, with its number and title on hover.
fn square(issue: ProjectCardIssue, on_issue: Option<OnIssue>) -> impl IntoElement {
    let id = format!("project-square-{}", issue.key);
    let selector = id.clone();
    let tip = Tooltip::new(SharedString::from(format!("{id}-tip")), issue.tip()).compact(true);
    let mut target = div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(|| selector)
        .flex_none()
        .child(
            StageSquare::new(
                format!("{id}-mark"),
                issue.stage,
                SquareSize::Row,
                issue.look,
            )
            .colour(issue.colour),
        );
    if let Some(handler) = on_issue {
        let key = issue.key;
        target = target.cursor_pointer().on_click(move |_, window, cx| {
            cx.stop_propagation();
            handler(&key, window, cx);
        });
    }
    tip.child(target)
}

/// A milestone's line: its name, its issues at work, and how far along it is.
fn line(m: ProjectCardMilestone, on_issue: &Option<OnIssue>, cx: &App) -> impl IntoElement {
    let squares = (!m.issues.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(space::s1(cx))
            .children(
                m.issues
                    .into_iter()
                    .map(|issue| square(issue, on_issue.clone())),
            )
    });
    let bar = size::bar_short(cx);
    let (value, words) = match m.figures {
        Some((done, total)) => (Some(progress(done, total)), format!("{done}/{total}")),
        None => (None, String::new()),
    };
    let figures = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(space::s3(cx))
        .child(
            div()
                .w(bar)
                .children(value.map(|v| ProgressBar::new().intent(Intent::Primary).value(v))),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .min_w(bar * 0.75)
                .child(Text::new(TextRole::Note).child(words)),
        );
    div()
        .flex()
        .items_center()
        .gap(space::s4(cx))
        .child(div().flex_1().min_w_0().truncate().child(m.name))
        .children(squares)
        .child(figures)
}

impl RenderOnce for ProjectCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let id = format!("project-card-{}", f.id);
        let selector = id.clone();
        let waiting = (f.waiting > 0)
            .then(|| WaitingCount::new(format!("project-waiting-{}", f.id), f.waiting));
        let head = div()
            .flex()
            .items_center()
            .gap(space::s4(cx))
            .child(
                div().flex_1().min_w_0().child(
                    HeadingTitle::new()
                        .child(ProjectTile::new(f.colour, f.letters).icon(f.icon))
                        .child(div().min_w_0().truncate().child(f.name)),
                ),
            )
            .children(self.work)
            .children(waiting)
            .child(
                Text::new(TextRole::Note)
                    .flex_none()
                    .child(format!("{} at work \u{b7} {} done", f.at_work, f.done)),
            );
        let on_issue = self.on_issue;
        let lines: Vec<_> = f
            .milestones
            .into_iter()
            .map(|m| line(m, &on_issue, cx).into_any_element())
            .collect();
        let mut card = div()
            .id(ElementId::Name(id.into()))
            .debug_selector(|| selector)
            .group(ROW_GROUP)
            .child(
                CutPanel::new().padded(true).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space::s3(cx))
                        .child(head)
                        .children(lines),
                ),
            );
        if let Some(open) = self.on_open {
            card = card
                .cursor_pointer()
                .on_click(move |_, window, cx| open(window, cx));
        }
        card
    }
}
