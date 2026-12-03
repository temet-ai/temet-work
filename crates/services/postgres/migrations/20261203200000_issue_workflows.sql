-- An issue's workflow, as a person or an outside client set it last (temet-work#347), one
-- row per issue, keyed by the issue as project#key. The body is the workflow as the
-- daemon keeps it: its stages as the client sent them, `planned`, `runs` and `at_ms`.
-- A project's issues are found by `project`.
CREATE TABLE temet_work.workflows (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    project text GENERATED ALWAYS AS (split_part(key, '#', 1)) STORED
);
CREATE INDEX workflows_by_project ON temet_work.workflows (project);
