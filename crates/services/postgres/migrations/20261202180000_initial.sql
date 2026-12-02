-- temet-work's store: the events in the order they were kept, each stream's last number,
-- the claims, and one table for each kind of object that changes on its own. Every object
-- table holds the object's serde form as jsonb, the position and stream number of the event
-- that last changed it, and the columns queries filter on. Only the daemon's role writes here.

CREATE SCHEMA temet_work;

CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- Every transaction on this database ends within 15 s, whoever opens it; each pool and the
-- migrations set a shorter limit of their own.
DO $$
BEGIN
    EXECUTE format('ALTER DATABASE %I SET transaction_timeout = %L', current_database(), '15s');
END
$$;

-- What happened, append-only apart from retention. A reader's cursor is (xid, position): it
-- reads only events of transactions older than the oldest one still running, so a slow
-- transaction's events are never passed over.
CREATE TABLE temet_work.events (
    position bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    xid xid8 NOT NULL DEFAULT pg_current_xact_id(),
    stream text NOT NULL,
    seq bigint NOT NULL,
    id uuid NOT NULL DEFAULT uuidv7() UNIQUE,
    at timestamptz NOT NULL,
    kind text NOT NULL,
    project text,
    issue text,
    agent text,
    daemon text NOT NULL,
    body jsonb NOT NULL,
    UNIQUE (stream, seq)
);
CREATE INDEX events_by_xid ON temet_work.events (xid, position);
CREATE INDEX events_by_kind ON temet_work.events (kind, xid, position);
CREATE INDEX events_by_issue ON temet_work.events (issue, position);
CREATE INDEX events_by_issue_kind ON temet_work.events (issue, kind, position);

-- Each stream's last number, written by the commit that adds to it.
CREATE TABLE temet_work.streams (
    stream text PRIMARY KEY,
    seq bigint NOT NULL
);

-- Leases on streams: global, a project's own, or an issue's.
CREATE TABLE temet_work.claims (
    kind text NOT NULL CHECK (kind IN ('global', 'project', 'issue')),
    key text NOT NULL,
    daemon text,
    epoch bigint NOT NULL,
    until timestamptz NOT NULL,
    PRIMARY KEY (kind, key)
);

-- Small state no command filters, by kind and key.
CREATE TABLE temet_work.facts (
    kind text NOT NULL CHECK (kind IN (
        'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
        'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
        'investigation', 'activity', 'person_stop', 'setting', 'counters') OR kind LIKE 'kept %'),
    key text NOT NULL,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (kind, key)
);

-- An issue without its plan and review rounds, with when it last changed.
CREATE TABLE temet_work.issues (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    project text GENERATED ALWAYS AS (split_part(key, '#', 1)) STORED,
    stage text GENERATED ALWAYS AS (
        CASE jsonb_typeof(body -> 'issue' -> 'stage')
            WHEN 'string' THEN body -> 'issue' ->> 'stage'
            ELSE jsonb_path_query_first(body -> 'issue' -> 'stage', '$.keyvalue().key') #>> '{}'
        END) STORED,
    done boolean GENERATED ALWAYS AS (body -> 'issue' ->> 'stage' IS NOT DISTINCT FROM 'Done') STORED,
    ord bigint GENERATED ALWAYS AS ((body -> 'issue' ->> 'order')::bigint) STORED
);
CREATE INDEX issues_by_stage ON temet_work.issues (project, stage, ord, key);

CREATE TABLE temet_work.plans (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

-- One row per review round, by its place in the issue's rounds from 0.
CREATE TABLE temet_work.rounds (
    issue text NOT NULL,
    round bigint NOT NULL,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (issue, round)
);

-- An agent; its kind is its role.
CREATE TABLE temet_work.agents (
    key text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('refiner', 'author', 'reviewer', 'arbiter', 'investigator')),
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    issue text GENERATED ALWAYS AS (
        (body -> 'issue' ->> 'project') || '#' || (body -> 'issue' ->> 'key')) STORED
);
CREATE INDEX agents_by_issue ON temet_work.agents (issue, kind);

-- A decision: an arbiter's ruling or another choice.
CREATE TABLE temet_work.decisions (
    key text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('ruling', 'choice')),
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    issue text GENERATED ALWAYS AS (
        (body -> 'issue' ->> 'project') || '#' || (body -> 'issue' ->> 'key')) STORED
);
CREATE INDEX decisions_by_issue ON temet_work.decisions (issue, kind);

CREATE TABLE temet_work.rules (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

-- What an agent learned on an issue. Written from step 4 of temet-work#312 on. `ord` is
-- the order notes were written in: the daemon's count of applied events when it applied
-- each, which no two notes share, where several notes of one commit share its position.
-- Pages of notes start after the last one read in this order.
CREATE TABLE temet_work.notes (
    id uuid PRIMARY KEY,
    issue text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('result', 'finding', 'tried', 'handoff')),
    stage text,
    round bigint,
    session text,
    at timestamptz NOT NULL,
    body jsonb NOT NULL,
    position bigint,
    seq bigint,
    words tsvector GENERATED ALWAYS AS (to_tsvector('english', coalesce(body ->> 'text', ''))) STORED,
    ord bigint GENERATED ALWAYS AS ((body ->> 'at')::bigint) STORED
);
CREATE INDEX notes_by_issue ON temet_work.notes (issue, kind, position);
CREATE INDEX notes_in_order ON temet_work.notes (issue, ord);
CREATE INDEX notes_by_words ON temet_work.notes USING gin (words);
CREATE INDEX notes_by_text ON temet_work.notes USING gin ((body ->> 'text') gin_trgm_ops);

-- What a note points at: a pull request, a commit, a decision.
CREATE TABLE temet_work.note_refs (
    note uuid NOT NULL REFERENCES temet_work.notes (id) ON DELETE CASCADE,
    kind text NOT NULL,
    key text NOT NULL,
    PRIMARY KEY (note, kind, key)
);
CREATE INDEX note_refs_by_target ON temet_work.note_refs (kind, key);

-- An outside client's write; its kind is the write's.
CREATE TABLE temet_work.writes (
    key text PRIMARY KEY,
    kind text NOT NULL,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

CREATE TABLE temet_work.projects (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

CREATE TABLE temet_work.groups (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

-- A work folder; its kind is the kind of checkout.
CREATE TABLE temet_work.folders (
    key text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('clone', 'worktree', 'main')),
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);
