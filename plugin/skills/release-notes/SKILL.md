---
name: release-notes
description: Drafts a GitHub release from the pull requests merged since the last version tag, and leaves it as a draft for a person to publish. Use when a release branch has merged in a temet-work project, from a schedule or at a person's request.
---

# Release notes

Draft the release of a version whose release pull request has merged. A person publishes it.

You need the project's id, the version and the number of the release pull request. In a scheduled run they are `$TEMET_WORK_PROJECT`, `$TEMET_WORK_MATCH_VERSION` and `$TEMET_WORK_EVENT_NUMBER`. Otherwise ask for what the request does not name. Work in a checkout of the project with Git, `python3` and a signed-in `gh`.

## Steps

1. Fetch the tags and the default branch, then print the notes without drafting anything:

   ```sh
   git fetch --tags origin
   python3 "${CLAUDE_SKILL_DIR}/draft.py" watch 1.4 --pull 57 --repo ankh-morpork/watch --dry-run
   ```

   The script finds the release pull request's merge commit and the last `v` tag before it. It lists each pull request merged between them, from `temet-work`, under its `area:` label. Commits with no pull request come last.

2. Read the notes against the version asked for. Then draft the release by running the same command without `--dry-run`.

   It looks once for the release `v1.4`. If there is none, it makes a draft at that merge commit. If there is one, draft or published, it changes nothing and says so.

3. Report the draft's address, the two ends of the range and how many pull requests it lists.

## When the script stops

It drafts nothing when it cannot account for the whole range: there is no earlier version tag, the merge commit is missing or named twice, or the daemon has no record of a pull request in the range. It also stops when `gh` cannot say whether the release exists. Report its message in full. Write no notes by hand to fill a gap, and never publish a release.

In a scheduled run, send the report as the last line of your prompt says.
