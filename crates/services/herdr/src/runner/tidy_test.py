labels = {"agent": "vimes", "launch": "a" * 64, "owner": "temet-work", "herdr.tab": "watch"}
targets = [dict(terminal=t, closed=t == "t1", labels=labels) for t in ("t1", "t2", "t3")]
finished = dict(address="t2", labels=labels, state="finished")
identity = (12, "t1", "/watch", "vimes", labels["launch"])


class Fake:
    path, id = "/watch", "watch"

    def __init__(self, elapsed=5000):
        self.elapsed = elapsed
        self.rows = [finished]
        self.reads = self.scans = self.now = 0
        self.waits, self.signals, self.closed = [], [], []
        self.alive = {n: identity for n in (2, 3, 4)}
        self.alive.update({5: (12, "t3", *identity[2:]), 6: (12, "t1", "/other", *identity[3:]),
                           7: (*identity[:3], "carrot", identity[4]), 8: (*identity[:4], "b" * 64)})
        self.bad = {}

    def inventory(self):
        self.reads += 1
        if self.bad is None:
            raise OSError()
        return dict({"terminals": self.rows, "hidden_finished": 0}, **self.bad)

    def close(self, address):
        self.closed.append(address)
        return True

    def send(self, pid, who, sig):
        if self.alive.get(pid) != who:
            return "gone"
        self.signals.append((pid, sig, self.now))
        return "sent"

    def monotonic_ns(self):
        return self.now * 1_000_000

    def sleep(self, seconds):
        self.waits.append(seconds)
        self.now += self.elapsed
        del self.alive[3]
        self.alive[4] = (13, *identity[1:])


class Inventory:
    def __init__(self, fake):
        self.fake = fake

    def inventory(self):
        self.fake.scans += 1
        return list(self.fake.alive.items())

    def send(self, *args):
        return self.fake.send(*args)


def run(fake, preview=False):
    return tidy(fake, Inventory(fake), targets, preview, fake)


env = [b"HC_TERMINAL_ID=t1", b"HC_TERMINAL_SOCKET=/watch", b"TEMET_WORK_AGENT=vimes", b"TEMET_WORK_AGENT_TOKEN=watch"]
raw = struct.pack("=I", 2) + b"/bin/watch\0\0watch\0HC_TERMINAL_ID=t7\0" + b"\0".join(env)
assert environment(unpack_mac(raw)) == environment(env)
assert environment(env + env) is None
assert linux_info("2 (lancre) watch) S 1 " + "0 " * 17 + "21") == (1, 21, False)
fake = Fake()
preview = run(fake, True)
assert fake.reads == fake.scans == 1 and not (fake.waits or fake.signals or fake.closed)
assert len(preview["items"]) == 4
for elapsed in (4999, 5000):
    fake = Fake(elapsed)
    result = run(fake)
    assert fake.waits == [5] and fake.closed == ["t2"] and (fake.reads, fake.scans) == (2, 1)
    expected = [(pid, signal.SIGTERM, 0) for pid in (2, 3, 4)]
    if elapsed == 5000:
        expected.append((2, signal.SIGKILL, 5000))
        assert result == preview
    assert fake.signals == expected, (elapsed, fake.signals)

for bad in (None, {"terminals": [{}]}, {"terminals": [finished, finished]}, {"hidden_finished": 1},
            {"partial": True}, {"truncated": True}, {"core": {"id": "lancre"}},
            {"terminals": [dict(finished, core_id="lancre")]}):
    fake = Fake()
    fake.bad = bad
    try:
        run(fake)
        raise AssertionError(bad)
    except (KeyError, ValueError, OSError):
        pass
    assert not (fake.closed or fake.signals or fake.waits or fake.scans)

for extra in (dict(finished, address="t4"), dict(finished, address="t3", state="live"),
              dict(finished, address="t3", recovering=True),
              dict(finished, address="t3", labels=dict(labels, owner="lancre"))):
    fake = Fake()
    fake.rows += [extra, dict(finished, address="t1", state="live", labels={})]
    run(fake)
    assert not (fake.closed or fake.signals or fake.waits), extra
