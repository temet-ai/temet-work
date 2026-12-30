# temet-work's window: its parts and rules

The window is designed here, in `app/src/`, and nowhere else: the code is the design. This
document gives the rules the window follows, how its parts are built up, and a map of every part.
Read it before you change anything the window draws.

## Rules

These rules are for temet-work's own window. temet-work puts no design rule on the projects it
runs, and no rule is written into its Rust (temet-work#266). The right column names the part or
token that applies each rule; use it instead of drawing the thing again.

### Parts

| Rule | How |
|---|---|
| Every control and table comes from the components: no button, field, select or table drawn by hand in a composite or a page. | Button, InputGroup, TextArea, HTMLTable and the rest in `app/src/components/`. |
| Panels and cards have cut corners at top left and bottom right, the border following the cut. | CutPanel, around a Section, a card or padded content. |
| A panel has a coloured edge only for the item the person is in (the shown space, the current machine), and only one panel on screen has it. A row never has it: the open project in SideNav takes the selected wash. Hover, a selected choice and a status never get a coloured edge. | CutPanel with `here`: a slowly moving hue edge, still under reduced motion. The attention border is the one other coloured edge. |
| No chevrons to open and close. | PlusMinusTree, FoldToggle and Button's `disclosure` use plus and minus. Section has no `collapsible`. |
| A selected row is an accent wash with a line above and below, never a coloured left border. | TableRow, PlusMinusTree. |
| No pills. Tags, buttons, switches, inputs and progress bars take the theme's corner radius. | Tag has no `round`. |
| Movement comes from the movements in `tokens.rs`, with the `--tm-d-*` durations and `--tm-ease-*` curves. | `app/src/components/motion/`. |

A caret on a menu item with a submenu, or on a select button, marks a submenu or a list that
opens below; it stays.

SideNav follows Herdr's Raster sidebar. Its area cards, rows and tiles use the
`--tm-nav-*-radius` tokens for rounded corners.

### Colour

| Rule | How |
|---|---|
| No colour, background, font, text size, corner radius or shadow of your own. Layout spacing between parts is yours. | The theme module's values, which the components already read; `--tm-surface-*` for a surface. Blueprint's extended colours (turquoise, cerulean, sepia and the rest) count as your own. The one set a component may use besides the intents and the accent is the stage colours and `--tm-done` (see Stage colours and moving marks). |
| The accent marks the primary action, progress, selection and focus. | The primary intent. |
| Meaning comes from an intent: success, warning or danger. | The `intent` prop. |
| A state is shown by a mark alone, with its word in a tooltip: the mark's shape says the state and its colour says the stage, so neither relies on colour. | StateMark for an agent's state; StatusTag where a status needs its word on screen, such as a check's result. No coloured dot, coloured word or coloured tag on its own. |
| The attention colour goes on labels, borders and buttons, never as a fill behind content. | AttentionText, AttentionButton, CutPanel with `attention`. |

### Text and icons

| Rule | How |
|---|---|
| No decorative glyphs. Every icon names a stage, a status, an action or a kind of thing. | Blueprint's icons, chosen for meaning; StageTag for a stage. |
| Labels say what a thing is or does. No taglines and no sentence that explains the screen. | Button text is the action: Overturn, Reassign, Copy key. |
| A heading is never smaller than the text under it, and never loud. | Section titles at `--tm-text-section` over rows at `--tm-text-body`; one page title at `--tm-text-page`. |

### Themes

The window has a dark and a light theme, and the rules above hold in every theme. The two
themes also make these choices, which another theme can make differently:

| Choice | Where it is set |
|---|---|
| Greys are tinted toward plum, not neutral. | The grey ramps in each theme in `tokens.rs`. |
| Success is blue, warning yellow, danger red; done is the terminal green, drawn only on marks whose shape differs from every attention mark (a tick against "!" or a back arrow). | Blueprint's green ramp holds blue; `--tm-done` is the green. |
| No teal, cyan or brown. | Blueprint's turquoise, cerulean and sepia stay unused. |
| A warning tag or callout has no yellow wash. In dark it is outlined; in light a minimal warning tag is a neutral tag whose icon and word say warning. | Tag's and Callout's looks. |
| Corners are 2 px. | `--bp-surface-border-radius`. |
| Text is Archivo at 13 px, figures Big Shoulders Display, code IBM Plex Mono. | The `--tm-font-*` and `--tm-text-*` tokens. |

Each theme sets its own accent and attention colour.

## The layers

| Layer | Holds | Built from | In temet-work |
|---|---|---|---|
| Base items | colour, type, spacing, sizes, shape, icons, motion | | `app/src/theme/`: `tokens.rs`, turned into GPUI values by `theme.rs` |
| Components | one control or container each: Button, Tag, StatusTag, CutPanel, AppShell | base items and smaller components | `app/src/components/<family>/` |
| Composites | a working piece of a screen: SideNav, PageHeader, IssueTable, IssuePane | components and smaller composites | `app/src/composites/<area>/` |
| Pages | a screen | composites and components | `app/src/pages/` |

The front-end crate is `app/`, a Cargo workspace of its own, so that building the main workspace
does not compile its UI library. It may depend on the core's crates and on no other crate here,
and it is the only crate that may use a UI library (`tests/parts.rs`). It builds with
`temet-work-view`, so a change to the scores or the host does not build it. Every file outside the
layer folders is plumbing and draws nothing: `app/src/daemon.rs` reads the daemon's summary as it
changes (`watch_summary`, one connection) into an entity the window observes, asks the daemon
to follow a project when the window shows it and an issue while its pane is open (`follow`, and
`unfollow` when the window stops showing it, again after each reconnect), and sends the person's
commands, such as RefineDialog's `refine`, over the same socket; `app/src/view_map.rs` maps what it
holds into the Project page's props; `app/src/diagnosis.rs` says what is wrong with the connection
and which action comes first, which ConnectionNotice draws; `app/src/problem_key.rs` reads what a
problem is about from the exact forms of the daemon's keys, and whether its text still says the same; `app/src/setup.rs` checks a local
daemon's setup; `app/src/daemons.rs` keeps the daemons a person added, and `app/src/windows.rs`
opens a window for each one the person asks for. The page is split into parts that are entities of their own, each holding the
facts it draws, and a change from the daemon notifies only the parts whose facts changed: a change
to one issue's agent redraws that issue's card and the agent's row in SideNav, not the other cards
and not the page. `app/src/live.rs` wires each window's page to its daemon, for the app and the
driver alike, and maps what it holds again at each new minute, without asking the
daemon, so an agent's time in state, its last 30 minutes and "N min ago" move on between changes:
each series drops a minute from its start and gains the agent's state now at its end for each
minute the clock is past the daemon's `as_of_ms`, and only the parts that show a time redraw.

These rules hold the layers in place:

- A part uses only its own layer and the layers below it. Within a layer a part may hold a
  smaller one (StatusTag holds a Tag, NeedsYou holds DecisionRows), never in a cycle.
- Components are the only parts that read colour, type, shape and motion: the theme module's
  `colour`, `text`, `shape` and `motion` values and the parts' looks. A composite arranges
  components and reads only `space` and `size`. A page sets no value at all and draws nothing of
  its own.
- A composite draws no styled element of its own. An element that needs a colour, a type size or
  a border is a component, or a variant of one.
- No colour, size or shape is written inline. Every value is a token from the theme module, the
  one place that turns tokens into GPUI values.
- Each drawn part is in its own file, named after it, in its layer's family folder: StatusTag is
  `app/src/components/labels/status_tag.rs`, declaring `pub struct StatusTag`. The data a part
  takes as props may live in its file. A `mod.rs` declares its modules and re-exports their
  parts, and holds nothing else.
- A part is named for what it is in temet-work. Each prop is a method in snake case:
  `StatusTag::new(Status::InProgress).size(Size::Large)`,
  `CutPanel::new().attention(true).build_up(true)`.

## Families

| Folder | Holds |
|---|---|
| `components/controls/` | what a person presses, picks or types in: Button, AttentionButton, SegmentedControl, RadioGroup, InputGroup, TextArea, FormGroup, ToggleGroup, Tabs, FoldToggle, RunButton, StageButton, WorkflowSwitch |
| `components/labels/` | text and marks: Text, Heading, HeadingTitle, Fact, AttentionText, Icon, Tag, StatusTag, StageTag, StageSquare, StateMark, RunSquares, RunDots, and `spans` for text in runs |
| `components/feedback/` | what says how something stands: Callout, Toast, OverlayToaster, ProgressBar, Meter |
| `components/overlays/` | what opens over the page: Dialog, Alert, Popover, Menu, MenuItem, MenuDivider, Tooltip |
| `components/surfaces/` | grounds and frames: AppShell, CutPanel, Section, Card, HeadRow, PaneBody, StatusBar, DragGhost, EdgeDrag, PaneClose |
| `components/lists/` | rows, tables and the board's grid: ListRow, TableRow, HTMLTable, PropertyList, PlusMinusTree, RowGroupHead, BoardCell, ColumnHead, LaneHead, StageRow, RunRow, and `reveal`, a row's action shown under the pointer |
| `components/nav/` | the nav bar's pieces: NavHead, ProjectsBar, AreaCard, ProjectHeading, ProjectTile, GroupHead, Bracket, AgentRow, FoldButton, WaitingCount, NavNote, LooseProjects, RailArea, RailCell, ProjectColour, and the drag helpers |
| `components/motion/` | the movements the parts play, and `grow`, a build-up and a reveal on the shared clock |
| `components/overlays/stack.rs` | not a part: what is open over a window's page now. Dialog, Toast, Popover and RunMenu each call `hold` while open; Escape goes to the top one alone, before any field or page key takes it: a menu, then the Toast, then a Dialog. `covered` keeps a page's own keys from working under a Dialog or a menu, and NewIssueForm, which takes its keys before its fields do, asks `took` so that such an Escape does not close it too |
| `components/look.rs` | not a part: the helpers that turn a part's look into GPUI style, for the components only |
| `composites/navigation/` | SideNav, PageHeader, GroupList |
| `composites/issues/` | IssueCard, IssueTable, IssuePane, StagesCard, IssueActions, RefineDialog, CheckList, and a card while it is dragged |
| `composites/decisions/` | DecisionRow, NeedsYou, WorkRow, NextWork |
| `composites/board/` | StageBoard, StageCounts |
| `composites/milestones/` | MilestonePanel, MeterList, RunMenu, MilestonePage |
| `composites/daemon/` | ConnectionNotice, SetupList, DaemonsDialog, HoldControl, ProblemCount, ProblemList, ProblemDetails, WorldLine |
| `composites/projects/` | AddProjectDialog, ProjectCard, ProjectCards |
| `composites/manage/` | ManagePage, ProjectTable, GroupTable, AgentTable |

## Adding or changing a part

1. Look for the part in this map. Use the part that does the job, or compose it from parts that
   exist.
2. Only when nothing composes to it, add it in the lowest layer it fits, in its family's folder,
   in a file of its own, built from parts below it. A new variant goes on the part it varies.
3. Look at it in the window: `cargo run -- --sample` in `app/` draws the sample data, and the
   offscreen shots (`cargo run --example shots --features shots -- DIR`) write PNGs. To work the
   app on a daemon with no window, `cargo run --example drive --features shots -- PNG` takes a
   click, a key or text per line of standard input and writes the page after each. What it
   clicks is really done.
4. Add or change its row here in the same commit.

## Base items

`app/src/theme/tokens.rs` holds the tokens and is edited by hand. Each theme is one `Tokens`
value, `DARK` or `LIGHT`, with a field per token named after it: `--tm-edge-quiet` is
`tm_edge_quiet`. Both themes set the same tokens. A theme also holds its parts' looks: each
part's values in a variant and state (ground, text, borders, corner, height, padding, type,
shadow). `tokens.rs` also holds the status and stage maps, the tokens a user may change
(`SETTINGS`), the font files and the movements (`MOVEMENTS`). The faces are TTF files in
`app/assets/fonts/`.

Each value in `tokens.rs` is a theme's default. The user picks the theme and can change the
tokens in `SETTINGS`, the attention colour and the accent (not built yet).
`theme::apply` puts a theme in force; the parts read its values through the theme module's
`colour`, `text`, `shape`, `motion`, `space` and `size` functions, each named for a role.
Nothing in the app bakes a token's value in.

| Item | Tokens | Values |
|---|---|---|
| Surfaces | `--tm-surface-page`, `-panel` (side columns, panels), `-hover`, `-raised` (menus, popovers, pressed), `-toast`, `-tooltip` | plum-tinted greys in the dark theme, light plum in the light one |
| Edges | `--tm-edge` (panel borders, column rules), `--tm-edge-quiet` (rules between rows), `--bp-surface-border-color-default`, `-strong` | white at 8 to 24% |
| Text | `--bp-typography-color-default-rest`, `-muted`, `-default-disabled` | |
| Accent | `--tm-accent-1` to `-6`, which Blueprint's blue ramp reads: `--bp-intent-primary-rest` (`--tm-accent-3`, fills), `--bp-typography-color-primary-rest` (text), `--bp-emphasis-focus-color` (focus ring) | a setting: deep violet by default (`#5B21B6` as a fill), magenta as the other choice |
| Intents | `--bp-intent-{success,warning,danger}-{rest,hover,active}` and `--bp-typography-color-{success,warning,danger}-rest` | success blue, warning yellow, danger red |
| Attention | `--tm-attention` | a theme setting the user can change |
| Selected row | `--tm-selected-fill`, `--tm-selected-line` | accent wash, accent line |
| Hue edge | `--tm-here-1` to `-6`, `--tm-here-width` | the six colours and the width of the edge on the one panel the person is in (CutPanel's `here`) |
| Type | `--tm-font-text`, `--tm-font-figure`, `--tm-font-code`; `--tm-text-page`, `-pane`, `-section`, `-body`, `-small`, `-code`; `--tm-weight-heading`; Blueprint's `--bp-typography-*`, which read them | Archivo for text, Big Shoulders Display for figures, IBM Plex Mono for code, embedded in the app as TTF (`app/assets/fonts`) and registered at startup; controls and page text at 13 px, section titles at 14 px |
| Columns | `--tm-col-*` (`-right-min` and `-main-min`, 320 px each, are the narrowest a pane can be dragged and the least it leaves the main column), `--tm-issue-col-*` (IssueTable, with `-milestone`), `--tm-needs-col-count`, `-cost`, `-deadline` (NeedsYou), `--tm-agent-col-name`, `--tm-agent-col-machine` (96 px, drawn only in a list across machines), `-model`, `-state`, `-activity` (its least width), `-context`, `-usage`, `-series` (AgentRow's dense form), `--tm-manage-col-id`, `-milestones`, `-stages`, `-agent`, `-end` (the columns ManagePage's three tables share: 120, 200, 400, 200 and 44 px) | |
| Agent marks | `--tm-agent-cell`, `--tm-agent-cell-gap` (a context gauge's cells), `--tm-agent-minute`, `--tm-agent-minute-gap` (a series' minutes), `--tm-agent-bar` (their height) | 6, 2, 4, 1 and 12 px |
| Spacing and sizes | `--bp-surface-spacing`; `--tm-project-card` (the least width of a ProjectCard), `--tm-bar-short` (a ProgressBar on a line among others, as a ProjectCard's milestone has) | the last two 360 and 64 px |
| Shape | `--bp-surface-border-radius` (2 px), `--tm-cut` (8 px) | |
| Icons | Blueprint's icons, 16 and 20 px | SVG files embedded in the app |
| Motion | `--tm-d-*` durations, `--tm-ease-*` curves, `--tm-rise`, `--tm-slide`; the movements in `MOVEMENTS` | the hue edge drifts one way over `--tm-d-drift` (16 s) at `--tm-ease-linear` and back, and stays still under reduced motion. `MOVEMENTS` holds each movement's steps (what moves, from and to which values, duration, curve, delay, stagger) and its rule under reduced motion, every token resolved. `app/src/components/motion/` plays the ones the window uses and takes every number from that table: travel (an item that changes place moves from where it was drawn, the one the person moved on `--tm-d-panel` over the others, the rest on `--tm-d-small`, an item new to the layout opening downward once they have made room), leave (closing upward to its top edge before the layout changes), join (drawing in from its left edge), tick (a value rising out of its box as the new one rises in), pane (a side pane drawn in from its right edge over 250 ms and back to it over 200 ms, its controls in place and in reach from the first frame, and what lies under a closing one in reach at once), reveal (a section under a FoldToggle growing or shrinking on its height over 220 ms, turned round where it is by a second press) and a size easing to a new value. A movement that starts during another goes on from where things are drawn, and what a click changes is in force at once. Under reduced motion each does what its rule says: what appears or leaves fades, and a change of place or size is at once. Marks move too: `components/motion/clock.rs` is the one clock, the time since 1970, and a moving mark's phase is that time modulo its cycle, so two squares of one stage show one frame at one instant; each moving mark is a view of its own that asks for its next frame itself, and none is asked for while no mark is at work or under reduced motion, when a mark draws its held frame. See Stage colours and moving marks |
| Status words | StatusTag's map: each status's word, icon and intent | 9 statuses |
| Stages | StageTag's map: each stage's icon, colour, moving mark and fill edge; `WORKFLOW_STAGES` for the stages of an outside client's workflow | the daemon's 9 stages, in its order, and 6 workflow stages |
| Stage colours | `--tm-stage-refining`, `-working`, `-fixing`, `-review`, `-arbiter`, `-merging`, `-install`, `-install-text` and `--tm-done`, set in both themes | each light value is its dark hue darkened until it has 3:1 contrast with `--tm-surface-page` |

### Stage colours and moving marks

Decided on 7 Dec 2026, taken from temet-herdr: each stage has a colour of its own and done is the
terminal green; marks move, on one shared clock; a state is a mark alone, its word in a tooltip.
The window keeps its 2 px corners and no pills; temet-herdr's rounded chips and per-space tint are
not taken (the accent stands where it uses the tint).

Each daemon stage takes the colour, moving mark and fill edge of the temet-herdr stage that does
the same work (a decision of #436):

| Daemon stage | Colour, dark | Like | Moving mark | Fills from |
|---|---|---|---|---|
| new, ready | none: the waiting outline | | none | its four edges |
| refining | `#f2c14e` amber | plan | lines | left |
| working, fixing | `#8dd3fb` light blue | implement | blocks | bottom |
| in review, with arbiter | `#b79cff` violet | review | read | left |
| merging | `#ece6d6` off-white | merge | join | both sides to the middle |
| done | `#3fae6a` terminal green | | none | its four edges |

Fixing keeps the working colour, as temet-herdr keeps an issue review sent back in the implement
colour. Amber is on refining and not on working or fixing because amber and the red-orange
attention colour look alike to a person with red-green colour blindness. The stages of a workflow
an outside client keeps at the daemon take colours by name: plan as refining, plan-review and review
as in review, implement as working, merge as merging, and install `#3a5ee6` (`#8098f6` for small
text) with the fall mark, filling from the top. A stage whose workflow gives it a `color` takes that
colour; any other takes the accent, the sweep mark and its four edges.

The moving marks, as shares of the square's size: lines (3 bars growing from the left, 2400 ms),
blocks (3 blocks dropping in, lowest first, then folding down, 2400 ms), read (a band crossing to the
right and back, 3600 ms), join (two halves sliding in and parting, 2400 ms), fall (a band falling
through, 1600 ms) and sweep (a band crossing left to right, 1600 ms). Nothing spins. Under reduced
motion a mark draws its held frame.

The motion values are in `MOVEMENTS`: hover 120 ms ease-out; reveal 220 ms ease-out (it replaces
grow); step 30 ms; slide, a spring of response 260 ms and damping 1; follow, a spring of response
50 ms and damping 1; progress 600 ms ease-out (it replaces the bar's fill); fill 520 ms in linear
legs (27% at half the time, 58% at 80%); burst out to 1.5 times over 150 ms and back over 290 ms;
mark-in 80 ms after 460 ms; stack 460 ms ease-out. Their rules: a reveal grows the thing on its
height or width and a move slides it, and a fade alone is never the animation; something that
appears builds up in steps, its area first and then what is inside, one step apart; springs have no
overshoot (damping 1). Under reduced motion fills, bursts and slides happen at once.

## Components

Each row is a component the window draws, or one it will need (not built yet). The GPUI basis is the gpui-component 0.11 module a part is drawn with, where one fits; the look still comes from the tokens.

The Alert asks with the primary intent and no icon. The Toast has the Notifications icon and no intent, and stays until its close button or Escape closes it: no motion token holds a time to close it. The Project page draws no Alert now: DecisionRow asks in its own row before an overturn. A person's request the daemon refuses, or that gets no reply, shows in a Toast with the danger intent and the WarningSign icon.

| Part | Variants | GPUI basis |
|---|---|---|
| AppShell | regions: nav bar, main area, side pane, optional top bar; `sideOver`, the pane over the right of the main column, where only a wide child (StageBoard) runs under it (`wide_child`); a side holding IssuePane neither pads nor scrolls and ends where the pane ends, no taller than the window, with an edge under it (`side_fit`); `side_width`, the pane at the width the person dragged its edge to, as `side_place` fits it in the window: never so wide that the main column has less than `--tm-col-main-min`, and over the whole main column, with no edge to drag, where the two do not fit side by side; `side_leaving`, the pane just closed, over the main column until it is back at its edge; `nav_width`, the left column at the width the person dragged its edge to, between `--tm-col-left-min` and `--tm-col-left-max`, folding to the rail (`nav_collapsed`, `--tm-col-rail`) when let go under the midpoint between rail and min; `status`, a status row under the columns; `main_when_narrow`, the main column alone in a window under 600 px, as with no board | |
| Icon | 16, 20 px; `intent`, as ProblemList draws its icon in the danger colour | `icon` |
| Button | `variant` solid, minimal, outlined; `intent` none, primary; `size` small, medium; `icon`; `loading`; `disabled`; `quiet_edge`, an outlined button's edge in `--tm-edge-quiet`. A loading button draws Blueprint's spinner as one held frame | `button` |
| AttentionButton | `size` small; `loading`, drawn as a disabled small outlined Button with its spinner | `button` |
| AttentionText | | `label` |
| Tag | `minimal`; `intent` none, primary, success, warning, danger; `icon`; `interactive`. | `tag` |
| StatusTag | `status` (9); `size` medium, large; own word | Tag and Icon |
| StatusBar | HoldControl and agent counts at the left. At the right, the six board lights show a current, updating or stale view. Tracker eyes show reads, failures and rate limits. Each account shows availability, quota waits or failure. The machine count shows how many answered recently. Busy lights share the 300 ms beat and stay still under reduced motion. | StatusItem, Tooltip, Popover |
| StageTag | a stage name and icon. Flow stages take the icon for their name or kind. Tags for loop states show `round` in review, fixing and with arbiter ("fixing, round 1"). | Tag and Icon |
| Tooltip | `compact`; `placement` | `tooltip` |
| ProgressBar | `intent` primary; `stripes` off; `animate` off | `progress` |
| Spinner | in a loading Button only, as one held frame: nothing in the window spins, and the moving marks of StageSquare are its motion | `canvas` |
| Select | A button with the current value. The menu ticks the selected option. | Button, Popover, MenuItem |
| InputGroup | `leftIcon` (search); `size` small, medium; `intent` danger; `fill`; `disabled`. | `input` (Input) |
| TextArea | `fill`; `autoResize`; `disabled`; the code face. | `input` (Textarea) |
| FoldToggle | the minus at the right of a section's head that folds the section to its head, and the plus that opens it. Tab reaches it, and its tooltip names the section. FoldBody is what is under the head, and plays the reveal | Button |
| SegmentedControl | `intent` primary; `size` small | `button` (ToggleGroup) |
| Tabs, Tab | `renderActiveTabPanelOnly`; Tab `tagContent`, a count in a minimal Tag, primary while its tab is open | `tab` |
| Menu, MenuItem, MenuDivider | MenuItem `icon`, `text`, `label` (muted text at the right), children as a submenu with its caret, opened by a click and to the item's left, since the pane that holds IssueActions is at the window's right edge. It is the raised surface with the Dialog's overlay edge, padded and sized in spacing steps. MenuDivider is a rule between groups, as IssueActions puts one between Refine and Move to | |
| Navbar, NavbarGroup, NavbarHeading, NavbarDivider | NavbarGroup `align` right | `title_bar` |
| Popover | `placement` bottom-end; `isOpen` and `onInteraction`, so the page holds whether it is open; no arrow, one menu padding from its target. A press outside it or Escape asks to close it, and Escape then does nothing else; open, its content takes the focus and gives it back when it closes | |
| Alert | `intent` primary; `cancelButtonText`, `confirmButtonText` | `dialog` |
| Dialog | `title`; `icon`; wide (`--tm-dialog-wide`); widest (`--tm-dialog-widest`, AddProjectDialog's, as wide as a configuration file's longest line); the footer's `actions`, as `DialogFooter` takes them. Closes on its close button, Escape and a click on the backdrop. With `unsaved`, Escape and the backdrop leave it open and its foot says that the close button drops what was typed. Tab and Shift-Tab stay in it. A body taller than 70% of the window scrolls | |
| FormGroup | `label`; `help`, a muted small line under the field; `error`, why what was typed does not read, in the danger colour; `inline`, the label and its help in the left three fifths of the row and the field in the rest, a one-line label level with the field, the rows closer than stacked groups | |
| RadioGroup, Radio | `label`; `inline`; `disabled`; `selectedValue`. | |
| ToggleGroup | a wrapping row of small buttons, each a choice that is on or off: `chosen` ones filled in the accent, the rest outlined with the quiet edge (Button's `quiet_edge`), since full-brightness borders are the text fields'; `empty`, the muted text when there is no option; `on_toggle`, called with the pressed option's value. Each button's id is the group's id and the option, such as `manage-group-night-watch-projects-ankh` | Button |
| Toast, OverlayToaster | `icon`; `position` bottom-right; no `timeout` (no duration token) | `notification` |
| Callout | `intent`; `compact` | `alert` |
| HTMLTable | `compact`; `interactive` | `table`, `virtual_list` |
| TableRow | `selected`; `centered`, each cell's content centred across the row's height, for a row of controls; a row with a click handler takes the focus, by Tab or a click, and Enter or Space clicks it | `table` |
| Section, SectionCard | `compact`; `elevation` 0; `headingLevel`; `rightElement`; `padded` off | |
| CutPanel | `attention`; `here`, the moving hue edge on the one panel the person is in, which `attention` overrides; `padded`; `buildUp`. | |
| PlusMinusTree | `defaultExpanded`; node `secondaryLabel` | `tree` |
| Heading | page title 20 px, pane title 16 px, section title 14 px with a muted note at the right | |
| PropertyList | label and value pairs, labels muted in a fixed column; a value may be a set or links (the link colour, underlined under the pointer, the code face for an issue key) | `description_list` |
| Meter | name and value on one line, ProgressBar under them | |
| ListRow | a row outside a table with a quiet rule above: title, muted meta line, muted detail line, an end element. `on_press` makes the row a control of its own, with the hover ground and, for the keyboard, the focus line within its edge | |
| Text | text in a role, its colour, size and face set by the role: `Code`, `Key`, `Muted`, `Label`, `Note`, `Quiet`, `Count`, `Danger`, `Title`, `Clamped`; the user sets only its layout | |
| HeadingTitle | a panel heading's title with an icon before its words, on one line, such as NeedsYou's bell and "Needs you"; `attention` | |
| Fact | one fact about a page's subject on one line: an optional icon, the label muted, then the value, such as "Issues ankh-morpork/watch" | |
| HeadRow | the head row of a panel, a pane or a set of columns: the space around what heads them, and for a pane the quiet rule under it | |
| PaneBody | the body of a side pane under its head: padded, the area that scrolls | |
| PaneClose | the close button in a pane's fixed head. While it is drawn q closes the pane too, except in a text field or under a Dialog or a menu | Button |
| EdgeDrag | the edge of the left column, the pane or ProblemList: a 6 px strip (`--tm-edge-grip`) dragged to make what it bounds larger or smaller. A short muted grip at its middle shows that it moves. Tab reaches it, the arrow keys move it 16 px, and it is drawn in the focus colour under the pointer or the keyboard. A double click on the pane's or the list's gives it its usual size | |
| Card | a card on the board: key and actions button at the top, title up to three lines, a foot of tags and notes with how long ago it changed; `selected`, the selected wash with a line above and below | |
| DragGhost | what follows the pointer while an agent's row is dragged onto a card: the agent's name on the raised surface | |
| RowGroupHead | the head of a group of rows: the group's name cut short with an ellipsis, and a small note at the line's end on its baseline, such as the milestone a group takes | |
| BoardCell | one cell of the board, a lane's cards at one stage; `empty_column`, a stage with no card in any lane; `ready`, a cell a dragged card can be dropped on; `over`, the one under the pointer | |
| ColumnHead | the head of a board's column, with its flow StageTag and the count when it holds cards. The stage name stays visible when the column is empty | |
| LaneHead | the head of a board's lane: its plus or minus and title, then its note, muted, kept at the board's left edge while the board scrolls sideways | |
| NavHead | the app's name at the top of the nav bar, with the All projects button, in the primary intent while a page across every project is on show, and the button that folds the column to the rail. On the rail All projects is the Layout icon under that button | |
| ProjectsBar | "Projects" over the list, small and muted, and what it holds at its end: SideNav's Add project button | |
| AreaCard | an area as a rounded card with a quiet edge, its head the area's name with its plus or minus; a click on the name opens the area's page (`on_open`) and the plus or minus folds the card; `here`, the moving hue edge, on the card holding the shown project; dragged by its head | |
| ProjectHeading | a project's ProjectTile, its name in capitals in the code face, a rule in its colour (faint on the rest, full on the shown project), `menu`, the project's actions behind a More button shown on the heading under the pointer and while the menu is open, its WaitingCount and its FoldButton; dragged above or below another heading or onto a card | |
| ProjectTile | a project's square tile in its colour, by place down the column (n mod 5), with its letters in white (`tile_text`) | |
| GroupHead | a group's name in capitals in its project's colour, its milestones muted after it | |
| Bracket | the rounded line in the project's colour that joins a group's agents | |
| AgentRow | an agent, in two forms. Under its group in SideNav: name, the issue it is on in the code face, then its time in state and its StateMark at the end. `dense`, as GroupList lists it: one line of columns at the `--tm-agent-col-*` widths, so the rows line up: the name and issue, with the FolderShared icon and a count when 2 or more live agents share its work folder; the machine, only when set, as the Agents page sets it; the model; the StateMark and the time in state, such as 14m; the activity, the agent's own line, cut with an ellipsis; a 10-cell context gauge filled to the rounded share of the window, with the percentage, or the tokens alone when the window is not known; usage in tokens (`84k`, `1.3M`), or dollars (`$12.34`) where a cost is given; the last 30 minutes, a mark a minute coloured by state, full height when working, blocked or failed, half when idle, a stub when ended and an empty slot before the agent started, with the count of each on hover. An ended agent (`ended`) has the Ended mark. But for the machine, a column draws its value only when set and keeps its width when not, so an agent with no reading has empty context and usage cells. As the row narrows its columns drop: the series first, then the gauge, then usage; the name and issue, model, state and activity stay. Either form is dragged onto an IssueCard to assign the agent | |
| StageSquare | one stage of one issue as a square, using the flow's hex color when set for the stage's fill or active outline, at 11 px (rows, cards), 13 px (board cards), 16 px (a run's outcome) or 18 px (the Stages card's rows), always with 2 px corners, 3 px between squares. Five looks: done (filled, with a tick, or the stage's own icon at 18 px), needs a person (filled in the attention colour, with "!", or a back arrow when a review sent the issue back), at work (a 1.5 px outline with the stage's moving mark inside, still while its agent is idle), next (outline and its number in the code face, 10 px semibold) and waiting (a dashed muted outline at 50%, with its number). A square that becomes done or needs a person fills from its stage's edge, bursts out and eases back, then shows its mark; under reduced motion it takes its end state at once. The mark on a fill is black over a fill whose relative luminance is over 0.179, else white | `div`, `canvas` |
| StateMark | an agent's state as a mark alone: working is an 11 px StageSquare at work in its issue's stage colour (the accent and the sweep without a stage), blocked an 11 px attention square with "!", idle a 7 px muted ring, done a 7 px `--tm-done` dot, failed an 11 px attention outline with a cross, waiting the clock icon, ended a 7 px dashed muted ring, not known a muted minus, as for every agent of a daemon that has stopped. Its tooltip says the word and since when ("Working since 14:02") | Tooltip |
| IssueLine | an issue as a 30 px row of the milestone list, 8 px padding and a 10 px gap: its number in the code face at 36 px (`--tm-done` when done, the accent text colour when selected, else muted), its title cut with an ellipsis (medium when selected), `pending` or `failed` after a move to another milestone, or `failed` while its stage's command has failed (the reason in the tooltip), and an 11 px StageSquare per stage, in order. An open issue draws its own stages. Other lines use the project's flow with their column and status, and draw no square while the issue is in a stage that flow does not have; the selected row takes the selected wash; a click or Enter opens it; it drags to another place and takes a drop of another row, whose line in the accent shows above it | StageSquare, Tooltip |
| WorkLine | an issue an agent works on, as a 28 px line under a milestone's head: its number, title, stage and round in the stage's colour (`fixing · round 2`), the agent and its runtime, `×2` when more agents work on it, the time worked and its StateMark; a click opens the issue | StateMark |
| RunButton | a milestone's run state as a box with the window's 2 px corners, 16 px on a card and 22 px on the page, its icon 60% of the box: play in the accent while it runs or goes with its group (pause under the pointer, a click pauses), pause muted while paused (play in the text colour under the pointer, a click resumes), stop muted while stopped (play under the pointer, a click runs); the tooltip says what a click does and any time set; a press never starts a drag and a click never opens the card under it | Icon |
| StageButton | one stage of the run strip as a 40 by 32 px button with the stage's icon in its colour; pointing at it previews the stop | Icon |
| WorkflowSwitch | an issue's kept workflow as an 18 px button: play in its next stage's colour while it runs by itself, pause in the muted colour while it waits for a person, a ring in its stop stage's colour with an arrow inside once it has stopped at its `until`; its tooltip says which and what a click does | Icon, Tooltip |
| StageRow | one stage on the Stages card, 34 px high with 10 px padding and a 10 px gap, the hover ground under the pointer: its 18 px StageSquare with the row's look and flow color, the name at the body size and semibold (muted while it waits), `round R` in the code face from round 2 with the stage that sent it back in the tooltip when known, the current agent's runtime or the last run's runtime, the detail muted and cut with an ellipsis (`vimes · started 4 min ago`, `run 2 · vimes · pseudopolis · 10:02–10:31`, `REVISE from carrot`, with `round 1 ·` before it when no round tag shows), left out while its stage is open, under the pointer its actions (Stop for an agent at work, the pull request on the merging row when it has an address) in a box that drops whole actions and takes no room at rest, and at the right, never cut, the StateMark while an agent works, a finished review's verdict as a 16 px StageSquare, or a problem in the code face, small, semibold, in the attention colour (`checks failed`, `failed, exit 1`, `failed, will be tried again`, `didn't start`, `stopped by you`). As the row narrows the detail is cut first, then the runtime | StageSquare, StateMark, Tooltip |
| RunRow | one run of a stage as a 28 px line indented 38 px: its outcome as a 16 px StageSquare, or `run N` in the code face while it runs; with `named` its stage's name; the runtime; the reviewer, `arbiter · NAME` or the agent; the model and effort where they differ from the stage's; `10:02` once done, with how long it took when `wide` (600 px or more), or `started 4 min ago`; a tooltip on the run gives its machine, model, effort, start, end and duration even when the row omits them; then on 17 px lines indented 52 px its review round's points and the author's replies, and its notes, each its kind muted and its first line that is not a verdict its square already shows, a click reading the stage's notes; a 1 px quiet rule from the run's indent above the first run of a later round | StageSquare |
| RunSquares, RunDots | the stop of a run on a card's head: 11 px squares, one per stage, filled in the stage's colour up to the stop and outlined at 30% after it; and one 8 px dot per open issue (6 px from 13 issues), filled at the stop, outlined on the way, muted past it | StageSquare |
| MilestoneCard | a milestone as a CutPanel with a 36 px head (the 16 px RunButton, the name semibold, what its agents are at in the accent, the due date, done of total, a 64 px ProgressBar 4 px high, and under the pointer a plus and the fold minus in 18 px boxes; a folded card always shows its plus); a click on the head opens the milestone's page and a right-click its RunMenu, and the plus and minus fold it; WorkLines under the head, with a 1 px rule in the accent at 19% above the rows; a milestone with no issues is a 38 px card on one line; the head drags, and the card takes a dropped card or row | CutPanel, ProgressBar, Icon |
| CheckRow | a line of a filter panel: a 14 px checkbox in the colour of what it filters, its name and its count; under the pointer the count gives way to "only", or "all" on the last one shown | Icon |
| FoldButton | the minus that folds an area or a project, the plus that opens it | |
| WaitingCount | the Notifications icon and how many things wait on a person | |
| NavNote | small muted text after a name, such as what a folded project holds | |
| LooseProjects | the projects in no area, after the cards | |
| RailArea, RailCell | the rail: each area's project tiles in a column, a rule between areas, each tile in a cell with its WaitingCount's icon | |
| TerminalView | an agent's read-only terminal screen in the code face, preserving lines and columns with scrolling; its lines can be selected | Text, CopyText |
| CopyText | words a person can select with the mouse and copy, drawn as the text around them: an issue's title in its pane, a PropertyList's text values, a decision's question, a problem's details, what Activity says, changed files. Words that are themselves a button or a link are not | `gpui_base::SelectableText` |

## Composites

| Part | What it is | Built from |
|---|---|---|
| SideNav | the nav bar, drawn as Herdr's Raster pane. It holds only projects, their groups and agents: NavHead, ProjectsBar, the areas as AreaCards and the projects in no area as LooseProjects. Under each ProjectHeading are its groups, each a GroupHead with its AgentRows joined by a Bracket. The card holding the shown project has `here`, off while the issue pane is open. Plus and minus fold an area or a project. Project headings and cards drag to reorder; the window holds the order until it closes. `collapsed`, the rail of tiles (RailArea, RailCell). An agent row dragged onto an IssueCard assigns it. Each agent row shows how long the agent has been in its state, from the view's `state_since_ms`, and nothing when the view has none. `on_add_project`, the Add icon button with the tooltip "Add project" at the Projects bar's end, not on the rail, and before it `on_manage`, the Wrench icon button "Manage", in the primary intent while Manage is on show (`managing`). Each project heading's menu (`on_groups`, `on_remove_project`) has Groups, which opens Manage on that project, and Remove project. `on_all`, the All projects button in NavHead and on the rail (`all_shown` gives it the primary intent), and `on_open_area`, a click on an area's name. Settings is not drawn: the daemon has no command for it | NavHead, ProjectsBar, AreaCard, ProjectHeading, GroupHead, Bracket, AgentRow, NavNote, LooseProjects, RailArea, RailCell, Tooltip |
| TopBar | not built yet: across the window: the app's sections and search; needed once the app has a second section, such as settings (`docs/settings.md`) | Navbar, NavbarGroup, NavbarHeading, Button, InputGroup, Omnibar |
| HoldControl | the daemon's hold; `inline`, its form in the status row: "Daemon", the name of the one the window follows as a button that opens DaemonsDialog (cut at 24 characters), Running with Hold, or "Held for N min" (since when on hover) with Resume; Not answering, Connecting before the first answer, or No current board when the daemon answers without one this app can use, with nothing to press; a failure as the Error icon and "Not held" or "Not resumed", the reason on hover. Hold and Resume send `hold` and `resume` | StatusTag, Button, AttentionText, Tooltip, Text |
| GroupList | the Project page's Agents view, across the main column: each group's name and milestones, and under it one AgentRow in its dense form per agent, filled from the view: name and issue, the shared-folder mark, model, state and its time, activity, context, usage and the last 30 minutes. A group with no agents says so, and `more` is a muted line after its rows, such as "2 more ended". The Agents page lists the machines with it, each a group whose note says whether it is reached. `on_select_agent`, a click on a row; `draggable_agents`, each row dragged onto an IssueCard to assign it. The 200 to 480 px left column cannot fit the row, so SideNav keeps its own | Heading, ListRow, RowGroupHead, AgentRow |
| ManagePage | the machine's projects, groups and agents as one page: PageHeader "Manage" with how many of each, then a CutPanel and Section per kind holding a compact HTMLTable whose rows are centred. The three tables share one grid of five tracks (id, a flexible one, milestones, stages, agent) and a last column for Remove: ProjectTable puts its checkout across the milestones and stages tracks and its groups in the agent track, AgentTable puts model, effort and used-by in the milestones, stages and agent tracks, with the effort field no wider than the milestones track. A value is changed where it is and sent as one `MachineChange`, `on_change` called with it. ProjectTable: the project in the code face, its authors as a ToggleGroup (main, 1 to 4, and its own count when other), its checkout in a field, the groups that take it as Tags. GroupTable: the group (its name under its id when they differ), the projects it takes as a ToggleGroup over every project, its milestones in a field (comma separated, empty for every milestone), its stages as a ToggleGroup over the six stages, its agent as a ToggleGroup over the agents. AgentTable: the agent, its runtime, model and effort in fields (an empty effort takes it away), the groups that use it as Tags, and last a row of fields for a new agent, its Add icon button directly after the effort field, enabled once it has an id, a runtime and a model. A field keeps what is typed until Enter sends it or Escape drops it; a row's Remove, a Trash icon button, shows on the row under the pointer, and an agent a group uses has none. `focus`, the project Manage was opened for: its row and the rows of the groups that take it are selected. Each answer shows in the page's Toast, a refusal with the danger intent. Left out: adding a group, and a group's name | PageHeader, CutPanel, Section, HTMLTable, TableRow, ToggleGroup, InputGroup, Button, Tag, Text |
| MeterList | The Project status bar opens a list of machines. Each shows occupied build slots and capacity, with holders on hover, free disk against its minimum, which disk limit holds the machine with the issues waiting for it, and whether the machine answered in the last three minutes. | Heading, Meter, Tooltip |
| PageHeader | the top of the main area: the project or area name with ProblemCount `beside` it, and under it, at the left, the controls for the whole page, which stay where they are in every view and beside an open pane; at their right, or under them where the pane leaves little room, where its issues and code are, how many of its issues are done ("Done 91 issues", from the view's `done`, since the board's columns end at merging). The controls come after `actionsLabel`, such as View and, on the list, Group by, each `labelled` on one line with its control | Heading, Icon, SegmentedControl, Button, Fact, Text |
| NeedsYou | what waits on the person: a WorkRow for each issue a person stopped or whose agent waits or failed, the one holding most others up first, then the decisions that are costly to undo, each with its Overturn. It draws 5 rows and "Show all N" | CutPanel (`attention`), WorkRow, DecisionRow, HeadRow, HeadingTitle, Button |
| WorkRow | an issue's title over its key, why it is listed, its milestone and how many issues wait for it, with one button: Start again, Open or Start. A press on the row opens the issue; a button that can do nothing says why in its tooltip | ListRow, Button, Text |
| NextWork | the issue each project can start next, each a WorkRow with Start, which says in its row why when it can't start | CutPanel, HeadRow, Heading, WorkRow |
| DecisionRow | one agent decision: who, when, the cost to undo, the agent's question with what it took, the other options and why (or what it weighed), the deadline and Overturn; Overturn opens a confirm in the row: the option to switch to, a reason, Cancel and Overturn, busy while sent, the failure above the buttons. Escape closes the confirm only while no reason is typed, and the window keeps what is filled in for each decision, in Needs you and in its issue's pane alike, while its section is folded, its pane closed or another page on show. It is cleared when another run of the daemon answers, whose decision of that number may be another, and when the connection to a daemon too old to name its run comes back; a toast then says how many reasons were cleared and none of their text. Without a question, the short form: what it took as the title and the button at the right. | ListRow, Tag, PropertyList, Button, AttentionButton, RadioGroup, TextArea, Callout, Text |
| ProjectCard | one project on the All projects page: its tile and name; how many decisions wait on the person (WaitingCount; SideNav shows the same number, and NeedsYou lists each of them, whether or not an agent is on its issue), how many issues an agent works on and how many are done; then each open milestone (some of its issues not done) on a line with its name, its issues at work, a 64 px ProgressBar and done/total, and last a "No milestone" line for those in none. An issue at work is the StageSquare of its stage at 11 px, its number and title on hover: needing a person when a decision on it waits, an agent on it is blocked or failed, or a person stopped it, else at work. A click on the card opens the project (`on_open`), one on a square that issue (`on_issue`) | CutPanel, HeadingTitle, ProjectTile, WaitingCount, Text, ProgressBar, StageSquare, Tooltip |
| ProjectWork | whether a project works by itself, with the button that changes it: in the page head after ProblemCount "Automatic work", "running" with Pause or the Pause icon and "paused since 20 Dec 18:58" with Start; in a ProjectCard the paused state with Start, and Pause under the pointer alone while it runs. The button is busy until the daemon answers, and a refusal shows in the Toast. A project's menu in SideNav has the same two, and a paused project has "paused" after its name there | Button, Icon, Text, `reveal` |
| ProjectCards | the ProjectCards side by side in as many columns of one width as fit, each at least `--tm-project-card` wide; each card goes to the next column in turn | |
| AddProjectDialog | the window's Add project, widest: three screens that ask the questions of `temet-work add`, in its order, and send what it runs. Source: the folder or repository, Choose folder with the system's picker, and Read; a folder chosen, or dropped anywhere on the window, is read at once. With the defaults `read_repo` gives, the list ends with the group, the agent, the authors and that the project begins paused, and Enroll adds it in one press; Change opens the questions filled with them. A project that has the folder already is named, with Open project, as is one just enrolled. A folder with no repository says what it lacks, takes the name of the GitHub repository to make, private unless the person picks public, and has Make repository and enroll. An older daemon gives no defaults, and Next opens the questions. Read sends `read_repo` and lists what the repository says without asking about it: its code host and name when it is not what was typed, its tracker, and from a checkout the checkout, CI, setup, lock file and whether its default branch has the project file; with no checkout here `read_repo` reads none of those, and the list says there is no checkout. Questions: the questions of `files::QUESTIONS` that `add` would ask, each an inline FormGroup whose label is the question and whose help is the comment of its key in `files::KEYS`; `path` only for a repository with no checkout here, `does` and `agent` only for a group the machine file does not list, and `runtime`, `model` and `effort` only when that group's agent is one the machine file does not list either, and `effort` only for a runtime that takes one, as `add` asks them; `read_repo`'s reply gives the machine file's group and agent ids and the runtimes that take no effort; the id is the repository's, as `add` takes it, and is not asked; the machine file's groups and agents after a muted "Existing" as a SegmentedControl under their fields; the runtimes the daemon has as a SegmentedControl, then the runtime's models in a SelectField and its efforts as a SegmentedControl, each a plain field with a daemon that offers none, and another runtime drops the model and effort chosen; an answer `add` would refuse shows `add`'s reason on its field. Next waits for an answer to every question it asks, a new agent's effort too, and sends `add_project` with `print`. Files: its answer, both files as `print` gives them, one line each in the code face, scrolling sideways; Add sends `add_project` and shows what it did, or its refusal over the files. A refusal marks the fields whose flags it names, and one of Add that names a flag goes back to the questions. Back keeps the answers; while an answer is awaited its button is busy and nothing else is sent. Escape closes it only while nothing is typed | Dialog, FormGroup, InputGroup, SelectField, SegmentedControl, PropertyList, CutPanel, Callout, Button, Text |
| NewIssueForm | The list link, card add button and milestone menu open the right pane. Enter moves from title to description. Ctrl+Enter or Cmd+Enter submits. Its close button, Cancel and Escape close it and keep the project's draft. A refusal opens it again on the issue as it was written, with the reason under the title, unless the person has gone on to something else. | InputGroup, TextArea, Select, label picker, Button |
| NewMilestoneField | On GitHub projects the list link becomes a title field. Enter submits and Escape restores the link. | InputGroup |
| RefineDialog | an issue's title and its plan's checks, each a done-when and a proven-by in the code face, added and deleted in place; Save, and Save and send to refiner, both waiting for a title; closed unsaved by its close button and Cancel, and by Escape while nothing is edited; while its `refine` is answered the buttons are busy and the fields take no edit, and a refusal's reason shows over the fields. | Dialog, FormGroup, InputGroup, TextArea, Button, Callout, HeadRow, Text |
| IssueActions | what a person can do to an issue, as one menu. Refine (`temet-work refine`), Move to (`temet-work move`), Assign (`temet-work assign`) and Unassign (`temet-work unassign`), Refine first with a divider after it. Refine opens RefineDialog. Move to's submenu lists the stages the daemon says the issue may move to, each with its stage's icon and name (`move_to`), and a pick sends the move. Assign's submenu lists the agents the daemon says may be assigned to the issue (`assignable`) each with the issue it is on now or "free", and Unassign's the agents working on it, each with its machine and model, and a pick sends the command. Stop lists the issue's agents with their machine and model and sends `stop`; Start again, while a person's stop holds the issue, sends `start`. The pane's menu and a card's are built by one function, each for its own issue. | Menu, MenuItem, MenuDivider, Icon |
| RunMenu | the menu of a milestone's head, 268 px wide on the raised surface with 2 px corners, grown open on its height, taking Up, Down, Enter and Escape: a strip of StageButtons from refining to merging and the end, a click running the milestone to that stage; under a rule Pause or Resume, Stop while it runs, and New issue, each a 31 px row with a 14 px icon | StageButton, MenuItem |
| MilestonePage | a milestone in the right-hand column, padded 24 px across and 20 px down with 14 px between parts: a fixed head with its links and PaneClose, and under it, scrolling, the 22 px RunButton and the title, the meta line and a 160 px ProgressBar, the Run card (since when, the queue in words, and Run at or Resume at, Pause at and Stop at, each a 72 px label and a 150 px field taking `hh:mm` or a day and a time, Enter to set and Escape to clear, a set time in the accent with Cancel), and the Issues card, each card with a FoldToggle | PaneClose, FoldToggle, RunButton, InputGroup, IssueLine, ProgressBar |
| MilestonePanel | one milestone: name, done of total, due date, progress, and its issues; `note`, muted after the figures, such as "no group takes it". The list grouped by milestone draws MilestoneCards instead; MilestonePanel holds the one panel of the list grouped by stage or group | CutPanel, Section, ProgressBar, IssueTable |
| FilterBar | above the milestone cards, 32 px high and 10 px from the column's edges: a search field with the search icon, which matches titles, and a number alone (with or without `#`) matches that issue only; while it filters it shows `3 of 41` and a cross, Escape clears it and Enter opens the first issue it found. A 32 px button opens a 250 px panel listing under "Status" Needs you, Busy (an agent works on it), Between stages (no agent works on it and its next stage can start), Waits for an issue and Not started, and under "Closed this week" Done, each a CheckRow with its count; "Show all" is at its head while a status is hidden, and the button shows the filled filter icon then. A fold-all button, muted while the search has words. The list says "No issue matches the filter.", "No issue has a status the list shows." or "No open issues." when it draws no card, and leaves out a milestone the filter left with no issue | Input, Button, Popover, CheckRow, Text |
| IssueTable | issues as rows: key, title, stage, agent, updated; the Agent cell holds each live agent on the issue as its card's tag, with its state or the person's stop, and is empty when none is; `showMilestone`, a Milestone column; `showAgent`, which the Project page sets while an agent is on any of its issues; a narrow table leaves out Updated, a narrower one Agent too; optional group rows, stages from the furthest along, a stage's row with no count (StageCounts says it), a group's with its count; one set of column widths in every panel. | HTMLTable, TableRow, StageTag, Text |
| IssuePane | the fixed head with title, wrapping colour labels, tracker link, metadata, actions and close (q); one scrolling column: Stages, Agents, pull requests and their checks, changed files, plan checks, decisions, notes and messages, cost, Activity and Markdown description. Every part but the cost has a FoldToggle in its head, and a part folded on one issue is folded on the next. Empty parts are omitted. Each part slides up 10 px with the reveal movement, 30 ms after the preceding part. | Heading, Tag, StateMark, Tooltip, Popover, Button, CutPanel, CheckList, StagesCard, DecisionRow, HeadRow, PaneBody, TextView |
| StagesCard | the first part of an issue's pane, a CutPanel: a 32 px head (10 px padding, 8 px gap) with the WorkflowSwitch for an issue whose workflow an outside client keeps (none for the loop's issues), "Stages" at the section title size, done of total in the code face in the link colour, and at the right a link between "Start order" and "Stages" (not while the card is folded) and, for an issue no agent is on and nothing holds back, Start, which starts its stage alone, and the FoldToggle, these going under the title where a narrow pane has no room beside it; the daemon's reason the issue waits or can't start, and why the last read failed, each whole in muted 12 px text; then one StageRow per stage in the order the issue's view gives or in its kept workflow's order, each building up from 0 to 34 px one step (30 ms) after the row above. A click on a row opens its stage under it and another shuts it, one at a time, growing and shrinking with the reveal movement; the stage at work opens by itself. An open stage lists its runs as RunRows, a review's grouped by round. A stage whose command failed has the "!" square and says so at its end, with the reason under its last run. The Stages card draws the view's rows while it reads run history. Start order lists every run in the order it started, with its stage's name. The build-up and the reveals run on the shared clock and ask for no frame once still | CutPanel, WorkflowSwitch, Heading, Text, StageRow, RunRow |
| CheckList | a plan's checks: for each, what is done when, what proves it and its status, if it has run. A done-when over three lines and a proven-by over two show their first lines; a click on the row opens it whole and another closes it, and its plus or minus, for the keyboard, shows on the row under the pointer and while it is open. | ListRow, StatusTag, Button, Text, `spans`, `reveal` |
| WorldLine | one line on what the whole daemon has going: "7 at work · 1 decision pending · 8 agents on 2 machines", the decisions in the attention colour and left out when none waits; the agents are those the status row counts. It is left out while the daemon does not answer | AttentionText, Text |
| ConnectionNotice | what is wrong between the window and the daemon: the title, what to expect, the action to take first as the primary button, the others outlined, and Details with the socket, the app's and the daemon's build, the problem and the tries. The actions are Start daemon, Try again, Check setup, Open the installed app and Copy install command. A busy action shows its spinner and the others wait. The notice that a different version of the app is installed has Dismiss, which hides it until another build is installed. A daemon that answers with no projects has one of its own, under the connection's when both are told, with Add project, which opens AddProjectDialog; the status row then shows the daemon's hold as ever. A window with no board always has it; a stale board has it after three failed tries, and a board that lacks something for as long as it does | Callout, Button, CutPanel, PropertyList, SetupList |
| DaemonsDialog | the daemons the app knows, opened from the status row: a row each with its name over its socket in the code face, "This window" or Open (Show window when it has one), and a trash button on those a person added; under them Name, Socket and Add, with why an add was refused in the danger colour. Opening one closes the dialog and shows its window on the Agents page | Dialog, Button, FormGroup, InputGroup, Text |
| SetupList | what this machine has of a local daemon's setup, a row each: the daemon, the command line, the machine file, the database, the service or the command that starts the daemon, and why the last start failed. The head counts the parts that are ready. A missing part has its command in the code face and Copy; Check again and Close are in the head | CutPanel, Section, ListRow, Icon, Button, Text |
| ProblemCount | after the page title: "3 problems", the rows ProblemList draws with none opened, as a small outlined button in the danger intent, with a plus, or a minus while ProblemList is open; a click opens or closes the list. With every one cleared it reads "95 problems cleared" in the quiet minimal button, and a click lists those. Nothing when there is no problem. Tab reaches it, and the focus comes back to it when the list it opened is gone | Button |
| ProblemList | under the page head while ProblemCount is open: a row each with what a problem is about, in the code face, and what is wrong: first what can stop work on a machine or an account, last the failed issue summaries. Four or more problems of one kind with one reason are one row, such as "95 issue summaries"; a press on it, marked with a plus or a minus, shows or hides their own rows, and its Clear clears them all. The rows scroll in an area of their own, at most 240 px high until the person drags its lower edge, and never so high that less than 400 px of the window is left for the page. The head says whose problems they are, with "Show every project's" when other projects have more, which opens All projects with every problem listed, and a close button. Clear, on the row under the pointer, takes that row out of the list and the count; "Clear all" in the head, drawn from two rows up, does so for every row of this list, and its tooltip says how many and whose they are. Failures are counted in words and the next try is a time on the clock; Details keeps the daemon's own text. "Show 12 cleared" lists the cleared ones, muted, under the others. Clearing is kept by the window alone until it closes and sends the daemon nothing: the failure, its retries and the work go on. A cleared problem stays cleared on every page, through a refresh and when the connection to the same run of the daemon comes back. It is listed again when its text changes, when it goes away and comes back, or when the daemon starts again. A disk or health reading that only has other numbers or another age counts as the same. A press that a new or returned problem arrives under clears nothing. A press on a row, or Enter or Space on it, opens what the problem is about: the issue its key names, or the one the agent it names is on, in that issue's project; else the project. An issue opens by its project and number together, at once or when the project's issues arrive, unless the person goes elsewhere first. A problem about neither, about the project on show or about an issue that is closed opens its ProblemDetails. Details, beside Clear, opens those for any row, a cleared one too. Tab goes from a row to its Details, its Clear and the next row, the list scrolls to the row it is on, and that row shows its actions. Its Send buttons come with temet-work#256. | CutPanel, Heading, Icon, ListRow, HeadRow, HeadingTitle, Button |
| ProblemDetails | one problem whole, over the page: what it is about and what is wrong, as the daemon wrote them when it was opened, in the code face; Copy, which copies that text as shown; and Open issue or Open project when there is one to open. An issue no project lists any more is named as "closed or not listed", with no button for it. Closing it puts the focus back on the row or the button that opened it, or on ProblemCount when the list no longer has that row. It closes when another run of the daemon answers, as that run's problem is another | Dialog, Button, Text |
| StageCounts | no longer on the Project page: the board's column heads say their counts. Every stage in the daemon's order with how many issues are at it | |
| IssueCard | an issue as a card on a StageBoard: its key, its title up to three lines, on a line of their own the live agents on it, each a tag with its state, or the Stop icon and its name in the attention colour when a person stopped it, so the board shows which issues are being worked on; in its foot its open decisions as one phrase in the quiet text ("11 decisions"), which ticks when the count changes, and how long ago it changed; `selected`, the selected wash with a line above and below; a click, Enter or Space opens it; `menu`, its actions behind a button at the top right, shown on the card under the pointer, on the selected card and while the menu is open, closed by a click on it, a press outside or an item that has done its work; `movable`, dragged to another stage; `onAgentDrop`, an agent dropped on it, "Drop to assign" in its foot while one is over it. An agent's tag joins its line from the left edge and leaves back to it. | Tag, StatusTag, Button, Popover, IssueActions, Card, Text |
| StageBoard | issues as a board with the project's flow stages as columns in order, then a column for each stage that only an issue's own workflow has, while an issue is in it. Every open issue has a card, in the column of its stage. The column's StageTag stays visible, with a count that ticks when a card moves; a lane per milestone, its plus or minus, name and note ("5 issues · 11 decisions on 3 issues · no group takes it" while closed) kept at the board's left edge while it scrolls sideways; a closed lane shows its count per stage; a cell past `limit` (4) shows "Show N more" and then "Show fewer"; a card dragged to another stage of its own lane calls `onMove`, the cells that take it outlined while it is dragged; an agent dropped on a card calls `onAssign`; every card has the same `menu`. The column heads stay at the top while the main column scrolls, drawn again over the cards. `pane_over`, the window's own: the pane lies over the board's right, so the board keeps its width and gains room after its columns as wide as the pane, and a selected card the pane would cover scrolls beside it, the board stopping only where a column starts, measured against where the pane comes to rest. It moves like this: a moved card travels from where it was let go, or from its old cell, over the others, which make room; a closing lane's cards and those Show fewer hides close upward, then what is below moves up; an opening lane's cards and those Show N more adds arrive once what is below has moved down. | IssueCard, Button, StageTag, Tooltip, Icon, BoardCell, ColumnHead, LaneHead |
| AgentsCard | an issue's agents, live and urgent first, with runtime, machine, model, effort, age and StateMark; hover actions Go to session, Stop and Resume | CutPanel, Heading, Text, StateMark, Button |
| AgentPane | the side pane for an agent: StateMark and state word with the agent's own line, such as what a blocked one waits for, its project, issue, role, machine, runtime, model, effort, terminal and decisions; Back to its issue, Stop while it runs and the window can reach it, with why a stop failed under the state, and Close. While the daemon does not answer, or is too old to name its run in a window opened by name, it says so in place of Stop and shows only a screen it read before | Heading, StateMark, PropertyList, TerminalView, DecisionRow |

## Pages

| Page | What it shows | Built from |
|---|---|---|
| Project | one project, the one chosen in SideNav: SideNav alone on the left; the page head with Issues, Code and Done, View (Board, List, Agents) and, on the list, Group by, and after its title the count of the project's problems and the machine's, whose list opens under the head and closes when another project is chosen; the issues as a StageBoard with the pane over its right, or as milestone cards under a filter bar (each card with the issues an agent works on and its rows, order, folds and hidden statuses kept at the daemon as records, so every window on the project shows the same: the order of the milestones and of the issues in each in TemeT's `order` kind (keys `milestones` and `issues/ID`, a milestone's ID its tracker number, else its title with each character outside `A-Za-z0-9._-` as `_`), the folds in its `view` kind (`folded/ID`) and the hidden statuses in `view` under `status/hidden`; the tracker numbers and the issues done in the last week come from the daemon's `repo` answer, and an issue dropped on another milestone is put there with `write` of kind `move`, its row showing `pending` until the view shows it moved), or one table grouped by stage or group, or, on Agents, the project's groups as GroupList with one row per live agent of the project, then the 5 that ended last on its issues and a count of the others, a click on a row opening its issue; the selected issue on the right (`docs/objects.md`); the status row with HoldControl, agent counts, board freshness, tracker, accounts and machines. The tracker tooltip gives the last read or failure and channel state. A click requests a read now. The machine count opens MeterList. A failed watch keeps the previous board visible with red lights. With no view, or one that lacks something, the page shows ConnectionNotice. Decisions live on their issue: a card's and a row's count, and the pane's Decisions card; another project's row in SideNav counts those that wait on a person. A click on an agent opens its issue. The pane's edge and the problem list's are dragged to size, and the page head then has Reset sizes, which gives those and the left column their usual sizes. A pane the person closed, with its button or q, is opened again by Reopen #12 in the page head, as by a click on its card or row; after q in the pane the keyboard is on that button. The sizes, the folded sections and the pane closed last are kept by the window alone until it closes, and the daemon is told of none of them. The pane's actions send `move`, `assign`, `unassign`, `stop` and `start` and open RefineDialog, whose Save sends `refine`; each answer shows in a Toast, a refusal with the danger intent. The pane's StagesCard reads `workflow`, then `steps` when the issue has a kept workflow or `runs` when it has none, when the pane opens, and again at most once a second when the issue's `updated_ms` changes or the watch's news names a change to its workflow or steps; an idle pane reads nothing, a failed read keeps the rows, and opening a stage reads nothing. Its switch sends `set_workflow` with `runs` turned over and `expect` set to the `at_ms` read, shown at once and put back on a refusal; a row's Stop sends `stop`, and a note's click reads `notes` for its stage into the Toast. On the board a card's drag sends `move`, an agent dragged from SideNav onto a card sends `assign`, and a card's menu is IssueActions for that card's issue. SideNav's Add project, also on the page with no view, opens AddProjectDialog, which sends `read_repo` and `add_project` and shows each answer in the dialog. SideNav's Manage button, or Groups in a project heading's menu, shows ManagePage in place of the project (the pane closes, no project is selected in SideNav); a click on a project or an agent in SideNav, or on Manage again, takes it away. Remove project in the heading's menu sends `MachineChange::ProjectRemove`; every Manage change goes out as `Command::Machine` and its answer shows in a Toast, a refusal with the danger intent | AppShell, SideNav, StatusBar, HoldControl, PageHeader, SegmentedControl, ProblemCount, ProblemList, StageBoard, IssueCard, IssueActions, MilestonePanel, MilestoneCard, FilterBar, IssueLine, WorkLine, IssueTable, GroupList, IssuePane, RefineDialog, AddProjectDialog, ManagePage, ConnectionNotice, Toast |
| All projects | the page the window opens on, and the one SideNav's All projects button opens: the page head with View (Projects, Agents) and the count of every problem, whose list opens under it, WorldLine, NeedsYou, NextWork, and a ProjectCard for every project in SideNav's order, colours and letters, as the person dragged them. The head has Reset sizes as a project's does, and Reopen agent after an agent's pane was closed on Agents. It draws what the daemon's summary holds (`watch_summary`), so while it is on show the window follows no project and no issue and reads no list; a click on a card follows that project. SideNav marks no project as shown and counts what waits in each. A change to a project redraws its card alone, and a minute's tick redraws none | AppShell, SideNav, PageHeader, SegmentedControl, ProblemCount, ProblemList, WorldLine, ProjectCards, ProjectCard, StatusBar |
| Area | the All projects page for one area, opened by its name in SideNav: the area's name with the count of its projects' problems and the machine's, and its projects' cards, with no View control and no WorldLine. Its tracker and code-host groups in the page head are not built (`docs/areas.md`) | as All projects |
| Agents | the All projects page's other view: every agent the summary lists, under its machine, as GroupList with the machine column. The machines come in the view's order, then any only an agent names; each heading says "reached", "not reached since 14:02" or "no answer yet". On a machine the agents that need a person (blocked, failed) come first, then working, idle, and the 5 that ended last, with a count of the other ended ones. A click on a row opens AgentPane at the side, which reads `screen` as it does from an issue; an ended agent's reads nothing. It follows nothing either | AppShell, SideNav, PageHeader, SegmentedControl, ProblemCount, ProblemList, GroupList, AgentPane, StatusBar |
| Settings | the settings chain, global down to one task (`docs/settings.md`) | not defined yet |
| Rules | rules with where they came from, their state and what measures them (`docs/objects.md`) | not defined yet |

## Stage editor

Clicking a stage row opens StageEditor beneath it. A stage opened automatically shows
its runs without an editor. The settings occupy a 340 px left column and the brief a
right column; below 680 px they stack. Program buttons select a runtime. The model
field accepts text and offers the runtime's known models, and effort uses a
SegmentedControl. A kept workflow also exposes its agent or reviewers, and its
waits-for, on-revise and rounds fields when present. The brief's `since run N` action
reads that run's stored brief and shows it beside the current text. Once the brief is
typed in, Undo beside its label, or Escape in the field, puts back the text it had when the
stage was opened; one changed elsewhere meanwhile is what it goes back to.

Loop stages edit runtime, model, effort and added brief for their role. They show the
source of inherited settings and only the build's runtime offers. Working and fixing
share the author role. A selection saves immediately; typing waits for a 700 ms pause.
One write runs at a time per issue. Unsent fields survive refreshed data. A refusal
shows the daemon's reason in a danger Toast; a kept workflow is read again before
another queued write. The workflow switch shares this write limit.

## Checks

The CI job `app` builds `app/` and runs its `cargo fmt --check`, clippy and tests on every pull
request, beside the main workspace's job. Run the app's tests locally with
`cd app && cargo nextest run`.

| Check | Where | State |
|---|---|---|
| Every one of gpui-component's colour slots takes a token | `app/src/theme.rs` tests | built |
| The app is a workspace of its own and depends on the core's crates only | `tests/parts.rs` | built |
| Every `look::get` the app makes names a look both themes have | `app/src/theme.rs` tests | built |
| The window: each theme at 1440, 1280 and 1700 px wide, the populated issue pane, the issues grouped by stage and by group, the Agents view from the view fixture a minute after its `as_of_ms` (`live-dark-1440-agents`), the All projects and Agents pages of a made-up world of three projects on two machines, one of them not reached (`live-dark-1440-all-projects`, `live-dark-1440-all-agents`, and both as `live-light-1440-`; `app/assets/sample-world.json`), and nothing waiting on the person, drawn offscreen with GPUI's headless renderer, with no window or compositor; the board also at 1214 and 1755 px (`page-pages-temet-work-radar--board-dark-1214`); each screen of Add project over the page, with Discworld answers and both files written by the core's own writers (`page-pages-temet-work-radar--add-project`); Manage, Manage opened for one project, a project heading's menu open, Manage with an answer Toast and with a refusal Toast, and a row showing its Remove (`page-pages-temet-work-radar--manage`, `--manage-project`, `--manage-menu`, `--manage-answer`, `--manage-refused`, `--manage-remove`) | `cargo run --example shots --features shots -- DIR` in `app/` | built; compared by eye |
| The pages across every project follow, read and send nothing through daemon changes and a minute's tick, a click on a card follows that project alone, a change redraws one card, and an agent's row reads its `screen` once | `app/tests/clicks.rs`, module `all_pages` (feature `shots`) | built |
| Each of two daemons has a window of its own, whose reads and stops reach that daemon alone; one that stops leaves the other going and shows no agent at work; a click made on the board of an earlier run is sent to no other, and its late result says which run it is from; a closed window ends its connection. A problem stays cleared when the same run answers again. When another run does, its problems are all listed, an issue a problem was to open does not open, problem details, open menus, a drag, Reopen and what Needs you was asked or holds typed are let go, a late answer to a start or an overturn changes nothing the new run was asked, and RefineDialog stays open for the person to send | `app/tests/windows.rs` (feature `shots`); drawn as the `daemons-` shots | built |
| Add project asks the questions of `files::QUESTIONS` that `add` asks, in their order, each field labelled with its question and helped by its key's comment in `files::KEYS` (the core's own strings), and sends the answers `add` takes | `app/tests/add_project.rs`; drawn, with the commands it sends, in `app/tests/clicks.rs` | built |
| The issue's and the milestone's pane and the open problem list are sized by a drag and by the arrow keys, keep the work and their controls in reach as the window shrinks, and reset; sections fold one at a time and stay so through news; a closed pane opens again; Escape takes the top message or menu alone; and none of it sends a command | `app/tests/clicks.rs` | built |
| Each edit in Manage, and Remove project in a project heading's menu, sends one `Command::Machine` with the change, and the daemon's answer or refusal shows in a Toast | `app/tests/clicks.rs` | built |
| StageSquare (all stages in each look, and each moving mark at 0, 25, 50 and 75% of its cycle) and StateMark (each state), then StageTag, Tag, CheckList, CutPanel, TextArea, InputGroup, RadioGroup, RefineDialog, DecisionRow, IssueCard, StageBoard and AgentRow each on the page ground in each theme at 1440 px, AgentRow also 760 px wide with its series and gauge dropped: the `part-` shots (`part-temet-stagetag--all-stages-dark`; a name such as `part-temet-agentrow` asks for every shot it begins) | the same command | built; compared by eye |

The issue pane's Agents card lists its live agents first, with those needing a person before
working and idle sessions, followed by ended sessions. Rows show runtime, name, machine,
model, effort, start age and StateMark. Hover reveals Go to session and Stop for a live
agent, or Resume for an ended agent. The card is absent when the issue has no agents.
Go to session on the card or a live run opens AgentPane in the issue pane's place, and a row of
the Agents page opens it at the side, with no issue to go back to. It reads
`screen` at open and each second while the window is active, with at most one read pending. It
reads none of an agent that ended or that a person stopped, also before the board says so, and
none while the daemon does not answer or the window only shows its board.
Closing the pane cancels the timer. A failed read keeps the last screen and displays its
reason. Resume shows the daemon's answer in a toast, with danger intent for a refusal.

The agent fixtures are `live-dark-1440-agents-card`, `live-dark-1440-agent-pane`,
`live-light-1440-agents-card` and `live-light-1440-agent-pane`.

The pane holds one set of read state for its open issue. It reads `issue --json` on open,
`ci --json` and `change --json` when there is a pull request, and `timeline --json` when
Activity is drawn. A new `updated_ms` makes the reads stale; each sends at most once per
10 seconds, never while in flight. Idle draws send none. A failed card shows its reason
and Try again while the other cards remain. Activity reads the 48 newest entries and
has a link to earlier ones. `app/src/activity.rs` says each in plain words and leaves out what tells
a person nothing, such as a slot taken; when that leaves none it says since when nothing is new. Failing check output and whole notes open in a dialog.

Labels use the minimal Tag look with 2 px corners and an 8 px colour square. Their group
wraps beneath the title when it cannot fit beside it. The picker reads `repo` once each
open, sorts area labels before the rest, and sends the complete set with `write labels`.
It is offered only for GitHub trackers. Markdown uses the existing TextView renderer.

Below 600 px, an open pane takes the whole window above the status bar. Closing it
returns to the project. The pane fixtures use a tall viewport to include every card.
