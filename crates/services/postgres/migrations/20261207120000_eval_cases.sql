-- A project's eval cases (temet-work#388). `case_projects` holds each project whose cases a
-- person asked for, its body the pass and listing times the daemon keeps. `cases` holds each
-- case under its project and key (an issue's tracker key, or `canary-N`): its body is the
-- case as the daemon keeps it in memory, and `diff` and `text` the merged diff and the issue's
-- text, which only the store keeps and which the daemon reads from here, never loads. A case's
-- body and its diff and text are put apart, in either order, so each may be null until the
-- other's put arrives: a row put again without one keeps the one it has. Neither table is
-- in the read schema: only a person reads cases, through the daemon.
CREATE TABLE temet_work.case_projects (
    project text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

CREATE TABLE temet_work.cases (
    project text NOT NULL,
    key text NOT NULL,
    body jsonb,
    diff text,
    text text,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    PRIMARY KEY (project, key)
);
