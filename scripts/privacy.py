"""Line checks shared by the fixture and public-tree scanners."""

import ast
import hashlib
import os
from pathlib import Path
import re
import socket
import subprocess
from typing import NamedTuple

HERE = Path(__file__).resolve().parent
PATTERNS = [
    ("github token", r"gh[opusr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}"),
    ("gitlab token", r"glpat-[A-Za-z0-9_-]{20,}"),
    ("slack token", r"xox[abposr]-[A-Za-z0-9-]{10,}"),
    ("api key", r"(?<!\w)sk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}"),
    ("aws key", r"AKIA[0-9A-Z]{16}"),
    ("private key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
    ("jwt", r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}"),
    ("bearer", r"[Bb]earer [A-Za-z0-9._~+/-]{20,}"),
    ("token field", r'"(?:access|refresh|id|auth|api)_?(?:[Tt]oken|[Kk]ey)"\s*:\s*"[^"]{8,}"'),
    ("db url", r"(?:postgres(?:ql)?|mysql|mongodb)(?:\+srv)?://[^:/@\s]+:[^@\s]+@"),
    ("email", r"(?<![\w.%+-])[A-Za-z0-9][A-Za-z0-9._%+-]*@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
]


class Line(NamedTuple):
    commit: str
    path: str
    number: int
    text: str

    def report(self, kind):
        location = f"{self.path}:{self.number}"
        if self.commit:
            location = self.commit + " " + location
        print(f"{location}: {kind}")


def git_value(key):
    return subprocess.run(["git", "config", "--get", key], capture_output=True, text=True).stdout.strip()


def patterns(also=(), host=True):
    checks = list(PATTERNS)
    for kind, value in [("home path", os.getenv("HOME")), ("git email", git_value("user.email"))]:
        if value:
            checks.append((kind, re.escape(value)))
    name = git_value("user.name")
    names = {word for word in name.split() if len(word) >= 4}
    if name:
        names.add(name)
    for word in sorted(names):
        checks.append(("git name", r"(?i)(?<!\w)" + re.escape(word) + r"(?!\w)"))
    if host and socket.gethostname():
        checks.append(("hostname", r"(?<!\w)" + re.escape(socket.gethostname()) + r"(?!\w)"))
    checks.extend(("--also", re.escape(word)) for word in also if word)
    return [(kind, re.compile(expr)) for kind, expr in checks]


def placeholder(kind, value):
    if kind == "email":
        account, domain = value.lower().split("@")
        return (account == "noreply" or domain.endswith(".invalid")
                or domain in ("example.org", "example.com", "users.noreply.github.com"))
    if kind == "db url":
        password = value.split("://", 1)[1].split(":", 1)[1][:-1]
        return password in ("%s", "PASSWORD") or password.startswith(("$", "<"))
    return False


def lines(path, data, commit=""):
    if b"\x00" in data:
        return
    for n, text in enumerate(data.decode("utf-8", "replace").split("\n"), 1):
        yield Line(commit, path, n, text.rstrip("\r"))


def git_path(text):
    if text.startswith('"'):
        text = os.fsdecode(ast.literal_eval("b" + text))
    return text.removeprefix("b/")


def additions(stream, paths=False):
    """Read the new side of zero-context patches with a 'commit HASH' header."""
    commit = path = ""
    pending_path = None
    number = remaining = 0
    message = False
    for raw in stream:
        text = raw.rstrip("\n")
        if pending_path is not None:
            if not text.startswith("deleted file mode "):
                yield Line(commit, pending_path, 0, pending_path)
            pending_path = None
        if remaining:
            if text.startswith(("+", " ")):
                if text.startswith("+"):
                    yield Line(commit, path, number, text[1:])
                number += 1
                remaining -= 1
            continue
        if re.fullmatch(r"commit [0-9a-f]{7,64}", text):
            commit = text[7:]
            message = True
            number = 0
        elif text.startswith("diff --git "):
            message = False
            path = ""
            if paths:
                pair = text.removeprefix("diff --git ")
                pending_path = git_path(pair[len(pair) // 2 + 1:])
        elif message:
            number += 1
            yield Line(commit, "<message>", number, text.removeprefix("    "))
        elif text.startswith("+++ "):
            path = git_path(text[4:].split("\t")[0])
        elif text.startswith("@@ "):
            match = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", text)
            if not match or not path:
                raise ValueError("malformed patch header")
            number = int(match[1])
            remaining = int(match[2] or 1)
    if remaining:
        raise ValueError("incomplete patch")


def check_words(batch):
    payload = "".join(row.text + "\n" for row in batch).encode("utf-8", "replace")
    result = subprocess.run([HERE / "private-words", "--numbers"], input=payload, stdout=subprocess.PIPE)
    if result.returncode not in (0, 1):
        raise ValueError("private word check failed")
    numbers = result.stdout.splitlines()
    for index in numbers:
        batch[int(index) - 1].report("private word")
    return bool(numbers)


def scan(rows, checks, allow=None, public=False):
    allowed = set()
    if allow:
        allowed = {s for s in allow.read_text().splitlines() if s.strip() and not s.startswith("#")}
    findings = False
    batch = []
    in_header = False
    for row in rows:
        if public:
            batch.append(row)
            if len(batch) == 16384:
                findings |= check_words(batch)
                batch.clear()
            if row.number == 1:
                in_header = row.text == "---"
            elif row.text == "---":
                in_header = False
            if row.text.startswith("session_id:") and (in_header or row.path.endswith(".md")):
                row.report("session id")
                findings = True
        seen = set()
        for kind, expr in checks:
            if kind in seen:
                continue
            if kind == "email" and "@" not in row.text:
                continue
            for match in expr.finditer(row.text):
                value = match[0]
                if value in allowed or placeholder(kind, value):
                    continue
                if kind == "email" and row.path == "THIRD-PARTY-NOTICES.md":
                    if "notice " + hashlib.sha256(row.text.encode()).hexdigest() in allowed:
                        continue
                row.report(kind)
                findings = True
                seen.add(kind)
                break
    if public:
        findings |= check_words(batch)
    return findings
