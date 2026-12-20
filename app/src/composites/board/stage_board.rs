//! StageBoard: temet-work's issues as a board, a column per stage, a lane per milestone and a
//! card per issue, which a person drags between stages and drops agents on. Cards travel, leave
//! and arrive as they move, and the column heads and lane names stay in view as it scrolls.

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

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::board_cell::BoardCell;
use crate::components::lists::column_head::ColumnHead;
use crate::components::lists::lane_head::LaneHead;
use crate::components::motion::{self, Clip, Places, Tick, Travel, Tween, steps};
use crate::composites::issues::issue_card::{
    Dismiss, IssueCard, IssueCardAgent, IssueDrag, decisions_phrase,
};
use crate::theme::{size, space};

/// One column of the board: a stage of the project's flow, or one an issue's own workflow has.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardColumn {
    pub name: SharedString,
    pub icon: IconName,
    pub color: Option<crate::theme::values::Rgba>,
    /// Whether the project's flow has the stage.
    pub in_flow: bool,
}

/// One issue on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardIssue {
    /// The issue's key.
    pub key: SharedString,
    pub title: SharedString,
    pub stage: Stage,
    /// The flow column it sits in.
    pub column: SharedString,
    /// The agents on it now.
    pub agents: Vec<IssueCardAgent>,
    /// How many of its decisions are still open to overturn, said in the card's foot.
    pub decisions: usize,
    /// How long ago it changed.
    pub updated: Option<SharedString>,
    /// The stages the issue may move to, as the daemon says; a drag is taken only on these.
    /// `None` takes any other stage of its lane.
    pub moves: Option<Vec<SharedString>>,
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

/// Each column's width, as a board `width` wide: a stage in use takes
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

/// The scroll position that brings `column` clear of a pane whose left edge is at `edge` from the
/// board's left in view, the board scrolled by `scroll`, stopping only where a column starts;
/// `None` when the column is clear already. `starts` and `widths` are the columns', from its left.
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
    stage: SharedString,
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
    more: HashSet<(SharedString, SharedString)>,
    /// Cards moved into a cell, which stay in view past `limit` until that cell is shown in full
    /// or fewer, or its lane closes.
    kept: HashSet<SharedString>,
    /// Each card's lane and stage in the last frame, to tell which moved.
    cells: Option<HashMap<SharedString, (SharedString, SharedString)>>,
    /// What each cell showed in the last frame, by key, in order.
    shown: Vec<(SharedString, SharedString, SharedString, Slot)>,
    /// What is closing before it goes.
    leaving: HashMap<SharedString, Leaving>,
    /// Each column's width as it eases, by stage.
    columns: HashMap<SharedString, Tween>,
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
    over: Option<(SharedString, SharedString)>,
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
type OnMove = Rc<dyn Fn(&SharedString, &SharedString, &mut Window, &mut App)>;
type OnAssign = Rc<dyn Fn(&SharedString, &SharedString, &mut Window, &mut App)>;
type MenuFor = Rc<dyn Fn(&BoardIssue, Dismiss, &mut Window, &mut App) -> Option<AnyElement>>;
type CardView = Rc<
    dyn Fn(
        &BoardIssue,
        &SharedString,
        &Places,
        &Rc<Cell<Point<Pixels>>>,
        &App,
    ) -> Option<AnyElement>,
>;

#[derive(IntoElement)]
pub struct StageBoard {
    id: ElementId,
    lanes: Vec<BoardLane>,
    columns: Option<Vec<BoardColumn>>,
    selected: Option<SharedString>,
    on_open: Option<OnOpen>,
    on_move: Option<OnMove>,
    on_assign: Option<OnAssign>,
    menu: Option<MenuFor>,
    limit: usize,
    pane_over: Option<Pixels>,
    card_view: Option<CardView>,
}

impl StageBoard {
    /// A board of `lanes`, top to bottom. `id` is its identity in the window, which keeps its
    /// lanes and cells open or closed between frames.
    pub fn new(id: impl Into<ElementId>, lanes: Vec<BoardLane>) -> Self {
        Self {
            id: id.into(),
            lanes,
            columns: None,
            selected: None,
            on_open: None,
            on_move: None,
            on_assign: None,
            menu: None,
            limit: 4,
            pane_over: None,
            card_view: None,
        }
    }

    /// The columns, in order: every stage but done when left out.
    pub fn columns(mut self, columns: Option<Vec<BoardColumn>>) -> Self {
        self.columns = columns;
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
        handler: impl Fn(&SharedString, &SharedString, &mut Window, &mut App) + 'static,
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

    /// The issue pane lies this wide over the board's right, as AppShell lays it with `side_over`.
    /// The board keeps its width and gains room after its columns as wide as the pane, and a
    /// selected card the pane would cover scrolls beside it.
    pub fn pane_over(mut self, width: Option<Pixels>) -> Self {
        self.pane_over = width;
        self
    }

    /// Draws a card from what `view` gives for its issue in its lane, with the board's layout and
    /// where a drag takes hold, such as a view of its own, in place of the card the board makes;
    /// a card `view` gives none for is made by the board.
    pub fn card_view(
        mut self,
        view: impl Fn(
            &BoardIssue,
            &SharedString,
            &Places,
            &Rc<Cell<Point<Pixels>>>,
            &App,
        ) -> Option<AnyElement>
        + 'static,
    ) -> Self {
        self.card_view = Some(Rc::new(view));
        self
    }
}

/// The card for `issue` in lane `lane`, drawn as the one open in the pane when `selected`,
/// dragged to another stage when `movable`, in the board's layout `places`, `grab` noting where
/// a drag takes hold. The board's handlers are added by its caller.
pub fn board_card(
    issue: &BoardIssue,
    lane: &SharedString,
    selected: bool,
    movable: bool,
    places: &Places,
    grab: &Rc<Cell<Point<Pixels>>>,
) -> IssueCard {
    IssueCard::new(issue.key.clone(), issue.title.clone())
        .agents(issue.agents.clone())
        .decisions(issue.decisions)
        .updated(issue.updated.clone())
        .selected(selected)
        .movable(movable)
        .drag_from(lane.clone(), issue.column.clone())
        .moves(issue.moves.clone())
        .grab(grab.clone())
        .places(places.clone())
}

/// A stage as an id part, such as `in-review`.
fn slug(stage: &str) -> String {
    stage.replace(' ', "-")
}

/// The head row: each stage's StageTag and how many issues it holds, or an empty stage's icon
/// with its tooltip.
fn head_row(
    stages: &[BoardColumn],
    named: bool,
    held: &[usize],
    widths: &[Pixels],
    copy: bool,
    cx: &App,
) -> gpui::Div {
    let used: Vec<bool> = held.iter().map(|n| *n > 0).collect();
    let heads = stages.iter().enumerate().map(|(i, stage)| {
        let selector = format!("head-{}", slug(&stage.name));
        let id = if copy {
            format!("{selector}-copy")
        } else {
            selector.clone()
        };
        let head = ColumnHead::named(stage.name.clone(), stage.icon);
        let head = if used[i] {
            head.count(Tick::new(
                SharedString::from(format!("{id}-count")),
                held[i].to_string(),
            ))
        } else if named {
            head
        } else {
            let label = format!("{}: no issues", stage.name);
            head.empty(format!("{id}-tip"), label)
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

        let named = self.columns.is_some();
        let stages = self.columns.clone().unwrap_or_else(|| {
            Stage::ALL
                .into_iter()
                .filter(|s| *s != Stage::Done)
                .map(|s| BoardColumn {
                    name: s.name().into(),
                    icon: s.icon(),
                    color: None,
                    in_flow: true,
                })
                .collect()
        });
        let all = self.lanes.iter().flat_map(|l| l.issues.iter());
        let held: Vec<usize> = stages
            .iter()
            .map(|s| all.clone().filter(|i| i.column == s.name).count())
            .collect();
        let used: Vec<bool> = held.iter().map(|n| *n > 0).collect();

        let cells: HashMap<SharedString, (SharedString, SharedString)> = self
            .lanes
            .iter()
            .flat_map(|l| {
                l.issues
                    .iter()
                    .map(|i| (i.key.clone(), (l.id.clone(), i.column.clone())))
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
            s.kept.retain(|k| cells.contains_key(k));
            s.cells = Some(cells.clone());
            moved
        });

        let limit = self.limit;
        let mut slots: Vec<(SharedString, SharedString, SharedString, Slot)> = Vec::new();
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
                for column in &stages {
                    let stage = &column.name;
                    let here: Vec<&BoardIssue> =
                        lane.issues.iter().filter(|i| i.column == *stage).collect();
                    let all_shown = now.more.contains(&(lane.id.clone(), stage.clone()));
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
                            stage.clone(),
                            Slot::Card((**issue).clone()),
                        ));
                    }
                    let hidden = here.len() - shown.len();
                    if (all_shown && here.len() > limit) || hidden > 0 {
                        slots.push((
                            SharedString::from(format!("more-{}-{}", lane.id, slug(stage))),
                            lane.id.clone(),
                            stage.clone(),
                            Slot::More {
                                hidden,
                                all: all_shown,
                            },
                        ));
                    }
                }
            }
        }
        let leaving_for = motion::leave_time(cx);
        let leaving: Vec<(SharedString, Leaving)> = state.update(cx, |s, _| {
            let keys: HashSet<&SharedString> = slots.iter().map(|(k, ..)| k).collect();
            for (key, lane, stage, slot) in s.shown.drain(..) {
                let moved_on = matches!(slot, Slot::Card(_))
                    && cells.contains_key(&key)
                    && cells.get(&key) != Some(&(lane.clone(), stage.clone()))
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
        if !leaving.is_empty() {
            window.request_animation_frame();
        }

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

        let mut hasher = DefaultHasher::new();
        for (key, lane, stage, slot) in &slots {
            (key, lane, stage).hash(&mut hasher);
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
        let room = self.pane_over.unwrap_or(Pixels::ZERO);
        let target = column_widths(
            &used.iter().map(|used| named || *used).collect::<Vec<_>>(),
            measured_width.unwrap_or(Pixels::ZERO),
            min,
            size::board_col_empty(cx),
            gap,
        );
        let mut columns = state.update(cx, |s, _| std::mem::take(&mut s.columns));
        let widths: Vec<Pixels> = stages
            .iter()
            .zip(&target)
            .map(|(stage, to)| {
                let tween = columns.entry(stage.name.clone()).or_default();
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
        let scrolled = -scroll.offset().x;

        let measured = state.clone();
        let head = head_row(&stages, named, &held, &widths, false, cx)
            .relative()
            .child(
                canvas(
                    move |b, _, cx| {
                        measured.update(cx, |s, cx| {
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
            let head = LaneHead::new(
                SharedString::from(format!("lane-{}", lane.id)),
                lane.title.clone(),
                open,
            )
            .note(lane_note(lane, open))
            .offset(scrolled)
            .w(total)
            .on_toggle(move |_, _, cx| {
                toggle.update(cx, |s, cx| {
                    if open {
                        for k in &forget {
                            s.kept.remove(k);
                        }
                    }
                    s.chosen.insert(lane_id.clone(), !open);
                    cx.notify();
                });
            });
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
                let stage = &stage.name;
                let cell_key = (lane.id.clone(), stage.clone());
                let takes = dragging.as_ref().is_some_and(|d| d.takes(&lane.id, stage));
                let mut cell = BoardCell::new()
                    .empty_column(!used[col])
                    .ready(takes)
                    .over(takes && over.as_ref() == Some(&cell_key));
                let gone_here: Vec<&(SharedString, Leaving)> = leaving
                    .iter()
                    .filter(|(_, l)| l.lane == lane.id && l.stage == *stage)
                    .collect();
                let n = lane.issues.iter().filter(|i| i.column == *stage).count();
                if !open && n > 0 && gone_here.is_empty() {
                    cell = cell.child(Travel::new(
                        SharedString::from(format!("count-{}-{}", lane.id, slug(stage))),
                        &places,
                        Text::new(TextRole::Quiet).child(n.to_string()),
                        window,
                        cx,
                    ));
                }
                let here: Vec<&(SharedString, SharedString, SharedString, Slot)> = slots
                    .iter()
                    .filter(|(_, l, s, _)| *l == lane.id && s == stage)
                    .collect();
                let mut items: Vec<AnyElement> = Vec::new();
                let mut button: Option<AnyElement> = None;
                for (key, _, _, slot) in &here {
                    match slot {
                        Slot::Card(issue) => {
                            let card = match self
                                .card_view
                                .as_ref()
                                .and_then(|view| view(issue, &lane.id, &places, &grab, cx))
                            {
                                Some(card) => card,
                                None => self
                                    .card(issue, &lane.id, &places, &grab, window, cx)
                                    .into_any_element(),
                            };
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
                                .filter(|i| i.column == *stage)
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
                    let (lane_id, here_key, target) =
                        (lane.id.clone(), cell_key.clone(), stage.clone());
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
                            let takes = drag.takes(&lane_id, &target);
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
                                on_move(&drag.key, &target, window, cx);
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
        let used_or_old = state.read(cx).dropped.is_some()
            && (dropped.is_none()
                || moved
                    .iter()
                    .any(|k| dropped.as_ref().is_some_and(|d| &d.0 == k)));
        if used_or_old {
            state.update(cx, |s, _| s.dropped = None);
        }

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

        if self.pane_over.is_some() {
            let now = state.read(cx);
            let column = self.selected.as_ref().and_then(|key| {
                let (_, stage) = cells.get(key)?;
                stages.iter().position(|s| &s.name == stage)
            });
            if let (Some(key), Some(column), Some((board, clip))) =
                (self.selected.clone(), column, now.board)
                && now.beside.as_ref() != Some(&key)
            {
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

        let now = state.read(cx);
        let stuck = match (now.head, now.board) {
            (Some(head), Some((board, clip)))
                if head.top() < clip.top() && board.bottom() > clip.top() + head.size.height =>
            {
                let copy = head_row(&stages, named, &held, &widths, true, cx);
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
        let mut card = board_card(
            issue,
            lane,
            self.selected.as_ref() == Some(&issue.key),
            self.on_move.is_some(),
            places,
            grab,
        );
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
