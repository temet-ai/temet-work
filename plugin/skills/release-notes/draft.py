#!/usr/bin/env python3
"""Draft a version's GitHub release from the pull requests merged since the last version tag."""

import argparse
import json
import re
import subprocess
import sys
import tempfile

NUMBER = re.compile(r"\(#(\d+)\)$|^Merge pull request #(\d+) ")


def stop(why):
    sys.exit(f"no draft was made: {why}")


def said(*command):
    try:
        done = subprocess.run(command, capture_output=True, text=True)
    except FileNotFoundError:
        stop(f"{command[0]} is not installed")
    return done


def read(*command):
    done = said(*command)
    if done.returncode != 0:
        stop(f"{' '.join(command[:3])} failed: {done.stderr.strip()}")
    return done.stdout


def history(project):
    """The merged pull requests the daemon knows, by number, each with what it has on it."""
    known = {}
    after = None
    while True:
        more = ["--after", after] if after else []
        page = json.loads(read("temet-work", "changes", project, "--kind", "merged", *more))
        for change in page["changes"]:
            known.setdefault(change["number"], {})
        if not page["next"]:
            break
        if page["next"] == after:
            stop("the daemon's list of merges does not advance")
        after = page["next"]
    for row in json.loads(read("temet-work", "pulls", project)):
        if row["state"] == "merged" or str(row["number"]) in known:
            labels = [label["name"] for label in (row["issue"] or {}).get("labels", [])]
            known.setdefault(str(row["number"]), {}).update(title=row["title"], labels=labels)
    for row in json.loads(read("temet-work", "merged", project)):
        if row["repo"] != project:
            continue
        pull = known.setdefault(str(row["pull"]), {})
        pull["title"] = pull.get("title") or row["title"]
        pull["labels"] = pull.get("labels") or row["labels"] or []
        pull["commit"] = pull.get("commit") or row["commit"]
    return known


def commits(span):
    lines = read("git", "log", "--first-parent", "--reverse", "--format=%H%x09%s", span)
    return [line.split("\t", 1) for line in lines.splitlines()]


def number_in(subject):
    found = NUMBER.search(subject)
    return found and (found[1] or found[2])


def target(known, pull):
    """The commit the release pull request merged as."""
    if pull not in known:
        stop(f"the daemon has no record that pull request #{pull} merged")
    if known[pull].get("commit"):
        return known[pull]["commit"]
    found = [sha for sha, subject in commits("origin/HEAD") if number_in(subject) == pull]
    if len(found) != 1:
        stop(f"{len(found)} commits on the default branch name pull request #{pull}")
    return found[0]


def notes(known, span, release):
    """The notes, and how many pull requests they list."""
    by_commit = {row["commit"]: n for n, row in known.items() if row.get("commit")}
    groups, loose, missing, listed = {}, [], [], 0
    for sha, subject in commits(span):
        number = by_commit.get(sha) or number_in(subject)
        if number is None:
            loose.append(f"- {subject} ({sha[:7]})")
        elif number not in known:
            missing.append(f"#{number}")
        elif number != release:
            listed += 1
            row = known[number]
            title = row.get("title") or NUMBER.sub("", subject).strip()
            areas = [label for label in row.get("labels", []) if label.startswith("area:")]
            for area in areas[:1] or ["Other changes"]:
                name = area.removeprefix("area:").strip().capitalize()
                groups.setdefault(name, []).append(f"- {title} (#{number})")
    if missing:
        stop(f"the daemon has no record of {', '.join(missing)} in {span}")
    if not listed and not loose:
        stop(f"nothing merged in {span}")
    order = sorted(groups, key=lambda name: (name == "Other changes", name))
    parts = [f"## {name}\n\n" + "\n".join(groups[name]) for name in order]
    if loose:
        parts.append("## Commits with no pull request\n\n" + "\n".join(loose))
    return "\n\n".join(parts) + "\n", listed


def main():
    ask = argparse.ArgumentParser(description=__doc__)
    ask.add_argument("project")
    ask.add_argument("version")
    ask.add_argument("--pull", required=True, help="the release pull request's number")
    ask.add_argument("--repo", required=True, help="OWNER/NAME on GitHub")
    ask.add_argument("--dry-run", action="store_true", help="print the notes and draft nothing")
    given = ask.parse_args()
    version = given.version.removeprefix("v")
    if not re.fullmatch(r"[0-9][0-9A-Za-z.+-]*", version) or not given.pull.isdigit():
        stop("the version or the pull request's number is not one")
    if not re.fullmatch(r"[\w.-]+/[\w.-]+", given.repo):
        stop(f"{given.repo} is not OWNER/NAME")
    known = history(given.project)
    at = target(known, given.pull)
    tag = said("git", "describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", f"{at}^")
    if tag.returncode != 0:
        stop(f"there is no version tag before {at[:7]}")
    span = f"{tag.stdout.strip()}..{at}"
    text, listed = notes(known, span, given.pull)
    if given.dry_run:
        print(f"{text}\n{listed} pull requests in {span}")
        return
    name = f"v{version}"
    there = said("gh", "release", "view", name, "--repo", given.repo, "--json", "url,isDraft")
    if there.returncode == 0:
        print(f"release {name} is there already, so nothing changed: {there.stdout.strip()}")
        return
    if "release not found" not in there.stderr:
        stop(f"gh could not say whether {name} is there: {there.stderr.strip()}")
    with tempfile.NamedTemporaryFile("w", suffix=".md") as file:
        file.write(text)
        file.flush()
        url = read("gh", "release", "create", name, "--repo", given.repo, "--draft",
                   "--title", version, "--notes-file", file.name, "--target", at)
    print(f"drafted {name} with {listed} pull requests in {span}: {url.strip()}")


if __name__ == "__main__":
    main()
