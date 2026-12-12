//! StageTag: an issue's stage as its icon and name, in the default colour. A stage has no status
//! colour; a status uses StatusTag. The nine stages and their order are the daemon's.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use temet_work_core::view::StageKind;

use crate::components::labels::icon::IconName;
use crate::components::labels::tag::draw;
use crate::theme::look::{self, State};
use crate::theme::{self, space};

/// The stages an issue goes through, in the daemon's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    New,
    Refining,
    Ready,
    Working,
    InReview,
    Fixing,
    WithArbiter,
    Merging,
    Done,
}

impl Stage {
    pub const ALL: [Stage; 9] = [
        Self::New,
        Self::Refining,
        Self::Ready,
        Self::Working,
        Self::InReview,
        Self::Fixing,
        Self::WithArbiter,
        Self::Merging,
        Self::Done,
    ];

    /// The stage's name, such as `in review`; the tag shows it as it is.
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Refining => "refining",
            Self::Ready => "ready",
            Self::Working => "working",
            Self::InReview => "in review",
            Self::Fixing => "fixing",
            Self::WithArbiter => "with arbiter",
            Self::Merging => "merging",
            Self::Done => "done",
        }
    }

    /// Whether the stage counts review rounds, so the tag shows the round with it: in review,
    /// fixing and with arbiter (the stages in `ROUND_STAGES`).
    pub fn has_round(self) -> bool {
        matches!(self, Self::InReview | Self::Fixing | Self::WithArbiter)
    }

    /// The stage's icon, from the theme's stage map.
    pub fn icon(self) -> IconName {
        let view = theme::stage(self.name()).expect("every stage is in the theme's map");
        IconName::from_name(view.icon).expect("every stage icon is embedded")
    }
}

/// The icon for a stage in a project flow.
pub fn stage_icon(name: &str, kind: StageKind) -> IconName {
    theme::workflow_stage(name)
        .or_else(|| theme::stage(name))
        .and_then(|stage| IconName::from_name(stage.icon))
        .unwrap_or(match kind {
            StageKind::Session => IconName::Code,
            StageKind::Review => IconName::EyeOpen,
            StageKind::Merge => IconName::GitMerge,
            StageKind::Run => IconName::Console,
            StageKind::Unknown => IconName::Issue,
        })
}

/// A minimal tag with the stage's icon and name, and the review round after it on the stages
/// that have one.
#[derive(IntoElement)]
pub struct StageTag {
    name: SharedString,
    icon: IconName,
    has_round: bool,
    round: Option<usize>,
    in_head: bool,
}

impl StageTag {
    pub fn new(stage: Stage) -> Self {
        Self {
            has_round: stage.has_round(),
            ..Self::named(stage.name(), stage.icon())
        }
    }

    pub fn named(name: impl Into<SharedString>, icon: IconName) -> Self {
        Self {
            name: name.into(),
            icon,
            has_round: false,
            round: None,
            in_head: false,
        }
    }

    /// The review round, shown after the stage as the daemon writes it ("in review, round 2").
    /// Only in review, fixing and with arbiter show it, and only from round 1. Leave it out in a
    /// table column, where the tag must stay short.
    pub fn round(mut self, round: Option<usize>) -> Self {
        self.round = round;
        self
    }

    /// In the head row of a group of an issue table's rows: raised as a tag in a body row is,
    /// its word in the head's weight.
    pub fn in_head(mut self, in_head: bool) -> Self {
        self.in_head = in_head;
        self
    }

    /// The tag's words: the stage, with its round where it has one.
    pub fn text(&self) -> SharedString {
        match self.round {
            Some(round) if round > 0 && self.has_round => {
                format!("{}, round {round}", self.name).into()
            }
            _ => self.name.clone(),
        }
    }
}

impl RenderOnce for StageTag {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::get(cx, "StageTag", "minimal", State::Rest);
        let mut tag = draw(&look, Some(self.icon), self.text(), cx);
        if self.in_head {
            let head = look::get(cx, "HTMLTable", "th: compact interactive", State::Rest);
            tag = tag
                .mt(-space::s1(cx))
                .mb(-space::s1(cx))
                .font_weight(head.font_weight);
        }
        div().flex().flex_none().child(tag)
    }
}
