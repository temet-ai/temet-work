# What the clip and diagrams must meet

## Content

- Every label names a thing the way the code and the docs do: stages as `temet-work status`
  prints them, the decision question and options from `Command::Rule`
  (`crates/core/src/command.rs`), settings output in the order and form `temet-work settings`
  prints it.
- The clip replays the daemon's event log for 27 November 2026, 13:16 to 19:10 SAST, from
  `board-evidence.json`: temet-work's own issues moving through the stages on a board, and
  the agents working on them. The log is replayed through the core's stage rules, and the end
  state matches `temet-work status`. Every card, agent and time comes from that file; nothing
  is invented. Time runs linearly, so the clock is true.
- A caption or detail line adds a fact the picture does not show. It never repeats the
  picture or the README paragraph beside it.
- All text is HTML, so it is searchable in the source and the README can say the same in
  prose.

## Look

- Colours, the 8 px top-left and bottom-right cut corner, durations and easings are the
  design system's tokens, held in `theme.css`. Archivo for text and IBM Plex Mono for code and
  counts, embedded with their OFL licences in `assets/fonts/`. Big Shoulders Display is not
  used: at these sizes its 1 reads as a bar.
- Text is 16 px or more on the 960 × 600 stage, so it stays legible at the 880 px GitHub
  shows the images at. The app's own 13 px body size does not apply here.
- A chosen or found value differs from the rest by brightness and weight as well as colour.
- Stages have no icons; a status has a word and its own icon.
- Connectors are continuous, end short of the node they point at, and carry a label when
  their meaning is not obvious. Columns end near each other, with no large empty blocks.
- No glow, gradients, tinted warning fills, pills, left-border accents, slogans or CJK text.

## Motion

- An issue card slides to its next column when its stage changes, and an agent joins the
  agents strip when it starts and leaves when it ends. Changes at the same moment stagger by
  `--tm-d-stagger` so each move can be followed.
- Cards in a column stay in issue order, and agents in the order they started, with no gaps:
  when one leaves, the rest close up with `--tm-d-small`.
- Each card in work and each agent shows how long it has been in its stage or state, counted
  from the log, so the board keeps moving while the work does.
- Moves use the 350 ms stage and 200 ms small duration tokens with `tm-ease-state` and
  `tm-ease-spatial`. Nothing pulses or glows.
- The end state holds for about 2 s.

## Output

- `../images/board.gif`: 960 × 600, 15 fps, about 26 s, under 4 MB, no audio.
- `../images/how-it-runs.png`, `settings.png`, `decisions.png`: 1760 × 983, twice the 880 px
  presentation width.
- Before a commit: `npm run check`, every GIF frame looked at, the stills at full size and at
  880 px.

# The flow clip

`../images/board-flow.mp4`, `board-flow.gif` and `board-flow.png` replay TemeT's flow over one
working day. They are separate from the board clip above and use `compositions/flow.html`, which
`build-flow.mjs` writes from `flow-evidence.json`.

## Content

- The clip replays the steps the daemon recorded as finished (`StepEnded` events in its
  PostgreSQL `events` table) from 14:38 to 19:46 SAST on 8 Dec 2026, from `flow-evidence.json`.
  Only public repositories are read (temet-work and mike), and steps whose result is lost are
  left out. `flow-evidence.sql` and `flow-evidence.mjs` make the file and can be rerun against the
  database; it holds each step's stage, kind, program, machine and start and end in epoch
  milliseconds. Machines show as `Mac` and `Linux` through `flow-labels.mjs`; no host name is
  written to a committed file.
- The stretch is the five to seven hours in which most issues reached merge, from the first step
  to the last. A gap of more than ten minutes with no step running is cut out: the clock jumps and
  a line reads "no work" with the two times for one second.
- Columns: plan, plan-review, implement, review, merge, done. A step's stage name up to its first
  slash decides its column, and `install` counts as merge. A card sits in the column of the
  latest step it started and moves to done when its last install step ends or its pull request
  merges. A step that starts in an earlier column slides the card back.
- Below the columns a strip lists the steps running now: stage, role (planner, reviewer 1,
  reviewer 2, arbiter, implementer, code reviewer, check), program, machine, issue and time run.
- The clock is real SAST time. Time runs linearly between cuts: 26 s for the active time plus 1 s
  for each cut, then the end state holds 2 s. Every card, step and time comes from the evidence
  file; the card shows the issue's title cut to two lines.

## Look and motion

- The look and motion rules above apply. Stage colours and marks are the ones in `docs/ui.md`
  (Stage colours and moving marks): plan amber with lines, plan-review and review violet with
  read, implement light blue with blocks, merge off-white with join, done green with no mark.
  Marks move on one clock while a session runs for the card and show their held frame otherwise.
- The cards and rows slide on `--tm-d-stage` and `--tm-d-small`; a new card or row opens from its
  left edge and its text follows one `--tm-d-stagger` later; a row that ends closes upward before
  the rows below close up.

## Output

- `board-flow.mp4` and `board-flow.gif`: 960 × 600, 15 fps, 30 s, GIF under 4 MB, no audio.
- `board-flow.png`: 1920 × 1200, the busiest moment in which nothing is moving (`npm run build:flow`
  prints it; `render:flow:still` takes it from `compositions/flow-still.html`).
- `npm run evidence:flow`, `build:flow` and `render:flow` make them. `npm run check` reads
  `index.html` only, so it does not cover `flow.html`: look at the frames.
