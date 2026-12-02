-- What a person or a tool outside the daemon may read: views over the store in a schema of
-- their own, for the role temet_work_read, which may read them and nothing else. A view
-- reads with its owner's rights, so the reader needs none on temet_work itself, and it is
-- granted only SELECT, so it cannot write through a view either. Agents' secrets, claims
-- and events' bodies stay out.

CREATE SCHEMA temet_work_read;

-- Each issue: its stage and title, and whether it is done.
CREATE VIEW temet_work_read.issues AS
SELECT key, project, stage, done, body -> 'issue' ->> 'title' AS title, updated_at
FROM temet_work.issues;

-- Each note, with its text.
CREATE VIEW temet_work_read.notes AS
SELECT id, issue, kind, stage, round, session, at, body ->> 'text' AS text, position
FROM temet_work.notes;

-- Each decision, with the question, the choice and the reason, as the daemon keeps it.
CREATE VIEW temet_work_read.decisions AS
SELECT key, kind, issue, body, updated_at FROM temet_work.decisions;

-- What happened, without each event's body: when, in which stream, of what kind, about
-- which project, issue and agent.
CREATE VIEW temet_work_read.events AS
SELECT position, stream, seq, at, kind, project, issue, agent FROM temet_work.events;

-- The role is made by scripts/postgres-server with a login and a read-only default. Here
-- it is made without a login when it does not exist and this migration may make roles, and
-- left alone when it may not.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'temet_work_read') THEN
        BEGIN
            CREATE ROLE temet_work_read NOLOGIN;
        EXCEPTION WHEN insufficient_privilege THEN
            RAISE NOTICE 'temet_work_read does not exist and this role may not make it';
        END;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'temet_work_read') THEN
        EXECUTE 'REVOKE ALL ON SCHEMA temet_work FROM temet_work_read';
        EXECUTE 'REVOKE ALL ON ALL TABLES IN SCHEMA temet_work FROM temet_work_read';
        EXECUTE 'GRANT USAGE ON SCHEMA temet_work_read TO temet_work_read';
        EXECUTE 'GRANT SELECT ON ALL TABLES IN SCHEMA temet_work_read TO temet_work_read';
    END IF;
END
$$;
