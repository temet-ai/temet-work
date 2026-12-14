# The board clip

[`board-run.mp4`](board-run.mp4) shows the desktop app's board while agents take eight issues through the default stages: plan, plan-review, implement, review and merge. It lasts 17 seconds, at 1600 × 1000, without sound or caption.

The run took place on 14 December 2026, from 22:15:55 to 22:24:06 UTC, on temet-work at commit `52e9111a`. The clip covers 22:19:28 to 22:21:38 of it. All eight issues merged, four of them in the clip.

The project, its issues and its people are made up. They lived on a GitLab server made for the run, on the same machine and reached only from there. The agents were Claude Code sessions on Sonnet.

The board is the desktop app itself, following the changes the daemon sent during the run. They come in the run's order, with the waits between them shortened, and changes up to half a minute apart can appear together. The live board also showed a Problems panel for some seconds while a new agent session was starting; the clip moves past those moments. The app's clock stands at the time of each change, so ages such as "3 min ago" are the run's own.

| Issue | Title | Merged (UTC) |
|---|---|---|
| watch#1 | Put the earliest patrols first | 22:19:38 |
| watch#2 | Show the patrols for one district | 22:20:29 |
| watch#3 | Find hours without a patrol in a district | 22:21:15 |
| watch#4 | Count each officer’s patrols | 22:21:36 |
| watch#5 | List officers available for a spare patrol | 22:22:11 |
| watch#6 | Check whether two patrols double-book an officer | 22:23:47 |
| watch#7 | Add up each officer’s hours | 22:23:13 |
| watch#8 | Find who takes over a district next | 22:24:02 |
