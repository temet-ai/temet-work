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
- A chosen or found value differs from the rest by brightness and weight as well as colour,
  so it reads under deuteranopia and protanopia.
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
  880 px, and a deuteranopia simulation of each.
