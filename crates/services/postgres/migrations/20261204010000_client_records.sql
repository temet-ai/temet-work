-- A client's records and texts (temet-work#351). A record is a JSON body a person or an
-- outside client keeps under a project ('' for the machine's own), a kind and a key; its
-- version is its project's counter when it was set, so a project's records newest write
-- first are its versions from the highest down. A text is a long text under a project and a
-- key, with a version of its own. The daemon keeps each one's version and time in memory and
-- reads bodies and texts from here: a body or text is null only for a row put again without
-- one, which keeps the one it has.
CREATE TABLE temet_work.records (
    project text NOT NULL,
    kind text NOT NULL,
    -- In byte order, so a read of the keys that start with a prefix is a range of
    -- the primary key.
    key text COLLATE "C" NOT NULL,
    version bigint NOT NULL,
    at_ms bigint NOT NULL,
    body jsonb,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (project, kind, key)
);
-- One kind of a project, newest first.
CREATE INDEX records_newest ON temet_work.records (project, kind, version DESC);

-- The highest record version each project has given, so a key set again after its
-- removal never comes back at a version a client read before.
CREATE TABLE temet_work.record_versions (
    project text PRIMARY KEY,
    version bigint NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

CREATE TABLE temet_work.texts (
    project text NOT NULL,
    key text NOT NULL,
    version bigint NOT NULL,
    at_ms bigint NOT NULL,
    text text,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (project, key)
);
