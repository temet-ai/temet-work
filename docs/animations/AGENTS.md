# The README's clip and diagrams

This folder is a [HyperFrames](https://hyperframes.heygen.com) project. It renders the
clip and the three diagrams in `../images/` that `README.md` shows.

| Composition | Renders | Shows |
|---|---|---|
| `compositions/board.html` | `../images/board.gif`, 960 × 600 | temet-work's own issues and agents on 27 November 2026, from `board-evidence.json` |
| `compositions/how-it-runs.html` | `../images/how-it-runs.png` | the processes in `docs/architecture.md` |
| `compositions/settings.html` | `../images/settings.png` | the chain in `docs/settings.md` |
| `compositions/decisions.html` | `../images/decisions.png` | overturning in `docs/commands.md` |

`index.html` puts them on one timeline: the clip, then one second for each diagram. `npm run render` writes the clip, and `npm run render:stills` writes the three
diagrams at 1760 × 983.

- Every word is HTML text, and the README says the same in prose, so nothing is only in a
  picture. A label names a thing the way the code and the docs do.
- Colours, the cut corner, durations and easings are CSS variables in `theme.css`, named
  after the design system's tokens (`crates/style/src/tokens.rs`, on the `ui` branch until it merges). Change a colour there,
  not in a composition.
- `board-evidence.json` holds the issue and agent changes the clip replays, taken from the
  daemon's event log. A new clip takes its issues, agents and times from the log, never
  invented ones.
- `SPEC.md` holds the criteria the media were checked against. Run `npm run check` and look
  at the rendered frames at 880 px wide, the width GitHub shows them, before you commit.
