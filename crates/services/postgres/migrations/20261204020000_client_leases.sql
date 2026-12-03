-- A project's client leases (temet-work#350): a lock an outside client takes on a project
-- under a kind and key of its own, one row per lease, keyed by project, kind and key. The row
-- stays when the lease is given or lapses, with no holder, so the next holder gets the epoch
-- after its last. The body is the lease as the daemon keeps it; its holder's machine and pid,
-- its epoch and its term are columns beside it. A renewal writes nothing: the term here is
-- the one its last take gave, and the daemon that keeps the project's leases holds the
-- renewed one in memory.
CREATE TABLE temet_work.leases (
    project text NOT NULL,
    kind text NOT NULL,
    key text NOT NULL,
    machine text,
    pid bigint,
    epoch bigint NOT NULL,
    until_ms bigint NOT NULL,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (project, kind, key)
);
