"""Run on the selected machine. Only item numbers, PIDs and outcomes leave it."""
import ctypes
import hashlib
import json
import os
import signal
import socket
import struct
import subprocess
import sys
import time
from pathlib import Path


def required(value):
    if not value:
        raise ValueError("incomplete inventory")
    return value


def unpack_mac(data):
    count, = struct.unpack_from("=I", data)
    required(0 < count <= len(data))
    start = data.index(b"\0", 4)
    parts = data[start:].lstrip(b"\0").split(b"\0")
    return parts[count:]


def environment(entries):
    fields = {}
    for entry in entries:
        name, sep, value = entry.partition(b"=")
        if sep and name in (b"HC_TERMINAL_ID", b"HC_TERMINAL_SOCKET",
                            b"TEMET_WORK_AGENT", b"TEMET_WORK_AGENT_TOKEN"):
            if name in fields:
                return None
            fields[name] = value
    if len(fields) != 4 or not all(fields.values()):
        return None
    return (fields[b"HC_TERMINAL_ID"].decode(), fields[b"HC_TERMINAL_SOCKET"].decode(),
            fields[b"TEMET_WORK_AGENT"].decode(),
            hashlib.sha256(fields[b"TEMET_WORK_AGENT_TOKEN"]).hexdigest())


def linux_info(stat):
    tail = stat.rsplit(")", 1)[1].split()
    return int(tail[1]), int(tail[19]), tail[0] == "Z"


class Processes:
    def __init__(self):
        self.mac = sys.platform == "darwin"
        if self.mac:
            self.lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
        else:
            required(sys.platform.startswith("linux"))
        self.excluded = {0, 1}
        pid = os.getpid()
        while pid not in self.excluded:
            self.excluded.add(pid)
            pid = self.info(pid)[0]

    def info(self, pid):
        if self.mac:
            layout = struct.Struct("=12I48s6I2Q")
            buf = ctypes.create_string_buffer(layout.size)
            if self.lib.proc_pidinfo(pid, 3, 0, buf, layout.size) != layout.size:
                raise OSError(ctypes.get_errno(), "cannot read process")
            row = layout.unpack(buf.raw)
            required(row[3] == pid)
            return row[4], row[-2:], row[1] == 5, row[5]
        root = Path("/proc") / str(pid)
        return (*linux_info((root / "stat").read_text(errors="replace")), root.stat().st_uid)

    def identity(self, pid, checking=False):
        if pid in self.excluded:
            return None
        try:
            try:
                _, start, zombie, user = self.info(pid)
            except (FileNotFoundError, ProcessLookupError):
                return None
            if zombie:
                return None
            if user != os.getuid():
                if checking:
                    raise ValueError("process owner changed")
                return None
            if self.mac:
                mib = (ctypes.c_int * 3)(1, 49, pid)
                size = ctypes.c_size_t(os.sysconf("SC_ARG_MAX"))
                data = ctypes.create_string_buffer(size.value)
                required(self.lib.sysctl(mib, 3, data, ctypes.byref(size), None, 0) == 0)
                entries = unpack_mac(data.raw[:size.value])
            else:
                entries = (Path("/proc") / str(pid) / "environ").read_bytes().split(b"\0")
            env = environment(entries)
            if env:
                return (start, *env)
            if checking:
                raise ValueError("missing process identity")
        except (OSError, ValueError, IndexError, struct.error):
            if checking:
                raise
            return None

    def inventory(self):
        if self.mac:
            pids = subprocess.check_output(["/bin/ps", "-axo", "pid="], timeout=5).split()
        else:
            pids = [s for s in os.listdir("/proc") if s.isdigit()]
        return [(pid, who) for pid in map(int, pids) if (who := self.identity(pid))]

    def send(self, pid, who, sig):
        fd = None
        try:
            if not self.mac and hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"):
                fd = os.pidfd_open(pid)
            current = self.identity(pid, checking=True)
            if current is None or current[0] != who[0]:
                return "gone"
            if current != who:
                return "failed"
            if fd is not None:
                signal.pidfd_send_signal(fd, sig)
            else:
                os.kill(pid, sig)
            return "sent"
        except ProcessLookupError:
            return "gone"
        except (OSError, ValueError, IndexError, struct.error):
            return "failed"
        finally:
            if fd is not None:
                os.close(fd)


class Core:
    def __init__(self, path, machine):
        self.path = path or os.environ.get("HC_TERMINAL_SOCKET") or os.path.join(
            os.environ["XDG_RUNTIME_DIR"], "herdr-core/default.sock")
        required(os.path.isabs(self.path))
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(4)
        self.sock.connect(self.path)
        self.reader = self.sock.makefile("rb")
        self.seq = 0
        core = self.call("hello", {})["core"]
        self.id = required(core["id"])
        required(not machine or core["name"] == machine)

    def call(self, method, params):
        self.seq += 1
        body = dict(jsonrpc="2.0", id=self.seq, method=method, params=params)
        self.sock.sendall(json.dumps(body).encode() + b"\n")
        reply = json.loads(self.reader.readline(16 * 1024 * 1024))
        required(reply.get("id") == self.seq)
        if "error" in reply:
            if method == "terminal.rm" and reply["error"].get("data", {}).get("kind") == "live":
                return False
            raise ValueError("core refused request")
        return reply["result"]

    def inventory(self):
        return self.call("terminal.list", {"all": True})

    def close(self, address):
        return self.call("terminal.rm", {"terminal": address}) is not False


def snapshot(core):
    listing = core.inventory()
    required(isinstance(listing.get("terminals"), list))
    required(listing.get("hidden_finished") == 0 and not listing.get("truncated")
             and not listing.get("partial") and not listing.get("next")
             and listing.get("complete", True) is True)
    required(listing.get("core", {}).get("id", core.id) == core.id)
    found = {}
    for row in listing["terminals"]:
        address = required(row["address"])
        required(isinstance(address, str) and address not in found)
        required(row["state"] in ("live", "finished") and isinstance(row["labels"], dict))
        required(row.get("core_id", core.id) == core.id and not row.get("partial"))
        found[address] = row
    return found


def tidy(core, procs, targets, preview, clock=time):
    rows = snapshot(core)
    index = {}
    items, done, waiting, keep = [], set(), [], set()
    for n, target in enumerate(targets):
        if target.get("core") != core.id:
            items.append([n, 0, "wrong_core"])
            continue
        address = target["terminal"]
        required(address not in index)
        index[address] = n
    tabs = {}
    for address, row in rows.items():
        tab = row["labels"].get("herdr.tab")
        if tab:
            tabs.setdefault(tab, []).append(address)

    def matches(address):
        if address not in index:
            return False
        row = rows[address]
        expected = targets[index[address]]["labels"]
        return (row["state"] == "finished" and not row.get("recovering")
                and not row.get("pid") and all(row["labels"].get(k) == v for k, v in expected.items()))

    for address, n in index.items():
        target = targets[n]
        if address not in rows:
            done.add(n)
            continue
        members = tabs.get(target["labels"]["herdr.tab"], [])
        if address not in members or not all(map(matches, members)):
            items.append([n, 0, "held"])
            continue
        try:
            if preview or core.close(address):
                items.append([n, 0, "remove"])
                done.add(n)
            else:
                items.append([n, 0, "held"])
        except (OSError, ValueError, KeyError):
            items.append([n, 0, "failed"])

    candidates = any(targets[n]["closed"] and address not in rows for address, n in index.items())
    for pid, who in procs.inventory() if candidates else ():
        _, address, path, agent, launch = who
        n = index.get(address)
        if n is None or path != core.path or address in rows:
            continue
        target = targets[n]
        if not target["closed"] or agent != target["labels"]["agent"] or launch != target["labels"]["launch"]:
            continue
        if preview:
            items.append([n, pid, "remove"])
            continue
        sent = procs.send(pid, who, signal.SIGTERM)
        if sent == "sent":
            waiting.append((n, pid, who))
        elif sent == "failed":
            items.append([n, pid, "failed"])
            keep.add(n)

    if waiting:
        deadline = clock.monotonic_ns() + 5_000_000_000
        clock.sleep(5)
        try:
            fresh = snapshot(core)
        except (OSError, ValueError, KeyError, TypeError):
            fresh = None
        for n, pid, who in waiting:
            if fresh is None or clock.monotonic_ns() < deadline or who[1] in fresh:
                status = "failed"
            else:
                status = procs.send(pid, who, signal.SIGKILL)
            if status == "failed":
                keep.add(n)
            items.append([n, pid, "failed" if status == "failed" else "remove"])
    return {"items": items, "done": sorted(done - keep)}


if __name__ == "__main__":
    request = json.loads(sys.argv[1])
    print(json.dumps(tidy(Core(request["path"], request["machine"]), Processes(),
                          request["targets"], request["preview"])))
