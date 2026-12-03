-- An issue's steps (temet-work#349): each run of a stage of its workflow, one session or
-- command, one row per step, keyed by the issue as project#key and the step's number. The
-- body is the step as the daemon keeps it; its stage, machine and times are columns beside
-- it. A project's open steps are found by `project` where `ended_ms` is null.
CREATE TABLE temet_work.steps (
    issue text NOT NULL,
    step bigint NOT NULL,
    stage text NOT NULL,
    machine text NOT NULL,
    started_ms bigint NOT NULL,
    ended_ms bigint,
    until_ms bigint,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint,
    project text GENERATED ALWAYS AS (split_part(issue, '#', 1)) STORED,
    PRIMARY KEY (issue, step)
);
CREATE INDEX steps_open_by_project ON temet_work.steps (project) WHERE ended_ms IS NULL;
