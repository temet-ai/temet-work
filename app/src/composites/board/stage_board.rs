//! StageBoard (`temet-stageboard`): temet-work's issues as a board: a column per stage, a lane
//! per milestone, a card per issue. A card is dragged to another stage of its own lane, an agent
//! from the left column is dropped on a card, and every card has the same actions by its menu.
//! A lane opens and closes with plus and minus and shows its count per stage while closed; a cell
//! past `limit` cards shows "Show N more". Stages with no issue anywhere shrink to their icon, so
//! the columns in use keep their width. Each column head names its stage and how many issues it
//! holds across the lanes. The column heads stay at the top while the page scrolls, and the lanes'
//! names stay at the board's left edge while it scrolls sideways.
//!
//! How it moves (travel, leave, arrive in the design system's motion plan): a card moved to
//! another stage travels there over the others, from where it was let go when it was dropped,
//! while the cards it leaves and joins make room, and a column that gains its first card or loses
//! its last eases to its width. A closing lane's cards, and the cards "Show fewer" hides, close
//! upward before what is below moves up; an opening lane's cards and the cards "Show N more" adds
//! arrive once what is below has moved down.
//!
//! GPUI has no `position: sticky`. The board notes, each frame, where its head row is and where
//! the scrolling area that holds it clips; once the head row has scrolled above that edge, it
//! draws a copy of the row there, over the cards, with `deferred(anchored())`. The board scrolls
//! sideways in its own area, and moves each lane's name by as much as it has scrolled.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a card let go on another stage waits for the daemon's view to move it there. A move
/// the daemon refused, or one that came later, then travels from where the card was drawn, not
/// from where it was let go.
const DROP_WAIT: Duration = Duration::from_secs(2);

use gpui::{
    AnyElement, App, Bounds, ElementId, Entity, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Window, anchored, canvas, deferred, div, point,
};

use crate::components::class::{Class, apply, classed};
use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::stage_tag::{Stage, StageTag};
use crate::components::motion::{self, Clip, Places, Tick, Travel, Tween, steps};
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::composites::issues::issue_card::{
    Dismiss, IssueCard, IssueCardAgent, IssueDrag, decisions_phrase,
};
use crate::theme::{size, space};

/// One issue on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardIssue {
    /// The issue's key.
    pub key: SharedString,
    pub title: SharedString,
    /// Its stage: the column it sits in.
    pub stage: Stage,
    /// The agents on it now.
    pub agents: Vec<IssueCardAgent>,
    /// How many of its decisions are still open to overturn, said in the card's foot.
    pub decisions: usize,
    /// How long ago it changed.
    pub updated: Option<SharedString>,
    /// The stages the issue may move to, as the daemon says; a drag is taken only on these.
    /// `None` takes any other stage of its lane.
    pub moves: Option<Vec<Stage>>,
    /// The agents that may be assigned to it, by id, as the daemon says; a dropped agent is
    /// taken only from these. `None` takes any.
    pub assignable: Option<Vec<SharedString>>,
}

/// A row of the board, such as a milestone, with its issues.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardLane {
    /// The lane's id, such as the milestone's name.
    pub id: SharedString,
    /// The lane's heading.
    pub title: SharedString,
    /// Muted text after the count, such as "no group takes it".
    pub note: Option<SharedString>,
    /// Whether the lane starts open.
    pub default_open: bool,
    /// Its issues, in order.
    pub issues: Vec<BoardIssue>,
}

/// Each column's width, as `.tm-board`'s grid shares a board `width` wide: a stage in use takes
/// `minmax(min, 1fr)`, one with no issue `empty`, with `gap` between columns. Columns in use
/// never go below `min`; the board is then wider than `width` and scrolls sideways.
pub fn column_widths(
    used: &[bool],
    width: Pixels,
    min: Pixels,
    empty: Pixels,
    gap: Pixels,
) -> Vec<Pixels> {
    let n_used = used.iter().filter(|u| **u).count();
    let n_empty = used.len() - n_used;
    let gaps = gap * used.len().saturating_sub(1) as f32;
    let free = width - empty * n_empty as f32 - gaps;
    let share = if n_used == 0 {
        min
    } else {
        (free / n_used as f32).max(min)
    };
    used.iter()
        .map(|u| if *u { share } else { empty })
        .collect()
}

/// The scroll position, from the board's left, that brings the selected card's column out from
/// under a pane lying over the board's right, or `None` when the card shows beside it. `starts`
/// are the columns' left edges and `widths` their widths, from the board's left; `scroll` is how
/// far the board has scrolled; `view` its width in view; `edge` where the pane's left edge comes
/// to rest, from the board's left edge in view. The board stops only where a column starts, so no
/// column is left cut in half at the left edge: at the start of the first column that brings the
/// card clear of the pane, and at most at the card's own column.
pub fn scroll_beside_pane(
    starts: &[Pixels],
    widths: &[Pixels],
    column: usize,
    scroll: Pixels,
    edge: Pixels,
) -> Option<Pixels> {
    let left = *starts.get(column)? - scroll;
    let right = left + *widths.get(column)?;
    if right <= edge && left >= Pixels::ZERO {
        return None;
    }
    let own = starts[column];
    let to = if right > edge {
        let want = scroll + (right - edge);
        starts
            .iter()
            .copied()
            .find(|s| *s >= want)
            .map_or(own, |s| s.min(own))
    } else {
        own
    };
    Some(to)
}

/// A card or a cell's "Show N more" as the board draws it, by its key.
#[derive(Clone, Debug, PartialEq)]
enum Slot {
    Card(BoardIssue),
    More { hidden: usize, all: bool },
}

/// An item that has left the board's data, or been hidden, and closes before it goes.
#[derive(Clone, Debug)]
struct Leaving {
    lane: SharedString,
    stage: Stage,
    slot: Slot,
    since: Instant,
}

/// How the board stands between frames.
#[derive(Default)]
struct BoardState {
    /// The lanes the person opened (true) or closed (false), by id; a lane they have not
    /// touched follows its `default_open`, so a default that changes later does not undo
    /// their choice.
    chosen: HashMap<SharedString, bool>,
    /// The cells showing all their cards: lane id and stage.
    more: HashSet<(SharedString, Stage)>,
    /// Cards moved into a cell, which stay in view past `limit` until that cell is shown in full
    /// or fewer, or its lane closes.
    kept: HashSet<SharedString>,
    /// Each card's lane and stage in the last frame, to tell which moved.
    cells: Option<HashMap<SharedString, (SharedString, Stage)>>,
    /// What each cell showed in the last frame, by key, in order.
    shown: Vec<(SharedString, SharedString, Stage, Slot)>,
    /// What is closing before it goes.
    leaving: HashMap<SharedString, Leaving>,
    /// Each column's width as it eases, by stage.
    columns: HashMap<Stage, Tween>,
    /// Where the cards were drawn, so a card that changes place travels.
    places: Places,
    /// The board's width, measured after layout.
    width: Option<Pixels>,
    /// The head row's bounds, measured after layout.
    head: Option<Bounds<Pixels>>,
    /// The board's own bounds and the clip of the area it scrolls in.
    board: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
    /// The card being dragged, once it has moved.
    dragging: Option<IssueDrag>,
    /// The cell under the dragged card.
    over: Option<(SharedString, Stage)>,
    /// Where the pointer took hold of the dragged card, from the card's top left.
    grab: Rc<Cell<Point<Pixels>>>,
    /// The card last let go on another stage, and where its top left was then.
    dropped: Option<(SharedString, Point<Pixels>, Instant)>,
    /// The board's sideways scroll.
    scroll: ScrollHandle,
    /// The selected card the board last brought out from under the pane.
    beside: Option<SharedString>,
}

type OnOpen = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnMove = Rc<dyn Fn(&SharedString, Stage, &mut Window, &mut App)>;
type OnAssign = Rc<dyn Fn(&SharedString, &SharedString, &mut Window, &mut App)>;
type MenuFor = Rc<dyn Fn(&BoardIssue, Dismiss, &mut Window, &mut App) -> Option<AnyElement>>;

#[derive(IntoElement)]
pub struct StageBoard {
    id: ElementId,
    lanes: Vec<BoardLane>,
    stages: Option<Vec<Stage>>,
    selected: Option<SharedString>,
    on_open: Option<OnOpen>,
    on_move: Option<OnMove>,
    on_assign: Option<OnAssign>,
    menu: Option<MenuFor>,
    limit: usize,
    pane_over: bool,
}

impl StageBoard {
    /// A board of `lanes`, top to bottom. `id` is its identity in the window, which keeps its
    /// lanes and cells open or closed between frames.
    pub fn new(id: impl Into<ElementId>, lanes: Vec<BoardLane>) -> Self {
        Self {
            id: id.into(),
            lanes,
            stages: None,
            selected: None,
            on_open: None,
            on_move: None,
            on_assign: None,
            menu: None,
            limit: 4,
            pane_over: false,
        }
    }

    /// The columns, in order: every stage but done when left out.
    pub fn stages(mut self, stages: Vec<Stage>) -> Self {
        self.stages = Some(stages);
        self
    }

    /// The key of the issue open in the pane.
    pub fn selected(mut self, key: Option<SharedString>) -> Self {
        self.selected = key;
        self
    }

    /// Called with a card's key when it is clicked, to open it in the pane.
    pub fn on_open(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Called with a card's key and a stage when the card is dropped on another stage of its
    /// own lane. Without it cards cannot be dragged.
    pub fn on_move(
        mut self,
        handler: impl Fn(&SharedString, Stage, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_move = Some(Rc::new(handler));
        self
    }

    /// Called with an agent's id and a card's key when an agent from GroupList is dropped on
    /// the card.
    pub fn on_assign(
        mut self,
        handler: impl Fn(&SharedString, &SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_assign = Some(Rc::new(handler));
        self
    }

    /// The actions menu for a card, such as IssueActions, made while it is open, with the
    /// [`Dismiss`] its items call to close it; a card it gives none has no actions button.
    pub fn menu(
        mut self,
        menu: impl Fn(&BoardIssue, Dismiss, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// How many cards a cell shows before "Show N more"; 4 when left out. A card moved into a
    /// cell stays in view past it.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// The issue pane lies over the board's right, as AppShell lays it with `side_over`. The
    /// board keeps its width, so opening the pane moves no card, and gains room after its
    /// columns as wide as the pane, so the columns under the pane scroll into view; a selected
    /// card the pane would cover scrolls beside it (`.tm-shell-over > .tm-shell-main >
    /// .tm-board` in the design system).
    pub fn pane_over(mut self, over: bool) -> Self {
        self.pane_over = over;
        self
    }
}

/// A stage as an id part, such as `in-review`.
fn slug(stage: Stage) -> String {
    stage.name().replace(' ', "-")
}

/// The head row: each stage's StageTag and how many issues it holds, or an empty stage's icon
/// with its tooltip.
fn head_row(
    stages: &[Stage],
    held: &[usize],
    widths: &[Pixels],
    copy: bool,
    cx: &App,
) -> gpui::Div {
    let used: Vec<bool> = held.iter().map(|n| *n > 0).collect();
    let heads = stages.iter().enumerate().map(|(i, stage)| {
        let selector = format!("head-{}", slug(*stage));
        let id = if copy {
            format!("{selector}-copy")
        } else {
            selector.clone()
        };
        let head = classed(Class::BoardHead, cx);
        let head = if used[i] {
            // How many issues the stage holds across the lanes; it ticks when a card moves.
            head.child(StageTag::new(*stage))
                .child(classed(Class::BoardHeadCount, cx).child(Tick::new(
                    SharedString::from(format!("{id}-count")),
                    held[i].to_string(),
                )))
        } else {
            let label = format!("{}: no issues", stage.name());
            apply(head, Class::BoardHeadEmpty, cx).child(
                Tooltip::new(SharedString::from(format!("{id}-tip")), label)
                    .compact(true)
                    .placement(Placement::Bottom)
                    .child(classed(Class::BoardIcon, cx).child(Icon::new(stage.icon()))),
            )
        };
        let cell = div()
            .id(SharedString::from(id))
            .flex_none()
            .w(widths[i])
            .child(head);
        if copy {
            cell
        } else {
            cell.debug_selector(|| selector)
        }
    });
    div().flex().gap_x(space::s2(cx)).children(heads)
}

/// A lane's note: its count of issues, its open decisions while closed, then its own note.
pub fn lane_note(lane: &BoardLane, open: bool) -> String {
    let n = lane.issues.len();
    let mut note = if n == 1 {
        "1 issue".to_string()
    } else {
        format!("{n} issues")
    };
    // A closed lane's cards are hidden, so its head says what their feet would.
    let with: Vec<&BoardIssue> = lane.issues.iter().filter(|i| i.decisions > 0).collect();
    let count: usize = with.iter().map(|i| i.decisions).sum();
    if !open && count > 0 {
        note.push_str(" \u{b7} ");
        if count == 1 {
            note.push_str(&decisions_phrase(1));
        } else {
            let on = if with.len() == 1 {
                "1 issue".to_string()
            } else {
                format!("{} issues", with.len())
            };
            note.push_str(&format!("{} on {on}", decisions_phrase(count)));
        }
    }
    if let Some(own) = &lane.note {
        note.push_str(&format!(" \u{b7} {own}"));
    }
    note
}

impl RenderOnce for StageBoard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state: Entity<BoardState> =
            window.use_keyed_state(self.id.clone(), cx, |_, _| BoardState::default());
        let at = motion::now(cx);

        let stages = self.stages.clone().unwrap_or_else(|| {
            Stage::ALL
                .into_iter()
                .filter(|s| *s != Stage::Done)
                .collect()
        });
        let all = self.lanes.iter().flat_map(|l| l.issues.iter());
        let held: Vec<usize> = stages
            .iter()
            .map(|s| all.clone().filter(|i| i.stage == *s).count())
            .collect();
        let used: Vec<bool> = held.iter().map(|n| *n > 0).collect();

        // Which cards changed cell since the last frame: they lead the movement, and stay in
        // view past `limit` in their new cell.
        let cells: HashMap<SharedString, (SharedString, Stage)> = self
            .lanes
            .iter()
            .flat_map(|l| {
                l.issues
                    .iter()
                    .map(|i| (i.key.clone(), (l.id.clone(), i.stage)))
            })
            .collect();
        let moved: HashSet<SharedString> = state.update(cx, |s, _| {
            let moved: HashSet<SharedString> = match &s.cells {
                Some(was) => cells
                    .iter()
                    .filter(|(k, c)| was.get(*k).is_some_and(|w| w != *c))
                    .map(|(k, _)| k.clone())
                    .collect(),
                None => HashSet::new(),
            };
            s.kept.extend(moved.iter().cloned());
            // A card that has left the board, such as one done, is not kept for it.
            s.kept.retain(|k| cells.contains_key(k));
            s.cells = Some(cells.clone());
            moved
        });

        // What each cell shows now.
        let limit = self.limit;
        let mut slots: Vec<(SharedString, SharedString, Stage, Slot)> = Vec::new();
        {
            let now = state.read(cx);
            for lane in &self.lanes {
                let open = now
                    .chosen
                    .get(&lane.id)
                    .copied()
                    .unwrap_or(lane.default_open);
                if !open {
                    continue;
                }
                for stage in &stages {
                    let here: Vec<&BoardIssue> =
                        lane.issues.iter().filter(|i| i.stage == *stage).collect();
                    let all_shown = now.more.contains(&(lane.id.clone(), *stage));
                    let shown: Vec<&&BoardIssue> = here
                        .iter()
                        .enumerate()
                        .filter(|(n, i)| all_shown || *n < limit || now.kept.contains(&i.key))
                        .map(|(_, i)| i)
                        .collect();
                    for issue in &shown {
                        slots.push((
                            issue.key.clone(),
                            lane.id.clone(),
                            *stage,
                            Slot::Card((**issue).clone()),
                        ));
                    }
                    let hidden = here.len() - shown.len();
                    if (all_shown && here.len() > limit) || hidden > 0 {
                        slots.push((
                            SharedString::from(format!("more-{}-{}", lane.id, slug(*stage))),
                            lane.id.clone(),
                            *stage,
                            Slot::More {
                                hidden,
                                all: all_shown,
                            },
                        ));
                    }
                }
            }
        }
        // What has gone from the cells closes before it goes; what comes back stays.
        let leaving_for = motion::leave_time(cx);
        let leaving: Vec<(SharedString, Leaving)> = state.update(cx, |s, _| {
            let keys: HashSet<&SharedString> = slots.iter().map(|(k, ..)| k).collect();
            for (key, lane, stage, slot) in s.shown.drain(..) {
                // A card that moved to another cell travels there; it does not leave.
                let moved_on = matches!(slot, Slot::Card(_))
                    && cells.contains_key(&key)
                    && cells.get(&key) != Some(&(lane.clone(), stage))
                    && keys.contains(&key);
                if !keys.contains(&key) && !moved_on {
                    s.leaving.entry(key).or_insert(Leaving {
                        lane,
                        stage,
                        slot,
                        since: at,
                    });
                }
            }
            s.leaving.retain(|k, _| !keys.contains(k));
            s.leaving
                .retain(|_, l| at.saturating_duration_since(l.since) < leaving_for);
            s.shown = slots.clone();
            s.leaving
                .iter()
                .map(|(k, l)| (k.clone(), l.clone()))
                .collect()
        });
        // Frames while anything leaves, so it goes when its closing ends, a closed lane's counts
        // then show, under reduced motion too, where the fade asks for no frame after its last.
        if !leaving.is_empty() {
            window.request_animation_frame();
        }

        // A drag that ended without a drop leaves nothing marked, so a later drag of something
        // else, such as an agent, does not bring it back.
        if !cx.has_active_drag() && state.read(cx).dragging.is_some() {
            state.update(cx, |s, _| {
                s.dragging = None;
                s.over = None;
            });
        }
        let now = state.read(cx);
        let dragging = now.dragging.clone();
        let over = now.over.clone().filter(|_| dragging.is_some());
        let places = now.places.clone();
        let scroll = now.scroll.clone();
        let grab = now.grab.clone();
        let dropped = now
            .dropped
            .clone()
            .filter(|(.., since)| at.saturating_duration_since(*since) < DROP_WAIT);
        let measured_width = now.width;
        let chosen = now.chosen.clone();

        // The layout as it is now: the items, where they go and the columns in use. A change to
        // it is what moves the cards.
        let mut hasher = DefaultHasher::new();
        for (key, lane, stage, slot) in &slots {
            (key, lane, slug(*stage)).hash(&mut hasher);
            match slot {
                Slot::Card(i) => {
                    i.title.hash(&mut hasher);
                    i.updated.hash(&mut hasher);
                    for a in &i.agents {
                        a.id.hash(&mut hasher);
                    }
                }
                Slot::More { hidden, all } => (hidden, all).hash(&mut hasher),
            }
        }
        let mut gone: Vec<&SharedString> = leaving.iter().map(|(k, _)| k).collect();
        gone.sort();
        gone.hash(&mut hasher);
        used.hash(&mut hasher);
        for lane in &self.lanes {
            chosen
                .get(&lane.id)
                .copied()
                .unwrap_or(lane.default_open)
                .hash(&mut hasher);
        }
        places.layout(hasher.finish());

        let gap = space::s2(cx);
        let min = size::board_col_min(cx);
        let room = if self.pane_over {
            size::col_right(cx, window.viewport_size().width)
        } else {
            Pixels::ZERO
        };
        let target = column_widths(
            &used,
            measured_width.unwrap_or(Pixels::ZERO),
            min,
            size::board_col_empty(cx),
            gap,
        );
        // Columns ease to a new width; the first width the board measures is taken at once.
        let mut columns = state.update(cx, |s, _| std::mem::take(&mut s.columns));
        let widths: Vec<Pixels> = stages
            .iter()
            .zip(&target)
            .map(|(stage, to)| {
                let tween = columns.entry(*stage).or_default();
                if measured_width.is_none() {
                    *tween = Tween::default();
                    *to
                } else {
                    tween.at(*to, window, cx)
                }
            })
            .collect();
        state.update(cx, |s, _| s.columns = columns);
        let starts: Vec<Pixels> = widths
            .iter()
            .scan(Pixels::ZERO, |x, w| {
                let start = *x;
                *x += *w + gap;
                Some(start)
            })
            .collect();
        let total: Pixels =
            widths.iter().copied().sum::<Pixels>() + gap * widths.len().saturating_sub(1) as f32;
        // How far the board has scrolled sideways: the lanes' names move with it, so they stay at
        // its left edge.
        let scrolled = -scroll.offset().x;

        // The head row, measured where it is drawn.
        let measured = state.clone();
        let head = head_row(&stages, &held, &widths, false, cx)
            .relative()
            .child(
                canvas(
                    move |b, _, cx| {
                        measured.update(cx, |s, cx| {
                            // The copy of the head row that stays at the top is placed from
                            // these, so a change draws again.
                            if s.head != Some(b) {
                                s.head = Some(b);
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );

        let mut rows: Vec<AnyElement> = vec![head.into_any_element()];
        for lane in &self.lanes {
            let open = chosen.get(&lane.id).copied().unwrap_or(lane.default_open);
            let toggle = state.clone();
            let lane_id = lane.id.clone();
            let forget: Vec<SharedString> = lane.issues.iter().map(|i| i.key.clone()).collect();
            let button = Button::new(SharedString::from(format!("lane-{}", lane.id)))
                .variant(Variant::Minimal)
                .size(Size::Small)
                .icon(if open {
                    IconName::Minus
                } else {
                    IconName::Plus
                })
                .text(lane.title.clone())
                .class_name(Class::DisclosureHead)
                .on_click(move |_, _, cx| {
                    toggle.update(cx, |s, cx| {
                        // A lane that closes lets go of the cards kept in view past the limit.
                        if open {
                            for k in &forget {
                                s.kept.remove(k);
                            }
                        }
                        s.chosen.insert(lane_id.clone(), !open);
                        cx.notify();
                    });
                });
            let label = classed(Class::BoardLaneLabel, cx)
                .relative()
                .left(scrolled)
                .child(button)
                .child(classed(Class::BoardLaneNote, cx).child(lane_note(lane, open)));
            let head = classed(Class::BoardLane, cx).w(total).child(label);
            rows.push(
                Travel::new(
                    SharedString::from(format!("lane:{}", lane.id)),
                    &places,
                    head,
                    window,
                    cx,
                )
                .into_any_element(),
            );

            let cells = stages.iter().enumerate().map(|(col, stage)| {
                let stage = *stage;
                let cell_key = (lane.id.clone(), stage);
                let mut cell = classed(Class::BoardCell, cx);
                if !used[col] {
                    cell = apply(cell, Class::BoardCellEmpty, cx);
                }
                let takes = dragging.as_ref().is_some_and(|d| d.takes(&lane.id, stage));
                if takes {
                    cell = apply(cell, Class::BoardCellReady, cx);
                }
                if takes && over.as_ref() == Some(&cell_key) {
                    cell = apply(cell, Class::BoardCellOver, cx);
                }
                let gone_here: Vec<&(SharedString, Leaving)> = leaving
                    .iter()
                    .filter(|(_, l)| l.lane == lane.id && l.stage == stage)
                    .collect();
                // A closed lane's count shows once its cards have left the cell.
                let n = lane.issues.iter().filter(|i| i.stage == stage).count();
                if !open && n > 0 && gone_here.is_empty() {
                    cell = cell.child(Travel::new(
                        SharedString::from(format!("count-{}-{}", lane.id, slug(stage))),
                        &places,
                        classed(Class::BoardCount, cx).child(n.to_string()),
                        window,
                        cx,
                    ));
                }
                let here: Vec<&(SharedString, SharedString, Stage, Slot)> = slots
                    .iter()
                    .filter(|(_, l, s, _)| *l == lane.id && *s == stage)
                    .collect();
                let mut items: Vec<AnyElement> = Vec::new();
                let mut button: Option<AnyElement> = None;
                for (key, _, _, slot) in &here {
                    match slot {
                        Slot::Card(issue) => {
                            let card = self.card(issue, &lane.id, &places, &grab, window, cx);
                            let from = dropped
                                .as_ref()
                                .filter(|(k, ..)| k == key)
                                .map(|(_, p, _)| *p);
                            items.push(
                                Travel::new(key.clone(), &places, card, window, cx)
                                    .lead(moved.contains(key), from)
                                    .into_any_element(),
                            );
                        }
                        Slot::More { hidden, all } => {
                            let toggle = state.clone();
                            let at = cell_key.clone();
                            let forget: Vec<SharedString> = lane
                                .issues
                                .iter()
                                .filter(|i| i.stage == stage)
                                .map(|i| i.key.clone())
                                .collect();
                            let text = if *all {
                                "Show fewer".to_string()
                            } else {
                                format!("Show {hidden} more")
                            };
                            let more_button = Button::new(key.clone())
                                .variant(Variant::Minimal)
                                .size(Size::Small)
                                .icon(if *all {
                                    IconName::Minus
                                } else {
                                    IconName::Plus
                                })
                                .text(text)
                                .on_click(move |_, _, cx| {
                                    toggle.update(cx, |s, cx| {
                                        for k in &forget {
                                            s.kept.remove(k);
                                        }
                                        if !s.more.remove(&at) {
                                            s.more.insert(at.clone());
                                        }
                                        cx.notify();
                                    });
                                });
                            button = Some(
                                Travel::new(key.clone(), &places, more_button, window, cx)
                                    .into_any_element(),
                            );
                        }
                    }
                }
                // What leaves this cell closes upward where it is, after the cards that stay.
                for (key, l) in gone_here {
                    let el = match &l.slot {
                        Slot::Card(issue) => self
                            .card(issue, &lane.id, &places, &grab, window, cx)
                            .into_any_element(),
                        Slot::More { hidden, all } => Button::new(key.clone())
                            .variant(Variant::Minimal)
                            .size(Size::Small)
                            .icon(if *all {
                                IconName::Minus
                            } else {
                                IconName::Plus
                            })
                            .text(if *all {
                                "Show fewer".to_string()
                            } else {
                                format!("Show {hidden} more")
                            })
                            .into_any_element(),
                    };
                    if let Some(el) = Clip::playing(steps::LEAVE, l.since, el, window, cx) {
                        let held = div().occlude().child(el);
                        items.push(
                            Travel::new(key.clone(), &places, held, window, cx).into_any_element(),
                        );
                    }
                }
                let cell = cell.children(items).children(button);
                let selector = format!("cell-{}-{}", lane.id, slug(stage));
                let mut cell = div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(|| selector)
                    .flex_none()
                    .w(widths[col])
                    .child(cell.size_full());
                if let Some(on_move) = self.on_move.clone() {
                    let moved = state.clone();
                    let dropped = state.clone();
                    let grab = grab.clone();
                    let (lane_id, here_key) = (lane.id.clone(), cell_key.clone());
                    cell = cell
                        .on_drag_move::<IssueDrag>(move |event, _, cx| {
                            let drag = event.drag(cx).clone();
                            let inside = event.bounds.contains(&event.event.position);
                            moved.update(cx, |s, cx| {
                                let mut changed = s.dragging.as_ref() != Some(&drag);
                                s.dragging = Some(drag);
                                if inside && s.over.as_ref() != Some(&here_key) {
                                    s.over = Some(here_key.clone());
                                    changed = true;
                                } else if !inside && s.over.as_ref() == Some(&here_key) {
                                    s.over = None;
                                    changed = true;
                                }
                                if changed {
                                    cx.notify();
                                }
                            });
                        })
                        .on_drop::<IssueDrag>(move |drag, window, cx| {
                            // Only another stage of the card's own lane, one it may move to,
                            // takes it.
                            let takes = drag.takes(&lane_id, stage);
                            let at = window.mouse_position() - grab.get();
                            dropped.update(cx, |s, cx| {
                                s.dragging = None;
                                s.over = None;
                                if takes {
                                    s.dropped = Some((drag.key.clone(), at, motion::now(cx)));
                                }
                                cx.notify();
                            });
                            if takes {
                                on_move(&drag.key, stage, window, cx);
                            }
                        });
                }
                cell
            });
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .gap_x(gap)
                    .children(cells)
                    .into_any_element(),
            );
        }
        // The point a dropped card travels from is used once, and not past DROP_WAIT.
        let used_or_old = state.read(cx).dropped.is_some()
            && (dropped.is_none()
                || moved
                    .iter()
                    .any(|k| dropped.as_ref().is_some_and(|d| &d.0 == k)));
        if used_or_old {
            state.update(cx, |s, _| s.dropped = None);
        }

        // The board's width and the clip of the area it scrolls in, measured outside its own
        // sideways scrolling.
        let noted = state.clone();
        let measure = canvas(
            move |b, window, cx| {
                let clip = window.content_mask().bounds;
                noted.update(cx, |s, cx| {
                    let changed = s.board != Some((b, clip)) || s.width != Some(b.size.width);
                    s.board = Some((b, clip));
                    s.width = Some(b.size.width);
                    if changed {
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // A selected card the pane would cover scrolls beside it, once per selection: to where a
        // column starts, measured against where the pane comes to rest.
        if self.pane_over {
            let now = state.read(cx);
            let column = self.selected.as_ref().and_then(|key| {
                let (_, stage) = cells.get(key)?;
                stages.iter().position(|s| s == stage)
            });
            if let (Some(key), Some(column), Some((board, clip))) =
                (self.selected.clone(), column, now.board)
                && now.beside.as_ref() != Some(&key)
            {
                // The pane's left edge at rest, from the board's left edge in view.
                let edge = clip.right() - room - board.left();
                let to = scroll_beside_pane(&starts, &widths, column, scrolled, edge);
                let handle = now.scroll.clone();
                state.update(cx, |s, _| s.beside = Some(key));
                if let Some(to) = to {
                    handle.set_offset(point(-to, Pixels::ZERO));
                    window.refresh();
                }
            }
        } else if state.read(cx).beside.is_some() {
            state.update(cx, |s, _| s.beside = None);
        }
        if self.selected.is_none() && state.read(cx).beside.is_some() {
            state.update(cx, |s, _| s.beside = None);
        }

        // Once the head row has scrolled above the clip's top edge, and the board still shows
        // below it, a copy of the row sits on that edge, cut to the board's width.
        let now = state.read(cx);
        let stuck = match (now.head, now.board) {
            (Some(head), Some((board, clip)))
                if head.top() < clip.top() && board.bottom() > clip.top() + head.size.height =>
            {
                let copy = head_row(&stages, &held, &widths, true, cx);
                let left = board.left().max(clip.left());
                let right = board.right().min(clip.right());
                Some(deferred(
                    anchored().position(point(left, clip.top())).child(
                        div()
                            .id((self.id.clone(), "stuck"))
                            .debug_selector(|| "board-head-stuck".into())
                            .occlude()
                            .w(right - left)
                            .overflow_hidden()
                            .child(div().ml(head.left() - left).child(copy)),
                    ),
                ))
            }
            _ => None,
        };

        let selector = "board".to_string();
        div()
            .id(self.id.clone())
            .debug_selector(|| selector)
            .relative()
            .w_full()
            .child(measure)
            .child(
                div()
                    .id((self.id, "scroll"))
                    .w_full()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .child(places.area(div().w(total + room).children(rows))),
            )
            .children(stuck)
    }
}

impl StageBoard {
    /// A card for `issue` in lane `lane`, with the board's handlers.
    fn card(
        &self,
        issue: &BoardIssue,
        lane: &SharedString,
        places: &Places,
        grab: &Rc<Cell<Point<Pixels>>>,
        window: &mut Window,
        cx: &mut App,
    ) -> IssueCard {
        let mut card = IssueCard::new(issue.key.clone(), issue.title.clone())
            .agents(issue.agents.clone())
            .decisions(issue.decisions)
            .updated(issue.updated.clone())
            .selected(self.selected.as_ref() == Some(&issue.key))
            .movable(self.on_move.is_some())
            .drag_from(lane.clone(), issue.stage)
            .moves(issue.moves.clone())
            .grab(grab.clone())
            .places(places.clone());
        if let Some(open) = self.on_open.clone() {
            let key = issue.key.clone();
            card = card.on_open(move |window, cx| open(&key, window, cx));
        }
        if let Some(assign) = self.on_assign.clone() {
            let key = issue.key.clone();
            let allowed = issue.assignable.clone();
            card = card
                .takes_agent(move |agent| allowed.as_ref().is_none_or(|a| a.contains(agent)))
                .on_agent_drop(move |agent, window, cx| assign(agent, &key, window, cx));
        }
        if let Some(menu) = self.menu.clone() {
            let probe: Dismiss = Rc::new(|_, _| {});
            if menu(issue, probe, window, cx).is_some() {
                let issue = issue.clone();
                card = card.menu(move |dismiss, window, cx| {
                    menu(&issue, dismiss, window, cx).unwrap_or_else(|| div().into_any_element())
                });
            }
        }
        card
    }
}
