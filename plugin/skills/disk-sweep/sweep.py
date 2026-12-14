#!/usr/bin/env python3
"""List the old build output of the project in this folder, or remove it with --apply."""

import argparse
import os
import shutil
import stat
import subprocess
import sys
import time

NAMES = {"target", ".next", "__pycache__"}
DAYS = 7


def git(folder, *args):
    return subprocess.run(["git", "-C", folder, *args], capture_output=True, text=True)


def worktrees(folder):
    """The project's checkout and each worktree of it that is really there."""
    listed = git(folder, "worktree", "list", "--porcelain", "-z")
    if listed.returncode != 0:
        sys.exit(f"{folder} is not in a Git checkout: {listed.stderr.strip()}")
    common = shared(folder)
    found = []
    for line in listed.stdout.split("\0"):
        if line.startswith("worktree "):
            path = os.path.realpath(line[len("worktree "):])
            if os.path.isdir(path) and shared(path) == common and common:
                found.append(path)
    return found


def shared(folder):
    said = git(folder, "rev-parse", "--path-format=absolute", "--git-common-dir")
    return os.path.realpath(said.stdout.strip()) if said.returncode == 0 else None


def candidates(root):
    """Folders with an approved name in `root`, outside any other checkout within it."""
    for at, folders, _ in os.walk(root, followlinks=False):
        kept = []
        for name in sorted(folders):
            path = os.path.join(at, name)
            if name == ".git" or os.path.islink(path):
                continue
            if name in NAMES or (name == ".cache" and os.path.basename(at) == "node_modules"):
                yield path
            elif not os.path.lexists(os.path.join(path, ".git")):
                kept.append(name)
        folders[:] = kept


def measured(path, before):
    """The folder's size on disk, or why it stays."""
    size = 0
    device = os.lstat(path).st_dev
    entries = [path]
    while entries:
        entry = entries.pop()
        seen = os.lstat(entry)
        if seen.st_mtime >= before:
            return None, f"changed in the last {DAYS} days"
        if seen.st_dev != device:
            return None, "holds another disk"
        size += seen.st_blocks * 512
        if stat.S_ISDIR(seen.st_mode):
            entries.extend(os.path.join(entry, name) for name in os.listdir(entry))
    return size, None


def checked(root, path, before):
    """The size of a folder that may go, or why it stays."""
    if os.path.islink(path) or not os.path.isdir(path):
        return None, "is no longer a folder"
    if os.path.realpath(path) != path:
        return None, "is reached through a link"
    tracked = git(root, "ls-files", "-z", "--", path)
    if tracked.returncode != 0 or tracked.stdout:
        return None, "holds files Git tracks"
    if git(root, "check-ignore", "-q", "--", path).returncode != 0:
        return None, "is not ignored by Git"
    try:
        return measured(path, before)
    except OSError as e:
        return None, f"cannot be read: {e.strerror}"


def gb(size):
    return f"{size / 1e9:.1f} GB"


def free(folder):
    return shutil.disk_usage(folder).free


def main():
    ask = argparse.ArgumentParser(description=__doc__)
    ask.add_argument("--apply", action="store_true", help="remove what the list names")
    apply = ask.parse_args().apply
    roots = worktrees(os.getcwd())
    start = free(roots[0])
    before = time.time() - DAYS * 86400
    going, failed = [], 0
    for root in roots:
        for path in candidates(root):
            size, why = checked(root, path, before)
            if why:
                print(f"kept {path}: {why}")
            else:
                going.append((root, path, size))
    for root, path, size in going:
        if not apply:
            print(f"would remove {path}, {gb(size)}")
            continue
        size, why = checked(root, path, before)
        if why:
            print(f"kept {path}: {why}")
            continue
        try:
            shutil.rmtree(path)
            print(f"removed {path}, {gb(size)}")
        except OSError as e:
            failed += 1
            print(f"failed {path}: {e.filename}: {e.strerror}")
    if not going:
        print("nothing to remove")
    if apply:
        print(f"free space: {gb(start)} before, {gb(free(roots[0]))} after")
    else:
        print(f"free space: {gb(start)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
