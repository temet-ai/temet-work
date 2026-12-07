//! IssueCard: an issue as a card on a StageBoard: its key, its title and how
//! long ago it changed. A click, or Enter or Space on the focused card, opens it in the pane; the
//! button at the top right opens its actions menu. A movable card is dragged to another stage, and
//! an agent from the left column is dropped on it to assign it. With `decisions`, its foot says
//! how many decisions the agents took on it are still open ("11 decisions"), in the same quiet
//! text as its age; the phrase ticks when the count changes. `agents`, the live agents on the
//! issue, each a tag with its state on a line above the foot, so the board shows which issues are
//! being worked on: an agent added draws its tag in from its left edge, and one taken off leaves
//! back to its left edge before the line closes up (join).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::{Status, StatusTag};
use crate::components::labels::text::{Text, TextRole};
use crate::components::motion::{self, Clip, Places, Tick, steps};
use crate::components::overlays::popover::Popover;
use crate::components::surfaces::card::Card;
use crate::composites::issues::dragged_card::DraggedCard;
use crate::composites::navigation::group_list::AgentDrag;
use crate::theme::{size, space};

/// An agent on the card.
#[derive(Clone, Debug, PartialEq)]
pub struct IssueCardAgent {
    /// The agent's id.
    pub id: SharedString,
    /// The agent as the card names it, such as author-71.
    pub label: SharedString,
    /// The agent's state, as a StatusTag.
    pub status: Status,
    /// A person stopped it: its tag says so in place of its state, as the left column does.
    pub stopped: bool,
}

/// An agent's tag, on a card or in the issue table's Agent cell: its state and name, or the Stop
/// icon and its name in the attention colour when a person stopped it.
pub fn agent_tag(agent: &IssueCardAgent, cx: &App) -> AnyElement {
    if agent.stopped {
        return AttentionText::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::s1(cx))
                    .whitespace_nowrap()
                    .child(Icon::new(IconName::Stop).standard_at(size::small_icon(cx)))
                    .child(agent.label.clone()),
            )
            .into_any_element();
    }
    StatusTag::new(agent.status)
        .children(agent.label.clone())
        .into_any_element()
}

/// What a card carries while it is dragged: its key, and the lane and stage it is dragged from
/// when it sits on a StageBoard.
#[derive(Clone, Debug, PartialEq)]
pub struct IssueDrag {
    pub key: SharedString,
    pub lane: Option<SharedString>,
    pub stage: Option<Stage>,
    /// The stages the issue may move to, as the daemon says; `None` takes any.
    pub moves: Option<Vec<Stage>>,
}

impl IssueDrag {
    /// Whether a cell of `lane` at `stage` takes the card: another stage of its own lane, and
    /// one it may move to.
    pub fn takes(&self, lane: &SharedString, stage: Stage) -> bool {
        self.lane.as_ref() == Some(lane)
            && self.stage != Some(stage)
            && self.moves.as_ref().is_none_or(|m| m.contains(&stage))
    }
}

/// Closes a card's actions menu: the menu's items call it once they have done their work, as
/// Blueprint's menu items close the popover they are in.
pub type Dismiss = Rc<dyn Fn(&mut Window, &mut App)>;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;
type Menu = Rc<dyn Fn(Dismiss, &mut Window, &mut App) -> AnyElement>;
type OnAgent = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type TakesAgent = Rc<dyn Fn(&SharedString) -> bool>;

/// An agent's tag on the card, and when it joined or started to leave.
#[derive(Clone, Debug)]
struct Tag {
    agent: IssueCardAgent,
    joined: Option<Instant>,
    leaving: Option<Instant>,
}

/// A card's state between frames: its focus, whether an agent is dragged over it, whether its
/// menu is open, and its agents' tags as drawn.
struct CardState {
    focus: FocusHandle,
    over: bool,
    menu_open: bool,
    tags: Option<Vec<Tag>>,
}

#[derive(IntoElement)]
pub struct IssueCard {
    key: SharedString,
    title: SharedString,
    agents: Vec<IssueCardAgent>,
    decisions: usize,
    updated: Option<SharedString>,
    selected: bool,
    on_open: Option<Action>,
    menu: Option<Menu>,
    menu_open: bool,
    movable: bool,
    from: Option<(SharedString, Stage)>,
    moves: Option<Vec<Stage>>,
    on_agent_drop: Option<OnAgent>,
    takes_agent: Option<TakesAgent>,
    places: Option<Places>,
    grab: Option<Rc<Cell<Point<Pixels>>>>,
}

impl IssueCard {
    /// A card for the issue `key`, such as clacks#212. Its title takes up to three lines, then
    /// ends in an ellipsis.
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            agents: Vec::new(),
            decisions: 0,
            updated: None,
            selected: false,
            on_open: None,
            menu: None,
            menu_open: false,
            movable: false,
            from: None,
            moves: None,
            on_agent_drop: None,
            takes_agent: None,
            places: None,
            grab: None,
        }
    }

    /// The agents on the issue now.
    pub fn agents(mut self, agents: Vec<IssueCardAgent>) -> Self {
        self.agents = agents;
        self
    }

    /// How many decisions the agents took on it that are still open to overturn, said in its
    /// foot when above 0.
    pub fn decisions(mut self, decisions: usize) -> Self {
        self.decisions = decisions;
        self
    }

    /// How long ago it changed, such as "6 min ago".
    pub fn updated(mut self, updated: Option<SharedString>) -> Self {
        self.updated = updated;
        self
    }

    /// Draws the card as the one open in the pane.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Opens the issue in the pane, on a click or Enter or Space.
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// The actions menu, such as IssueActions, behind a button at the top right. It is made
    /// while it is open, with a [`Dismiss`] its items call to close it.
    pub fn menu(
        mut self,
        menu: impl Fn(Dismiss, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// Opens the actions menu at first: for screenshots and tests.
    pub fn menu_open(mut self, open: bool) -> Self {
        self.menu_open = open;
        self
    }

    /// Lets the card be dragged to another stage; the drag carries an [`IssueDrag`].
    pub fn movable(mut self, movable: bool) -> Self {
        self.movable = movable;
        self
    }

    /// The lane and stage the card sits in on a StageBoard, which its drag carries.
    pub(crate) fn drag_from(mut self, lane: SharedString, stage: Stage) -> Self {
        self.from = Some((lane, stage));
        self
    }

    /// The stages the issue may move to, which the board's cells take it on; any when `None`.
    pub(crate) fn moves(mut self, moves: Option<Vec<Stage>>) -> Self {
        self.moves = moves;
        self
    }

    /// Which dropped agents the card takes, such as those the daemon may assign to it; one it
    /// does not take neither marks the card nor calls `on_agent_drop`.
    pub(crate) fn takes_agent(mut self, takes: impl Fn(&SharedString) -> bool + 'static) -> Self {
        self.takes_agent = Some(Rc::new(takes));
        self
    }

    /// The board's layout, told when the card changes height by itself, as when an agent's tag
    /// has left, so the cards below travel up.
    pub(crate) fn places(mut self, places: Places) -> Self {
        self.places = Some(places);
        self
    }

    /// Where the pointer takes hold of the card when a drag starts, from its top left: the board
    /// reads it on the drop, so the card settles from where it was let go.
    pub(crate) fn grab(mut self, grab: Rc<Cell<Point<Pixels>>>) -> Self {
        self.grab = Some(grab);
        self
    }

    /// Called with an agent's id when an agent from GroupList is dropped on the card.
    pub fn on_agent_drop(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_agent_drop = Some(Rc::new(handler));
        self
    }
}

/// "1 decision", "11 decisions".
pub fn decisions_phrase(n: usize) -> String {
    if n == 1 {
        "1 decision".into()
    } else {
        format!("{n} decisions")
    }
}

impl RenderOnce for IssueCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = SharedString::from(format!("card-{}", self.key));
        let first_open = self.menu_open;
        let state: Entity<CardState> =
            window.use_keyed_state(ElementId::from(id.clone()), cx, |_, cx| CardState {
                focus: cx.focus_handle().tab_stop(true),
                over: false,
                menu_open: first_open,
                tags: None,
            });
        let focus = state.read(cx).focus.clone();
        // An agent is over the card only while a drag is on.
        let over = self.on_agent_drop.is_some() && state.read(cx).over && cx.has_active_drag();
        let menu_open = self.menu.is_some() && state.read(cx).menu_open;

        // The tags as drawn: one added joins, one taken off leaves, then goes.
        let at = motion::now(cx);
        let agents = self.agents.clone();
        let mut left_one = false;
        let tags = state.update(cx, |s, _| {
            let Some(tags) = s.tags.as_mut() else {
                let tags: Vec<Tag> = agents
                    .iter()
                    .map(|a| Tag {
                        agent: a.clone(),
                        joined: None,
                        leaving: None,
                    })
                    .collect();
                s.tags = Some(tags.clone());
                return tags;
            };
            for tag in tags.iter_mut() {
                let on = agents.iter().find(|a| a.id == tag.agent.id);
                match on {
                    Some(a) => {
                        tag.agent = a.clone();
                        tag.leaving = None;
                    }
                    None if tag.leaving.is_none() => tag.leaving = Some(at),
                    None => {}
                }
            }
            for a in &agents {
                if !tags.iter().any(|t| t.agent.id == a.id) {
                    tags.push(Tag {
                        agent: a.clone(),
                        joined: Some(at),
                        leaving: None,
                    });
                }
            }
            tags.clone()
        });
        let mut drawn_tags: Vec<AnyElement> = Vec::new();
        let mut kept: Vec<SharedString> = Vec::new();
        for tag in tags {
            let el = agent_tag(&tag.agent, cx);
            let el = match (tag.leaving, tag.joined) {
                (Some(since), _) => {
                    let gone = Clip::playing(steps::JOIN_OUT, since, el, window, cx);
                    if gone.is_none() {
                        left_one = true;
                    }
                    gone
                }
                (None, Some(since)) => Clip::playing(steps::JOIN_IN, since, el, window, cx),
                (None, None) => Some(el.into_any_element()),
            };
            if let Some(el) = el {
                kept.push(tag.agent.id.clone());
                drawn_tags.push(el);
            }
        }
        if left_one {
            state.update(cx, |s, _| {
                if let Some(tags) = s.tags.as_mut() {
                    tags.retain(|t| kept.contains(&t.agent.id));
                }
            });
            // The foot closes up: the cards below travel up into the room.
            if let Some(places) = &self.places {
                places.changed();
            }
        }

        let actions = self.menu.map(|menu| {
            let button_id = SharedString::from(format!("{id}-actions"));
            let toggle = state.clone();
            let dismiss_state = state.clone();
            let dismiss: Dismiss = Rc::new(move |_, cx| {
                dismiss_state.update(cx, |s, cx| {
                    s.menu_open = false;
                    cx.notify();
                });
            });
            let mut popover = Popover::new(SharedString::from(format!("{id}-menu")))
                .child(
                    Button::new(button_id)
                        .variant(Variant::Minimal)
                        .size(Size::Small)
                        .icon(IconName::More),
                )
                .is_open(menu_open)
                .on_interaction(move |open, _, cx| {
                    toggle.update(cx, |s, cx| {
                        s.menu_open = open;
                        cx.notify();
                    });
                });
            if menu_open {
                popover = popover.content(menu(dismiss, window, cx));
            }
            // A click on the button or in the menu is not a click on the card.
            div()
                .id(SharedString::from(format!("{id}-menu-area")))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(popover)
        });
        let decisions = (self.decisions > 0 && !over).then(|| {
            Text::new(TextRole::Quiet)
                .child(Tick::new(
                    SharedString::from(format!("{id}-decisions")),
                    decisions_phrase(self.decisions),
                ))
                .into_any_element()
        });
        let dropping = over.then(|| {
            Text::new(TextRole::Quiet)
                .child("Drop to assign")
                .into_any_element()
        });
        let updated = self
            .updated
            .map(|updated| Tick::new(SharedString::from(format!("{id}-updated")), updated));
        let shown = self.selected || menu_open;

        let selector = id.to_string();
        let mut el = Card::new(id, self.key.clone(), self.title.clone())
            .selected(self.selected)
            .target(over)
            .tags(drawn_tags)
            .foot(dropping.into_iter().chain(decisions))
            .updated(updated)
            .debug_selector(|| selector)
            .track_focus(&focus);
        if let Some(actions) = actions {
            el = el.actions(actions, shown);
        }

        if let Some(open) = self.on_open {
            let on_click = open.clone();
            el = el
                .on_click(move |_, window, cx| on_click(window, cx))
                .on_key_down(move |event, window, cx| {
                    let key = event.keystroke.key.as_str();
                    if (key == "enter" || key == "space") && focus.is_focused(window) {
                        cx.stop_propagation();
                        open(window, cx);
                    }
                });
        }
        if menu_open {
            let close = state.clone();
            el = el.on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" {
                    close.update(cx, |s, cx| {
                        s.menu_open = false;
                        cx.notify();
                    });
                }
            });
        }
        if self.movable {
            let value = IssueDrag {
                key: self.key.clone(),
                lane: self.from.as_ref().map(|(lane, _)| lane.clone()),
                stage: self.from.as_ref().map(|(_, stage)| *stage),
                moves: self.moves.clone(),
            };
            let (key, title) = (self.key.clone(), self.title.clone());
            let grab = self.grab.clone();
            el = el.on_drag(value, move |_, offset, _, cx| {
                if let Some(grab) = &grab {
                    grab.set(offset);
                }
                cx.new(|_| DraggedCard {
                    key: key.clone(),
                    title: title.clone(),
                })
            });
        }
        if let Some(handler) = self.on_agent_drop {
            let moved = state.clone();
            let dropped = state.clone();
            let takes = self.takes_agent.clone();
            let takes_drop = self.takes_agent.clone();
            el = el
                .on_drag_move::<AgentDrag>(move |event, _, cx| {
                    let agent = &event.drag(cx).id;
                    let allowed = takes.as_ref().is_none_or(|t| t(agent));
                    let inside = allowed && event.bounds.contains(&event.event.position);
                    moved.update(cx, |s, cx| {
                        if s.over != inside {
                            s.over = inside;
                            cx.notify();
                        }
                    });
                })
                .on_drop::<AgentDrag>(move |drag, window, cx| {
                    dropped.update(cx, |s, cx| {
                        s.over = false;
                        cx.notify();
                    });
                    if takes_drop.as_ref().is_none_or(|t| t(&drag.id)) {
                        handler(&drag.id, window, cx);
                    }
                });
        }
        el
    }
}
