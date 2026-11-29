---
session_id:
  - 7d0707d6-9b74-4137-9184-72c6591eeaed
  - fec79389-b50c-4e28-8f21-c56c628a5232
---

# temet-work's UI parts

This document lists every part temet-work's desktop app is drawn from, in layers, and maps each
one to its part in the design system. It also gives the rule for adding a part. Read it before
you change anything the app draws.

The design system is `@temet-ai/design`: Blueprint 6 in the temet theme, plus temet's own parts,
documented in its Storybook. Look a part up there (the `temet-design` MCP tools `docs-list`,
`docs-show` and `docs-show-story`) before you use it, and use only the props it documents.
Its rules are in its Storybook under Start/Rules.

## The layers

| Layer | Holds | Built from | In temet-work |
|---|---|---|---|
| Base items | colour, type, spacing, sizes, shape, icons, motion | the design system's tokens | `temet-work-style`, generated |
| Components | one control or container each: Button, Tag, StatusTag, CutPanel, AppShell | base items and smaller components | `app/src/components/` |
| Composites | a working piece of a screen: SideNav, PageHeader, IssueTable, IssuePane | components and smaller composites | `app/src/composites/` |
| Pages | a screen | composites and components | `app/src/pages/` |

The front-end crate is `app/`, a Cargo workspace of its own like `spikes/gpui-shell`, the
spike it grows from, so that building the main workspace does not compile its UI library. It
may depend on `temet-work-core` and `temet-work-style` and on no other crate here, and it is the
only crate that may use a UI library (`tests/parts.rs`). Each part is one file named after it:
StatusTag is `app/src/components/status_tag.rs`, declaring `pub struct StatusTag`. The theme
module, `app/src/theme.rs`, is the one file that reads `temet-work-style`. Every other file
outside the layer folders is plumbing and draws nothing: `app/src/daemon.rs` reads the
daemon's view as it changes (`watch`, one connection) into an entity the window observes and sends the person's commands,
such as RefineDialog's `refine`, over the same socket, and `app/src/view_map.rs` maps
that view into the Project page's props; the page's notice about the daemon (no answer, a stale
view) is a Callout.

These rules hold the layers in place:

- A part uses only its own layer and the layers below it. Within a layer a part may hold a
  smaller one (StatusTag holds a Tag, NeedsYou holds DecisionRows), never in a cycle.
- Components are the only parts that read colour, type, shape and motion: the theme module's
  `colour`, `text`, `shape` and `motion` values. A composite arranges components and reads only
  its `space` and `size` values. A page sets no value at all and draws nothing of its own.
- No colour, size or shape is written inline. Every value is a token from `temet-work-style`,
  and the front-end crate's theme module is the one place that turns tokens into GPUI values.
- A part has the same name and the same variants as its part in the design system. In Rust the
  name is the same type name, each prop is a method with the same name in snake case, and each
  value is the same word: `StatusTag::new(Status::InProgress).size(Size::Large)`,
  `CutPanel::new().attention(true).build_up(true)`.
- A part that is not in the design system does not go in the app. A part marked gap below
  waits until the design system has it.
- Use only the props the design system documents or its stories show. Where a part has no
  props listing, its stories' props are the whole set.

## Adding a part

1. Look for the part in this map and in the design system. Use the part that does the job, or
   compose it from parts that exist.
2. Only when nothing composes to it, define it: its name, what it is for, its props and their
   values, the parts it is built from (in lower layers, or smaller parts of its own) and a story with
   temet-work's objects in it (issues, agents, machines, milestones).
3. Send the definition to the design system's maintainers, who work in `ui/` of
   `temet-ai/temet-design`. It is agreed with them and lands there with its story first.
4. Build it in temet-work with the same name and variants, from the parts the definition names.
5. Add it to this map in the same commit.

A new variant of an existing part goes the same way.

## Base items

`scripts/sync-tokens` reads the design system's token export, `dist/tokens.json`, which its
`npm run build` writes, and writes `crates/style/src/tokens.rs` and the faces in
`app/assets/fonts/`; nobody edits those by hand. It refuses a design system with uncommitted
changes, a commit that is not pushed, or an export built from another commit, and `tokens.rs`
names the commit it came from. Each theme is one `Tokens` value, `DARK` or `LIGHT`, with a field
per token named after it: `--tm-edge-quiet` is `tm_edge_quiet`. Both themes set the same tokens,
or the sync fails. A theme also holds its parts' looks: each part, variant and state as the
design system's stories draw it, measured by its build. `tokens.rs` also holds the status and
stage maps, the design system's part list, the tokens a user may change (`SETTINGS`), the
font files and the movements (`MOVEMENTS`, from the export's `motion`).

Each value in `tokens.rs` is a theme's default. The user picks the theme and can change the
tokens in `SETTINGS`, the attention colour and the accent (not built yet).
`theme::apply` puts a theme in force; the parts read its values through the theme module's
`colour`, `text`, `shape`, `motion`, `space` and `size` functions, each named for a role on the
design system's Theme pages. Nothing in the app bakes a token's value in.

| Item | Design system source | Values |
|---|---|---|
| Surfaces | `--tm-surface-page`, `-panel` (side columns, panels), `-hover`, `-raised` (menus, popovers, pressed), `-toast`, `-tooltip` | plum-tinted greys in the dark theme, light plum in the light one |
| Edges | `--tm-edge` (panel borders, column rules), `--tm-edge-quiet` (rules between rows), `--bp-surface-border-color-default`, `-strong` | white at 8 to 24% |
| Text | `--bp-typography-color-default-rest`, `-muted`, `-default-disabled` | |
| Accent | `--tm-accent-1` to `-6`, which Blueprint's blue ramp reads: `--bp-intent-primary-rest` (`--tm-accent-3`, fills), `--bp-typography-color-primary-rest` (text), `--bp-emphasis-focus-color` (focus ring) | a setting: deep violet by default (`#5B21B6` as a fill), magenta as the design system's other choice |
| Intents | `--bp-intent-{success,warning,danger}-{rest,hover,active}` and `--bp-typography-color-{success,warning,danger}-rest` | success blue, warning yellow, danger red |
| Attention | `--tm-attention` | a theme setting the user can change |
| Selected row | `--tm-selected-fill`, `--tm-selected-line` | accent wash, accent line |
| Hue edge | `--tm-here-1` to `-6`, `--tm-here-width` | the six colours and the width of the edge on the one panel the person is in (CutPanel's `here`) |
| Type | `--tm-font-text`, `--tm-font-figure`, `--tm-font-code`; `--tm-text-page`, `-pane`, `-section`, `-body`, `-small`, `-code`; `--tm-weight-heading`; Blueprint's `--bp-typography-*`, which read them | Archivo for text, Big Shoulders Display for figures, IBM Plex Mono for code, embedded in the app as TTF (`app/assets/fonts`) and registered at startup; controls and page text at 13 px, section titles at 14 px |
| Columns | `--tm-col-*`, `--tm-issue-col-*` (IssueTable, with `-milestone`), `--tm-needs-col-count`, `-cost`, `-deadline` (NeedsYou) | |
| Spacing and sizes | `--bp-surface-spacing` | |
| Shape | `--bp-surface-border-radius` (2 px), `--tm-cut` (8 px) | |
| Icons | `@blueprintjs/icons`, 16 and 20 px | SVG files embedded in the app |
| Motion | `--tm-d-*` durations, `--tm-ease-*` curves, `--tm-rise`, `--tm-slide`; the movements of the design system's motion plan (`docs/plans/motion.md`, `MOVEMENTS` in `ui/src/motion/movements.ts`) | the hue edge drifts one way over `--tm-d-drift` (16 s) at `--tm-ease-linear` and back, and stays still under reduced motion. `scripts/sync-tokens` writes the export's `motion` into `tokens.rs` as `MOVEMENTS`: each movement's steps (what moves, from and to which values, duration, curve, delay, stagger) and its rule under reduced motion, every token resolved. `app/src/components/motion/` plays the ones the window uses and takes every number from that table: travel (an item that changes place moves from where it was drawn, the one the person moved on `--tm-d-panel` over the others, the rest on `--tm-d-small`, an item new to the layout opening downward once they have made room), leave (closing upward to its top edge before the layout changes), join (drawing in from its left edge), tick (a value rising out of its box as the new one rises in) and a size easing to a new value. A movement that starts during another goes on from where things are drawn, and what a click changes is in force at once. Under reduced motion each does what its rule says: what appears or leaves fades, and a change of place or size is at once |
| Status words | StatusTag's map: each status's word, icon and intent | 9 statuses |
| Stages | StageTag's map: each stage's icon | the daemon's 11 stages, in its order |

## Components

Each row is a design-system part temet-work uses or will need. The GPUI basis is the
gpui-component 0.11 module a part is drawn with, where one fits; the look still comes from the
tokens.

Some composites in the design system style their own markup with a class of their own, such as
GroupList's group head (`tm-groups-head`) or IssueTable's key cell (`tm-mono tm-issue-key`). A
composite here reads no colour or type, so `app/src/components/mod.rs` holds these classes as
`Class`, and the component layer draws them: `classed(Class::GroupsHead, cx)` for plain markup,
or `class_name(Class::Issues)` on a component, as the design system passes `className`, or
`spans` for a paragraph with a classed run such as `Proven by <span className="tm-mono">`. Each
class resolves to the look the design system measured for an element with that class, such as
GroupList `tm-groups-head`; a class with no measured look follows its rule in `temet.css` or
`blueprint-overrides.css`.

Where the radar page and a part's own stories draw a part differently, the window follows the
radar page, because the page is the screen the window reproduces. The Alert asks with the primary
intent and no icon, and the Toast has the Notifications icon and no intent; the page closes a
toast after 5000 ms, and no motion token holds that duration yet, so the window's toast stays until
it is closed. The Project page draws no Alert now, since it sends no overturn until temet-work#238. A person's request the daemon refuses, or that gets no reply, shows in a Toast with the danger intent and the WarningSign icon.

| Part | Design system id | Variants temet-work uses | GPUI basis |
|---|---|---|---|
| AppShell | `temet-appshell` | regions: nav bar, main area, side pane, optional top bar; `sideOver`, the pane over the right of the main column, where only a wide child (StageBoard) runs under it (`wide_child`); a side holding IssuePane neither pads nor scrolls and ends where the pane ends, no taller than the window, with an edge under it (`side_fit`, `.tm-shell-pane:has(.tm-issue-pane)`); `nav_width`, the left column at the width the person dragged its edge to, between `--tm-col-left-min` and `--tm-col-left-max`, folding to the rail (`nav_collapsed`, `--tm-col-rail`) when let go under the midpoint between rail and min; `status`, a status row under the columns | |
| Icon | `blueprint-icon` | 16, 20 px; `intent`, as ProblemList draws its icon in the danger colour | `icon` |
| Button | `blueprint-button` | `variant` solid, minimal, outlined; `intent` none, primary; `size` small, medium; `icon`; `loading`; `disabled`. Only the primary solid button was measured disabled; the others follow Blueprint's `.bp6-button:disabled` rules. A loading button draws Blueprint's spinner standing still | `button` |
| AttentionButton | `temet-attentionbutton` | `size` small; `loading`, drawn as a disabled small outlined Button with its spinner | `button` |
| AttentionText | `temet-attentionbutton` (subcomponent) | | `label` |
| Tag | `temet-tag` | `minimal`; `intent` none, primary, success, warning, danger; `icon`; `interactive`. Story: Intents. In the dark theme the warning and danger tags are outlined in their colour with no wash; in the light theme the warning tag is a neutral tag and the danger tag keeps its red wash, as the design system measured them | `tag` |
| StatusTag | `temet-statustag` | `status` (9); `size` medium, large; own word | Tag and Icon |
| StatusBar | `temet-statusbar` | the window's status row: its items in one line, quiet text, under the columns | |
| StageTag | `temet-stagetag` | `stage` (11: new, refining, ready, working, in review, fixing, with arbiter, merging, deploying, verifying, done); `round`, shown after in review, fixing and with arbiter ("fixing, round 1"). Stories: All Stages, With Round. The window maps each of the view's stage words to the stage of the same name (`app/src/view_map.rs`) | Tag and Icon |
| KeyComboTag | `blueprint-keycombotag` | | `kbd` |
| Tooltip | `blueprint-tooltip` | `compact`; `placement` | `tooltip` |
| ProgressBar | `blueprint-progressbar` | `intent` primary; `stripes` off; `animate` off | `progress` |
| Spinner | `blueprint-spinner` | in a loading Button only, standing still: no motion token holds Blueprint's 500 ms turn | `canvas` |
| Divider | `blueprint-divider` | | `separator` |
| InputGroup | `temet-inputgroup` | `leftIcon` (search); `size` small, medium; `intent` danger; `fill`; `disabled`. Stories: Labelled, Small, Disabled. Its box is the measured look; gpui-component's single-line input, without its own box, edits the text, held under the field's id | `input` (Input) |
| TextArea | `blueprint-textarea` | `fill`; `autoResize`; `disabled`; the code face with `className` `Mono` (`.tm-refine-row textarea.tm-mono`). Story: Auto Resize. Its box is the measured `fill` look at rest and in focus; disabled it takes the disabled InputGroup's look, which Blueprint draws with the same rules | `input` (Textarea) |
| HTMLSelect | `blueprint-htmlselect` | | `select` |
| Switch | `blueprint-switch` | | `switch` |
| Checkbox | `blueprint-checkbox` | | `checkbox` |
| SegmentedControl | `blueprint-segmentedcontrol` | `intent` primary; `size` small | `button` (ToggleGroup) |
| Tabs, Tab | `blueprint-tabs` | `renderActiveTabPanelOnly`; Tab `tagContent`, a count in a minimal Tag, primary while its tab is open | `tab` |
| Menu, MenuItem, MenuDivider | `blueprint-menu` | MenuItem `icon`, `text`, `label` (muted text at the right), children as a submenu with its caret, opened by a click and to the item's left, since the pane that holds IssueActions is at the window's right edge. No look is measured for a menu: it is the raised surface with the overlay edge measured on the Dialog, padded and sized by Blueprint's rules in spacing steps. MenuDivider is a rule between groups, as IssueActions puts one between Refine and Move to | |
| Navbar, NavbarGroup, NavbarHeading, NavbarDivider | `blueprint-navbar` | NavbarGroup `align` right | `title_bar` |
| Popover | `blueprint-popover` | `placement` bottom-end; `isOpen` and `onInteraction`, so the page holds whether it is open; no arrow, one menu padding from its target. A press outside it asks to close it | |
| ContextMenu | `blueprint-contextmenu` | | `menu` |
| Alert | `blueprint-alert` | `intent` primary; `cancelButtonText`, `confirmButtonText` | `dialog` |
| Dialog | `blueprint-dialog` | `title`; `icon`; `className` `Refine` (`.tm-refine`, `--tm-dialog-wide`); the footer's `actions`, as `DialogFooter` takes them. Closes on its close button, Escape and a click on the backdrop | |
| FormGroup | `blueprint-formgroup` | `label`. No measured look: Blueprint's `.bp6-form-group` and `label.bp6-label` rules | |
| RadioGroup, Radio | `blueprint-radiogroup` | `label`; `inline`; `disabled`; `selectedValue`. Stories: Options, Inline, Disabled. No measured look: the circle, its accent fill and dot follow Blueprint's `.bp6-control.bp6-radio` rules with the theme's tokens | |
| Toast, OverlayToaster | `blueprint-toast` | `icon`; `position` bottom-right; no `timeout` (no duration token) | `notification` |
| Callout | `blueprint-callout` | `intent`; `compact`, padded by Blueprint's `.bp6-callout.bp6-compact` rules | `alert` |
| NonIdealState | `blueprint-nonidealstate` | | `empty` |
| Omnibar | `blueprint-omnibar` | | `command` |
| HTMLTable | `blueprint-htmltable` | `compact`; `interactive` | `table`, `virtual_list` |
| TableRow | `temet-tablerow` | `selected`; a row with a click handler takes the focus, by Tab or a click, and Enter or Space clicks it (`tabIndex={0}`) | `table` |
| Section, SectionCard | `temet-section` | `compact`; `elevation` 0; `headingLevel`; `rightElement`; `padded` off | |
| CutPanel | `temet-cutpanel` | `attention`; `here`, the moving hue edge on the one panel the person is in, which `attention` overrides; `padded`; `buildUp`. Stories: Padded, Attention, Here, Here With Attention, Machines With One Here | |
| Disclosure | `temet-disclosure` | `defaultOpen`; `rightElement` | `collapsible` |
| PlusMinusTree | `temet-plusminustree` | `defaultExpanded`; node `secondaryLabel` | `tree` |
| Heading | `temet-heading` | page title 20 px, pane title 16 px, section title 14 px with a muted note at the right | |
| PropertyList | `temet-propertylist` | label and value pairs, labels muted in a fixed column; a value may be a set (`tm-props-set`) or links, as the radar page writes `<a>` (Blueprint's link colour, underlined under the pointer, the code face for an issue key) | `description_list` |
| Meter | `temet-meter` | name and value on one line, ProgressBar under them | |
| ListRow | `temet-listrow` | a row outside a table with a quiet rule above: title, muted meta line, muted detail line, an end element | |
| TerminalView | gap | an agent's terminal screen, read only, in the mono face | |

## Composites

| Part | What it is | Built from | Design system |
|---|---|---|---|
| SideNav | the nav bar, which holds only projects, their groups and agents, as Herdr lays it out: areas as CutPanels, `here` on the one holding the shown project (off while the issue pane is open); a project row with its tile (`tile_text`: the shortest of first letter, first letters of two words, first two letters that no other project shares), its colour by place down the column (n mod 4 + 1), its name in capitals in the code face, a rule, and the count of what waits on a person with the Notifications icon; the shown project in the selected wash; under it its groups (name, milestones muted) joined by a bracket in the project colour, each with its agents: name, the issue it is on, its state when not running, and "Stopped by you" or "Not stopped"; plus and minus fold an area or a project; `collapsed`, the rail of tiles; `draggable_agents`, an agent row dragged onto an IssueCard assigns it. Stories: Projects, Folded Project, Folded Area, No Areas, Colours, Rail, In App Shell | CutPanel, Button, Tooltip, Icon, AttentionText | `temet-sidenav` |
| TopBar | across the window: the app's sections and search; needed once the app has a second section, such as settings (`docs/settings.md`) | Navbar, NavbarGroup, NavbarHeading, Button, InputGroup, Omnibar | `temet-topbar` |
| HoldControl | the daemon's hold; `inline`, its form in the status row: "Daemon", Running with Hold, or "Held for N min" (since when on hover) with Resume; Not answering with nothing to press; a failure as the Error icon and "Not held" or "Not resumed", the reason on hover. Hold and Resume send `hold` and `resume` | StatusTag, Button, AttentionText, Tooltip | `temet-holdcontrol` |
| GroupList | no longer on the Project page: SideNav lists each project's groups and agents. The left column's groups: each group's name and milestone, and its agents with role, machine and model, and status; `draggableAgents`, each agent row dragged onto an IssueCard to assign it | Heading, ListRow, StatusTag | `temet-grouplist` |
| MeterList | the left column's machines (build slots in use) and limits (use per window, when it resets); not on the Project page, whose view holds neither | Heading, Meter | `temet-meterlist` |
| PageHeader | the top of the main area: the project or area name, where its issues and code are, how many of its issues are done ("Done 91 issues", from the view's `done`, since the board's columns end at verifying), and the controls for the whole page in a row after `actionsLabel`, such as View and, on the list, a muted "Group by" (`Classes.TEXT_MUTED`, `Class::TextMuted`) and Group by | Heading, Icon, SegmentedControl, Button | `temet-pageheader` |
| NeedsYou | the decisions that wait on a person, costliest to undo first. The window keeps this form, from before the design system drew Needs you by issue; that redesign is temet-work#258 | CutPanel (`attention`, `buildUp`), AttentionText, DecisionRow | `temet-needsyou` |
| DecisionRow | one agent decision: who, when, the cost to undo, the agent's question with what it took, the other options and why (or what it weighed), the deadline and Overturn; Overturn opens a confirm in the row: the option to switch to, a reason, Cancel and Overturn, busy while sent, the failure above the buttons. Without a question, the short form: what it took as the title and the button at the right. Stories: Short, Overturn Ready, No Options, With Question, With Question Overturning, One Other Option, Sending, Not Sent, Sent | ListRow, Tag, PropertyList, Button, AttentionButton, RadioGroup, TextArea, Callout | `temet-decisionrow` |
| RefineDialog | an issue's title and its plan's checks, each a done-when and a proven-by in the code face, added and deleted in place; Save, and Save and send to refiner, both waiting for a title; closed unsaved by its close button, Escape and Cancel; while its `refine` is answered the buttons are busy and the fields take no edit, and a refusal's reason shows over the fields. Stories: Default, No Plan | Dialog, FormGroup, InputGroup, TextArea, Button, Callout | `temet-refinedialog` |
| IssueActions | what a person can do to an issue, as one menu. The design system's has Open, Refine, Move to, Assign and Unassign, each shown only when its handler is given; the daemon has commands for Refine (`temet-work refine`), Move to (`temet-work move`), Assign (`temet-work assign`) and Unassign (`temet-work unassign`), so the window gives those four, Refine first with a divider after it. Refine opens RefineDialog. Move to's submenu lists the stages the daemon says the issue may move to, each with its stage's icon and name (`move_to`), and a pick sends the move. Assign's submenu lists the agents the daemon says may be assigned to the issue (`assignable`) each with the issue it is on now or "free", and Unassign's the agents working on it, each with its machine and model, and a pick sends the command. Stop lists the issue's agents with their machine and model and sends `stop`; Start again, while a person's stop holds the issue, sends `start`. The pane's menu and a card's are built by one function, each for its own issue. Stories: In Pane, No Agents | Menu, MenuItem, MenuDivider, Icon | `temet-issueactions` |
| MilestonePanel | one milestone: name, done of total, due date, progress, and its issues; `note`, muted after the figures, such as "no group takes it". Stories: Default, Not Taken | CutPanel, Section, ProgressBar, IssueTable | `temet-milestonepanel` |
| IssueTable | issues as rows: key, title, stage, agent, updated; `showMilestone`, a Milestone column; `showAgent`; a narrow table leaves out Updated, a narrower one Agent too; optional group rows, stages from the furthest along, a stage's row with no count (StageCounts says it), a group's with its count; one set of column widths in every panel. Story: By Stage With Milestone | HTMLTable, TableRow, StageTag | `temet-issuetable` |
| IssuePane | the side pane for an issue: a head that stays put with a quiet rule under it (title, key, stage with its round, `actions` behind a button and, with `onClose`, a close button with the tooltip "Close (q)"; q closes it unless the focus is in a text field), then in its own scroll area the facts panel (CutPanel `here`) and tabs with their counts for its plan, pull request, review rounds and decisions; one of them alone has no tab row; `sharedDeadline`, which its decisions leave out. Stories: Decisions, Plan, Review, Pull Request, Facts Only, No Decisions, In The Shell | Heading, StageTag, Tabs, Tooltip, Popover, Button, CutPanel, PropertyList, CheckList, ReviewRounds, DecisionRow, StatusTag | `temet-issuepane` |
| CheckList | a plan's checks: for each, what is done when, what proves it and its status, if it has run. A done-when over three lines and a proven-by over two show their first lines; a click on the row opens it whole and another closes it, and its plus or minus, for the keyboard, shows on the row under the pointer and while it is open (`.tm-reveal`). Stories: Default, Failed And Timed, No Checks, Not Run Yet, Long Checks | ListRow, StatusTag, Button | `temet-checklist` |
| ReviewRounds | the review rounds of a pull request: each round's reviewer and verdict, its points and the author's reply; only a point in the other state than most of its round's says whether it is open or resolved | Disclosure, ListRow, StatusTag | `temet-reviewrounds` |
| ProblemList | what the daemon reports wrong now, above Needs you: a row each with what it is about, in the code face, and what is wrong; nothing when there is no problem. Its Send buttons come with temet-work#256. Story: Default | CutPanel, Heading, Icon, ListRow | `temet-problemlist` |
| StageCounts | no longer on the Project page: the board's column heads say their counts. Every stage in the daemon's order with how many issues are at it | | `temet-stagecounts` |
| IssueCard | an issue as a card on a StageBoard: its key, its title up to three lines, and in its foot the agents on it (for a board shown without the left column), its open decisions as one phrase in the quiet text ("11 decisions"), which ticks when the count changes, and how long ago it changed; `selected`, the selected wash with a line above and below; a click, Enter or Space opens it; `menu`, its actions behind a button at the top right, shown on the card under the pointer, on the selected card and while the menu is open, closed by a click on it, a press outside or an item that has done its work; `movable`, dragged to another stage; `onAgentDrop`, an agent dropped on it, "Drop to assign" in its foot while one is over it. An agent's tag joins the foot from its left edge and leaves back to it. Stories: Default, Quiet, Selected, With Menu | Tag, StatusTag, Button, Popover, IssueActions | `temet-issuecard` |
| StageBoard | issues as a board: a column per stage with its StageTag and how many issues it holds across the lanes, which ticks when a card moves (`.tm-issue-count`), a stage with no issue in any lane a narrow column with its icon and the tooltip "refining: no issues"; a lane per milestone, its plus or minus, name and note ("5 issues · 11 decisions on 3 issues · no group takes it" while closed) kept at the board's left edge while it scrolls sideways; a closed lane shows its count per stage; a cell past `limit` (4) shows "Show N more" and then "Show fewer"; a card dragged to another stage of its own lane calls `onMove`, the cells that take it outlined while it is dragged; an agent dropped on a card calls `onAssign`; every card has the same `menu`. The column heads stay at the top while the main column scrolls, drawn again over the cards. `pane_over`, the window's own: the pane lies over the board's right, so the board keeps its width and gains room after its columns as wide as the pane (`.tm-shell-over > .tm-shell-main > .tm-board`), and a selected card the pane would cover scrolls beside it, the board stopping only where a column starts, measured against where the pane comes to rest. It moves as the design system's board does: a moved card travels from where it was let go, or from its old cell, over the others, which make room; a column that gains its first card or loses its last eases to its width; a closing lane's cards and those Show fewer hides close upward, then what is below moves up; an opening lane's cards and those Show N more adds arrive once what is below has moved down. Stories: Default, Moving | IssueCard, Button, StageTag, Tooltip, Icon | `temet-stageboard` |
| AgentPane | the side pane for an agent: its role, state, terminal and decisions | Heading, StatusTag, TerminalView, DecisionRow | gap |

## Pages

| Page | What it shows | Built from | Design system |
|---|---|---|---|
| Project | one project, the one chosen in SideNav: SideNav alone on the left; the page head with Issues, Code and Done, View (Board, List) and, on the list, Group by; the daemon's problems; the issues as a StageBoard with the pane over its right, or as milestone panels, or one table grouped by stage or group; the selected issue on the right (`docs/objects.md`); the status row with HoldControl and how many agents run and work. Decisions live on their issue: a card's and a row's count, and the pane's Decisions tab; another project's row in SideNav counts those that wait on a person. A click on an agent opens its issue. The pane's actions send `move`, `assign`, `unassign`, `stop` and `start` and open RefineDialog, whose Save sends `refine`; each answer shows in a Toast, a refusal with the danger intent. On the board a card's drag sends `move`, an agent dragged from SideNav onto a card sends `assign`, and a card's menu is IssueActions for that card's issue; the page passes no overturn until #238 | AppShell, SideNav, StatusBar, HoldControl, PageHeader, SegmentedControl, ProblemList, StageBoard, IssueCard, IssueActions, MilestonePanel, IssueTable, IssuePane, RefineDialog, Callout, Toast | `pages-temet-work-radar` (RadarScreen) |
| Area | one area: its projects' milestones as a list, its tracker and code-host groups in the page header (`docs/areas.md`) | AppShell, SideNav, PageHeader, MilestonePanel | gap |
| Settings | the settings chain, global down to one task (`docs/settings.md`) | not defined yet | gap |
| Rules | rules with where they came from, their state and what measures them (`docs/objects.md`) | not defined yet | gap |

## Gaps in the design system

Each of these goes to the design system as a definition. When the part lands with its story,
its row above takes the part's id in place of "gap". `crates/style/src/tokens.rs` is synced from
the design system's main at 0f00af5.

- TerminalView and AgentPane, once temet-work sends their definitions.
- NonIdealState has no measured look in the token export, so the window shows a problem with no
  view as a Callout alone. The page would use NonIdealState once its look is measured.

## Checks

`temet-work-style`'s `review` module holds the UI review check, and its test
`crates/style/tests/review.rs` runs it over `app/src` and this map in every workspace test run.
The CI job `app` builds `app/` and runs its `cargo fmt --check`, clippy and tests on every pull
request, beside the main workspace's job. Run the app's tests locally with
`cd app && cargo nextest run`.

| Check | Where | State |
|---|---|---|
| The synced tokens keep the design system's rules in every theme: the accent, corners of 2 px at most, success in blue, no teal, cyan, brown or green | `temet-work-style` tests and a build-time assertion | built |
| Every part's measured look, in every variant, state and theme, keeps those rules too, and every theme measures the same parts | `temet-work-style` tests | built |
| Tokens and faces come from a pushed commit of the design system, and the export from that commit | `scripts/sync-tokens` refuses any other | built |
| Every one of gpui-component's colour slots takes a token, and none breaks the ban list | `app/src/theme.rs` tests | built |
| The app is a workspace of its own and depends on `temet-work-core` and `temet-work-style` only | `tests/parts.rs` | built |
| No colour, size, corner, border, shadow, weight, opacity or duration written as a literal anywhere in `app/src`, the theme module included | `review` | built |
| Only the theme module reads `temet-work-style` | `review` | built |
| Each file in `app/src/components/`, `composites/` and `pages/` has a row in this map with a design-system id, in its layer's table, and declares a type with the part's name | `review` | built |
| A part uses no layer above its own; a composite sets no colour, type, shape or motion and uses the UI library only through components; a page and the plumbing draw nothing of their own | `review` | built |
| Every design-system id in this map is in the design system's part list, and each component and composite has that part's name | `review`, against `tokens::PARTS` | built |
| Every `look::get` the app makes names a look both themes measured | `app/src/theme.rs` tests | built |
| The window as the design system draws it: each theme at 1440, 1280 and 1700 px wide, each tab of the issue pane, the issues grouped by stage and by group, and nothing waiting on the person, drawn offscreen with GPUI's headless renderer, with no window or compositor, beside the design system's story shots; the board's stories also at 1214 and 1755 px (`page-pages-temet-work-radar--board-dark-1214`) | `cargo run --example shots --features shots -- DIR` in `app/` | built; compared by eye |
| StageTag, Tag, CheckList, CutPanel, TextArea, InputGroup, RadioGroup, RefineDialog, DecisionRow, IssueCard and StageBoard as their stories draw them, in each theme at 1440 px: the `part-` shots, named after each story's id (`part-temet-stagetag--all-stages-dark`) | the same command | built; compared by eye |
