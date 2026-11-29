//! The classes the composites still put on their own markup, each resolved to the look measured
//! for it: what a composite names in place of reading colour or type.

use gpui::{App, Div, ElementId, InteractiveElement, SharedString, Stateful, Styled, div};

use crate::components::Intent;
use crate::components::labels::spans::CHECK_LINES;
use crate::components::look::{box_of, browser_line, padded, to_baseline, type_of};
use crate::components::surfaces::card::edge_in;
use crate::theme::look::{self, State};
use crate::theme::{colour, size, space, text};

/// A class from the design system's `temet.css` or `blueprint-overrides.css`, by its name less
/// the `tm-` prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// `.tm-mono`: the code face at the code size, in the colour of the text around it.
    Mono,
    /// `.tm-issue-key`: a key cell, cut short with an ellipsis.
    IssueKey,
    /// `.tm-issue-title`: a title of up to two lines, then an ellipsis.
    IssueTitle,
    /// `.tm-issue-quiet`: an issue's agent and last change, and any other cell of an `Issues`
    /// table.
    IssueQuiet,
    /// `.tm-issue-quiet` on the padded SectionCard an empty IssueTable draws in place of a
    /// table: "No issues", muted.
    NoIssues,
    /// `.tm-issues` on an HTMLTable: its rows and cells take IssueTable's looks, and a tag in
    /// a cell is raised so its word lines up with the text beside it.
    Issues,
    /// `.tm-issues .tm-status` on the StageTag of a group row: raised by `--tm-space-1` above
    /// and below, as a tag in a body row is, its word in the head's weight, which the tag
    /// takes from its `th`.
    IssuesStatus,
    /// `.tm-issue-group`: a group row's stage or name, then its count.
    IssueGroup,
    /// `.tm-issue-count`: a group row's count of issues.
    IssueCount,
    /// `.tm-groups-head`: a group's name and note on one line.
    GroupsHead,
    /// `.tm-groups-name`: a group's name, cut short with an ellipsis.
    GroupsName,
    /// `.tm-groups-note`: the note at the end of a group's head.
    GroupsNote,
    /// `.tm-groups-empty` on a ListRow: the row has no title, so its meta starts the line.
    GroupsEmpty,
    /// `.tm-groups-group` around a compact ListRow: its meta moves under the title when the
    /// two do not fit on one line, and is cut with an ellipsis only when longer than the line.
    GroupsGroup,
    /// `.tm-list-title` on a Heading: a list's title starts on the same line as its rows' text.
    ListTitle,
    /// `.tm-pagehead-muted`: a fact's label, and the label before the page's controls.
    PageheadMuted,
    /// `.tm-pagehead-icon`: a fact's icon, in the same colour as its label.
    PageheadIcon,
    /// `.tm-needs-head`: the padding around NeedsYou's heading.
    NeedsHead,
    /// NeedsYou's Heading, inside `.tm-needs-head`: its line is tall enough for the bell icon.
    NeedsHeading,
    /// `.tm-needs-title` on AttentionText: NeedsYou's icon and title.
    NeedsTitle,
    /// `.tm-decision-issue`: the issue's key at the start of a decision's meta line.
    DecisionIssue,
    /// `.tm-decision-done`: the note that replaces an overturned decision's action.
    DecisionDone,
    /// `.tm-decision-deadline`: "Overturn before ...", muted, in a decision's meta line or
    /// beside its action.
    DecisionDeadline,
    /// `.tm-round-head` on a compact ListRow: a review round's heading line, which starts where
    /// its points' text does.
    RoundHead,
    /// `.tm-check-clamp` on a check's done-when: its first [`CHECK_LINES`] lines, the last
    /// ending in an ellipsis when there is more.
    CheckClamp,
    /// `.tm-check-toggle-none` on a Button: hidden, it holds the place of the plus a long check
    /// has, so status tags line up whether a row opens or not.
    CheckToggleNone,
    /// `.tm-refine` on a Dialog: RefineDialog's wide dialog, `--tm-dialog-wide` at most.
    Refine,
    /// `.tm-refine-head`: the muted "Done when" and "Proven by" over RefineDialog's checks.
    RefineHead,
    /// `.tm-refine-none`: "No checks yet", muted, in place of RefineDialog's checks.
    RefineNone,
    /// `.tm-issue-head`: IssuePane's head, its padding and the quiet rule under it.
    IssueHead,
    /// `.tm-issue-scroll`: the padding of the area under IssuePane's head that scrolls.
    IssueScroll,
    /// Blueprint's `.bp6-text-muted` (`Classes.TEXT_MUTED`): muted text, such as the label
    /// before a second control in a page's head.
    TextMuted,
    /// `.tm-problems-head`: the padding around ProblemList's heading.
    ProblemsHead,
    /// `.tm-problems-title`: ProblemList's icon and title on one line.
    ProblemsTitle,
    /// `.tm-decisions-deadline`: "Overturn before merge" over an issue's decisions when every
    /// open one shares it, in the small muted text with a step under it. No look is measured, so
    /// it follows its rule in `temet.css`.
    DecisionsDeadline,
    /// `.tm-card-head`: an IssueCard's key and actions button on one line.
    CardHead,
    /// `.tm-card-head .tm-mono`: the card's key in the code face.
    CardKey,
    /// `.tm-card-menu`: the actions button, at the head's right end.
    CardMenu,
    /// `.tm-card-title`: the title, up to three lines, then an ellipsis.
    CardTitle,
    /// `.tm-card-foot`: the agents and open decisions, then how long ago it changed at the right.
    CardFoot,
    /// `.tm-card-agents`: the agents' tags and the open decisions, wrapping.
    CardAgents,
    /// `.tm-card-muted`: "11 decisions" and "Drop to assign", in the quiet text.
    CardMuted,
    /// `.tm-card-muted.tm-card-updated`: how long ago it changed, at the foot's right end.
    CardUpdated,
    /// `.tm-board-head`: a StageBoard column's head, its StageTag, on the page's ground over an
    /// edge.
    BoardHead,
    /// `.tm-board-head-empty`: the head of a stage with no issue, its icon in the middle.
    BoardHeadEmpty,
    /// `.tm-board-icon`: an empty stage's icon, muted.
    BoardIcon,
    /// `.tm-board-count`: a closed lane's count at one stage, muted.
    BoardCount,
    /// `.tm-board-head .tm-issue-count`: how many issues a column holds, muted, after its
    /// StageTag.
    BoardHeadCount,
    /// `.tm-board-lane`: a lane's head, across every column, over a quiet rule.
    BoardLane,
    /// `.tm-board-lane-label`: the lane's plus or minus, title and note, kept at the board's left
    /// edge while it scrolls sideways.
    BoardLaneLabel,
    /// `.tm-disclosure-head` on a Button: a lane's plus or minus and title, in bold.
    DisclosureHead,
    /// `.tm-board-lane-note`: "5 issues · 11 decisions on 3 issues · no group takes it", muted.
    BoardLaneNote,
    /// `.tm-board-cell`: a lane's cards at one stage.
    BoardCell,
    /// `.tm-board-cell-empty`: a cell of a stage with no issue in any lane.
    BoardCellEmpty,
    /// `.tm-board-cell-ready`: a cell a dragged card can be dropped on.
    BoardCellReady,
    /// `.tm-board-cell-over`: the cell under the pointer that takes the dragged card.
    BoardCellOver,
    /// `.tm-menu-name` on a MenuItem's text: an agent's name stays on one line, and the menu
    /// widens to it.
    MenuName,
    /// `.tm-issue-decisions`: how many of an issue's decisions are open, small and muted under
    /// its title.
    IssueDecisions,
    /// `.tm-hold-label`: "Daemon", muted, before HoldControl's state.
    HoldLabel,
    /// `.tm-hold-held` on AttentionText: the Pause icon and how long the daemon has held.
    HoldHeld,
    /// `.tm-hold-failed`: the Error icon and "Not held" or "Not resumed", in the danger colour.
    HoldFailed,
    /// `.tm-attention` on a small outlined Button: drawn as AttentionButton, its text, icon and
    /// border in the attention colour, such as HoldControl's Resume.
    Attention,
}

/// A plain button of a part's own markup with a class, as SideNav's rows are `<button
/// className="...">`: clickable, its ground the hover surface under the pointer. `id` is its
/// identity in the window, and the name a test finds it by.
pub fn pressable(class: Class, id: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let id: SharedString = id.into();
    let selector = id.to_string();
    let hover = colour::hover(cx);
    apply(div(), class, cx)
        .id(ElementId::Name(id))
        .debug_selector(|| selector)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

/// A plain element with a class, as the design system's composites write `<span
/// className="...">`. Its children are added with `child`.
pub fn classed(class: Class, cx: &App) -> Div {
    apply(div(), class, cx)
}

/// The class's look and rules on any element.
pub(crate) fn apply<E: Styled>(el: E, class: Class, cx: &App) -> E {
    let rest = State::Rest;
    match class {
        // `.tm-mono` sets the face and size only; the colour is the text's around it.
        Class::Mono => el
            .text_size(look::get(cx, "AppShell", "tm-mono tm-props-item", rest).font_size)
            .font_family(text::code_family(cx)),
        Class::IssueKey => {
            let key = look::get(cx, "IssueTable", "tm-issue-key tm-issues tm-mono", rest);
            padded(type_of(el, &key), &key)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
        }
        Class::IssueTitle => type_of(
            el,
            &look::get(cx, "IssueTable", "tm-issue-title tm-issues", rest),
        )
        .line_clamp(2)
        .text_ellipsis(),
        Class::IssueQuiet => {
            let quiet = look::get(cx, "IssueTable", "tm-issue-quiet tm-issues", rest);
            padded(type_of(el, &quiet), &quiet)
        }
        // The export has no look for it yet: the muted role, and a compact section card's
        // padding (`.bp6-section.bp6-compact .bp6-section-card.bp6-padded`).
        Class::NoIssues => el
            .text_color(colour::muted(cx))
            .p(size::section_pad(cx, true)),
        Class::IssueGroup => el.flex().items_center().gap(space::s4(cx)),
        Class::IssuesStatus => el
            .mt(-space::s1(cx))
            .mb(-space::s1(cx))
            .font_weight(look::get(cx, "HTMLTable", "th: compact interactive", rest).font_weight),
        // Measured nowhere: `font-weight: default; color: muted`.
        Class::IssueCount => el
            .font_weight(text::normal_weight(cx))
            .text_color(colour::muted(cx)),
        Class::GroupsHead => {
            let head = look::get(cx, "GroupList", "tm-groups-group tm-groups-head", rest);
            box_of(type_of(el, &head), &head)
                .flex()
                .justify_between()
                .items_start()
                .gap(space::s4(cx))
        }
        Class::GroupsName => {
            let name = look::get(cx, "GroupList", "tm-groups-head tm-groups-name", rest);
            type_of(el, &name)
                .line_height(name.height)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
        }
        Class::GroupsNote => {
            let name = look::get(cx, "GroupList", "tm-groups-head tm-groups-name", rest);
            let note = look::get(cx, "GroupList", "tm-groups-head tm-groups-note", rest);
            type_of(el, &note)
                .flex_none()
                .line_height(note.height)
                .mt(to_baseline(cx, &name, &note))
        }
        Class::ListTitle => {
            let title = look::get(
                cx,
                "GroupList",
                "tm-heading tm-heading-section tm-list-title",
                rest,
            );
            el.pl(title.padding.left).pr(title.padding.right)
        }
        Class::PageheadMuted => type_of(
            el,
            &look::get(cx, "PageHeader", "tm-pagehead-fact tm-pagehead-muted", rest),
        ),
        Class::PageheadIcon => el.flex().text_color(
            look::get(cx, "PageHeader", "tm-pagehead-fact tm-pagehead-muted", rest).text,
        ),
        Class::NeedsHead => padded(
            el,
            &look::get(cx, "NeedsYou", "tm-cut-body tm-needs-head", rest),
        ),
        Class::NeedsTitle => {
            // An inline-flex box one line of its own tall, at the top of the heading's taller
            // line, with the bell centred beside the words.
            let title = look::get(
                cx,
                "NeedsYou",
                "tm-attention-text tm-heading-text tm-needs-title",
                rest,
            );
            // The words take the line a browser would draw them on; the box keeps the title's
            // line, so the bell stays centred in it.
            type_of(el, &title)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .h(title.height)
                .line_height(browser_line(cx, title.font_size, title.height))
        }
        // `.tm-decision-issue { font-family: var(--bp-typography-family-mono) }`.
        Class::DecisionIssue => type_of(
            el,
            &look::get(cx, "DecisionRow", "tm-decision-issue tm-row-meta", rest),
        )
        .font_family(text::code_family(cx)),
        Class::DecisionDone => type_of(
            el,
            &look::get(cx, "DecisionRow", "tm-decision-done tm-row-end", rest),
        ),
        // `.tm-decision-deadline { color: muted }`; in the meta line it takes the meta's size.
        Class::DecisionDeadline => el.text_color(colour::muted(cx)),
        Class::RoundHead => padded(
            el,
            &look::get(
                cx,
                "ReviewRounds",
                "tm-round-head tm-rounds tm-row tm-row-compact",
                rest,
            ),
        ),
        Class::CheckClamp => el.line_clamp(CHECK_LINES).text_ellipsis(),
        Class::IssueHead => {
            let head = look::get(cx, "IssuePane", "tm-issue-head tm-issue-pane", rest);
            box_of(el, &head)
        }
        Class::IssueScroll => padded(
            el,
            &look::get(
                cx,
                "IssuePane",
                "tm-issue-pane tm-issue-scroll tm-issue-stack",
                rest,
            ),
        ),
        Class::TextMuted => el.text_color(colour::muted(cx)),
        Class::ProblemsHead => padded(
            el,
            &look::get(cx, "ProblemList", "tm-cut-body tm-problems-head", rest),
        ),
        Class::DecisionsDeadline => el
            .pb(space::s3(cx))
            .text_size(text::small(cx))
            .text_color(colour::muted(cx)),
        Class::ProblemsTitle => {
            let title = look::get(cx, "ProblemList", "tm-heading-text tm-problems-title", rest);
            type_of(el, &title)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .h(title.height)
                .line_height(browser_line(cx, title.font_size, title.height))
        }
        Class::CheckToggleNone => el.invisible(),
        Class::CardHead => {
            let head = look::get(cx, "IssueCard", "tm-card tm-card-head", rest);
            type_of(el, &head)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .min_h(size::row_side(cx))
        }
        Class::CardKey => {
            let key = look::get(cx, "IssueCard", "tm-card-head tm-mono", rest);
            type_of(el, &key)
                .font_family(text::code_family(cx))
                .line_height(key.height)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
        }
        Class::CardMenu => el.ml_auto(),
        Class::CardTitle => type_of(
            el,
            &look::get(cx, "IssueCard", "tm-card tm-card-title", rest),
        )
        .line_clamp(3)
        .text_ellipsis(),
        Class::CardFoot => el
            .flex()
            .flex_wrap()
            .items_end()
            .gap_y(space::s2(cx))
            .gap_x(space::s3(cx)),
        Class::CardAgents => el
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::s2(cx))
            .min_w_0()
            .max_w_full(),
        Class::CardMuted => {
            let muted = look::get(
                cx,
                "IssueCard",
                "tm-card-foot tm-card-muted tm-card-updated",
                rest,
            );
            type_of(el, &muted).line_height(muted.height)
        }
        Class::CardUpdated => {
            let muted = look::get(
                cx,
                "IssueCard",
                "tm-card-foot tm-card-muted tm-card-updated",
                rest,
            );
            type_of(el, &muted)
                .line_height(muted.height)
                .flex_none()
                .ml_auto()
                .whitespace_nowrap()
        }
        Class::BoardHead => {
            let head = look::get(cx, "StageBoard", "tm-board tm-board-head", rest);
            box_of(type_of(el, &head), &head)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .min_w_0()
        }
        Class::BoardHeadEmpty => el.justify_center(),
        Class::BoardIcon => el.flex().text_color(
            look::get(
                cx,
                "StageBoard",
                "tm-board-head tm-board-head-empty tm-board-icon",
                rest,
            )
            .text,
        ),
        Class::BoardCount => {
            let count = look::get(cx, "StageBoard", "tm-board-cell tm-board-count", rest);
            type_of(el, &count).line_height(count.height)
        }
        Class::BoardLane => {
            let lane = look::get(cx, "StageBoard", "tm-board tm-board-lane", rest);
            box_of(type_of(el, &lane), &lane)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .mt(space::s4(cx))
        }
        Class::BoardLaneLabel => {
            let label = look::get(cx, "StageBoard", "tm-board-lane tm-board-lane-label", rest);
            type_of(el, &label)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .h(label.height)
        }
        Class::BoardHeadCount => {
            let count = look::get(cx, "StageBoard", "tm-board-head tm-issue-count", rest);
            type_of(el, &count).line_height(count.height)
        }
        Class::DisclosureHead => {
            let head = look::get(
                cx,
                "StageBoard",
                "minimal tm-board-lane-label tm-disclosure-head",
                rest,
            );
            el.font_weight(head.font_weight).text_color(head.text)
        }
        Class::BoardLaneNote => {
            let note = look::get(
                cx,
                "StageBoard",
                "tm-board-lane-label tm-board-lane-note",
                rest,
            );
            type_of(el, &note)
                .line_height(note.height)
                .whitespace_nowrap()
        }
        Class::BoardCell => {
            let cell = look::get(cx, "StageBoard", "tm-board tm-board-cell", rest);
            box_of(el, &cell)
                .flex()
                .flex_col()
                .gap(space::s3(cx))
                .min_w_0()
                .min_h(size::row_side(cx))
        }
        Class::BoardCellEmpty => el.items_center(),
        // `box-shadow: inset 0 0 0 1px var(--tm-edge-quiet)`: a card's edge, in the quiet colour.
        Class::BoardCellReady => edge_in(el, colour::edge_quiet(cx), cx),
        // `background: var(--tm-selected-fill); box-shadow: inset 0 0 0 1px
        // var(--tm-selected-line)`.
        Class::BoardCellOver => {
            edge_in(el, colour::selected_line(cx), cx).bg(colour::selected_fill(cx))
        }
        Class::MenuName => el.whitespace_nowrap(),
        // Measured nowhere: `.tm-issue-decisions { font-size: --tm-text-small; color: muted }`.
        Class::IssueDecisions => el.text_size(text::small(cx)).text_color(colour::muted(cx)),
        Class::HoldLabel => el.text_color(colour::muted(cx)),
        Class::HoldHeld => el.flex().items_center().gap(space::s2(cx)),
        Class::HoldFailed => el
            .flex()
            .items_center()
            .gap(space::s2(cx))
            .text_color(colour::intent_text(cx, Intent::Danger)),
        Class::RefineHead => {
            let head = look::get(
                cx,
                "RefineDialog",
                ".tm-refine [class*='tm-']: tm-refine-checks tm-refine-head",
                rest,
            );
            padded(type_of(el, &head), &head)
        }
        // Measured nowhere: `.tm-refine-none { padding: var(--tm-space-3) 0; color: muted }`.
        Class::RefineNone => el.text_color(colour::muted(cx)).py(space::s3(cx)),
        // Dialog sizes itself for `Refine`, from the window's width.
        Class::Issues
        | Class::GroupsEmpty
        | Class::GroupsGroup
        | Class::NeedsHeading
        | Class::Refine
        | Class::Attention => el,
    }
}
