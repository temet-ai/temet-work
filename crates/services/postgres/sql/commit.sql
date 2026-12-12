-- Keeps a run of batches, all or none, in one statement: their events, numbered on in each
-- stream; each stream's last number; and each object's last version, or its removal. It
-- gives the notification for each stream it wrote, which notify.sql sends. It first locks the claims it writes under, in key order, and
-- counts those still the daemon's at the epoch it holds; every write runs behind that
-- count, so a claim another daemon took over writes nothing and is named in `lost`. A stream
-- it writes whose claim another daemon holds, lapsed or not, writes nothing either and is
-- named in `theirs`. The claim decides who writes; each stream's last number guards a
-- handover. After the claims it locks the `streams` row of each guarded stream, in key
-- order, and a stream whose last number is not the one the daemon last applied writes
-- nothing either and is named in `stale`: a daemon that took a claim over before it applied
-- the last holder's last events loads again and decides anew.
--
-- An object put with the body its row already holds leaves the row as it is: each upsert
-- updates only when what it would write differs, so a batch that puts an unchanged fact or
-- issue again, as a daemon that gains a claim does with every row under it, writes no new
-- row version and leaves the row's position and seq at the write that last changed it.
--
-- $1 daemon; $2-$4 the claims to check (kind, key, epoch); $5-$11 the events in order
-- (stream, time in ms, kind, project, issue, agent, body); $12-$17 the objects put (table,
-- kind, key, round, body, the number of the event after which it was put, 0 for none);
-- $18-$21 the objects removed (table, kind, key, round); $22-$25 every guarded stream
-- (kind, key, last number applied or zero, whether the batch writes it).
WITH wanted AS (
    SELECT w.kind, w.key, w.epoch
    FROM unnest($2::text[], $3::text[], $4::bigint[]) AS w(kind, key, epoch)
), guarded AS (
    SELECT * FROM unnest($22::text[], $23::text[], $24::bigint[], $25::boolean[])
        AS g(kind, key, seq, writes)
), written AS (
    SELECT kind, key FROM guarded WHERE writes
), locked AS (
    SELECT c.kind, c.key, c.daemon, c.epoch
    FROM temet_work.claims c
    WHERE (c.kind, c.key) IN (SELECT kind, key FROM wanted UNION SELECT kind, key FROM written)
    ORDER BY c.kind, c.key
    FOR SHARE
), lost AS (
    SELECT w.kind, w.key, w.epoch
    FROM wanted w
    LEFT JOIN locked l ON l.kind = w.kind AND l.key = w.key
    WHERE l.key IS NULL OR l.daemon IS DISTINCT FROM $1 OR l.epoch <> w.epoch
), theirs AS (
    SELECT l.kind, l.key, l.daemon
    FROM locked l
    JOIN written w ON w.kind = l.kind AND w.key = l.key
    WHERE l.daemon IS NOT NULL AND l.daemon <> $1
), seqs_now AS (
    -- The condition on `locked` takes the claims' locks first, so every commit takes its
    -- locks in one order.
    SELECT s.stream, s.seq
    FROM temet_work.streams s
    WHERE s.stream IN (SELECT kind || ':' || key FROM guarded)
        AND (SELECT count(*) FROM locked) >= 0
    ORDER BY s.stream
    FOR UPDATE
), stale AS (
    SELECT w.kind, w.key, coalesce(c.seq, 0) AS seq, w.seq AS expected
    FROM guarded w
    LEFT JOIN seqs_now c ON c.stream = w.kind || ':' || w.key
    WHERE coalesce(c.seq, 0) <> w.seq
), ok AS (
    SELECT NOT EXISTS (SELECT 1 FROM lost) AND NOT EXISTS (SELECT 1 FROM theirs)
        AND NOT EXISTS (SELECT 1 FROM stale) AS ok
), ev AS (
    SELECT e.stream, e.at_ms, e.kind, e.project, e.issue, e.agent, e.body, e.ord
    FROM unnest($5::text[], $6::bigint[], $7::text[], $8::text[], $9::text[], $10::text[], $11::text[])
        WITH ORDINALITY AS e(stream, at_ms, kind, project, issue, agent, body, ord)
), numbered AS (
    SELECT ev.*, coalesce(s.seq, 0) + row_number() OVER (PARTITION BY ev.stream ORDER BY ev.ord) AS seq
    FROM ev
    LEFT JOIN temet_work.streams s ON s.stream = ev.stream
), ins AS (
    INSERT INTO temet_work.events (stream, seq, at, kind, project, issue, agent, daemon, body)
    SELECT stream, seq, to_timestamp(at_ms::double precision / 1000), kind, project, issue,
        agent, $1, body::jsonb
    FROM numbered
    WHERE (SELECT ok FROM ok)
    ORDER BY ord
    RETURNING position, xid, stream, seq, kind
), last_seqs AS (
    INSERT INTO temet_work.streams (stream, seq)
    SELECT stream, max(seq) FROM numbered WHERE (SELECT ok FROM ok) GROUP BY stream
    ON CONFLICT (stream) DO UPDATE SET seq = excluded.seq
), puts AS (
    SELECT p.tbl, p.kind, p.key, p.n, p.body::jsonb AS body, i.position, n.seq
    FROM unnest($12::text[], $13::text[], $14::text[], $15::bigint[], $16::text[], $17::bigint[])
        AS p(tbl, kind, key, n, body, ev)
    LEFT JOIN numbered n ON n.ord = p.ev
    LEFT JOIN ins i ON i.stream = n.stream AND i.seq = n.seq
    WHERE (SELECT ok FROM ok)
), dels AS (
    SELECT d.tbl, d.kind, d.key, d.n
    FROM unnest($18::text[], $19::text[], $20::text[], $21::bigint[]) AS d(tbl, kind, key, n)
    WHERE (SELECT ok FROM ok)
), put_facts AS (
    INSERT INTO temet_work.facts (kind, key, body, updated_at, position, seq)
    SELECT kind, key, body, now(), position, seq FROM puts WHERE tbl = 'facts'
    ON CONFLICT (kind, key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.facts.body IS DISTINCT FROM excluded.body
), put_issues AS (
    INSERT INTO temet_work.issues (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'issues'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.issues.body IS DISTINCT FROM excluded.body
), put_plans AS (
    INSERT INTO temet_work.plans (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'plans'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.plans.body IS DISTINCT FROM excluded.body
), put_rounds AS (
    INSERT INTO temet_work.rounds (issue, round, body, updated_at, position, seq)
    SELECT key, n, body, now(), position, seq FROM puts WHERE tbl = 'rounds'
    ON CONFLICT (issue, round) DO UPDATE SET body = excluded.body,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE temet_work.rounds.body IS DISTINCT FROM excluded.body
), put_agents AS (
    INSERT INTO temet_work.agents (key, kind, body, updated_at, position, seq)
    SELECT key, kind, body, now(), position, seq FROM puts WHERE tbl = 'agents'
    ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, body = excluded.body,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.agents.kind, temet_work.agents.body) IS DISTINCT FROM (excluded.kind, excluded.body)
), put_decisions AS (
    INSERT INTO temet_work.decisions (key, kind, body, updated_at, position, seq)
    SELECT key, kind, body, now(), position, seq FROM puts WHERE tbl = 'decisions'
    ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, body = excluded.body,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.decisions.kind, temet_work.decisions.body) IS DISTINCT FROM (excluded.kind, excluded.body)
), put_rules AS (
    INSERT INTO temet_work.rules (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'rules'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.rules.body IS DISTINCT FROM excluded.body
), put_experiments AS (
    INSERT INTO temet_work.experiments (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'experiments'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.experiments.body IS DISTINCT FROM excluded.body
), put_writes AS (
    INSERT INTO temet_work.writes (key, kind, body, updated_at, position, seq)
    SELECT key, kind, body, now(), position, seq FROM puts WHERE tbl = 'writes'
    ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, body = excluded.body,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.writes.kind, temet_work.writes.body) IS DISTINCT FROM (excluded.kind, excluded.body)
), put_projects AS (
    INSERT INTO temet_work.projects (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'projects'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.projects.body IS DISTINCT FROM excluded.body
), put_groups AS (
    INSERT INTO temet_work.groups (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'groups'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.groups.body IS DISTINCT FROM excluded.body
), put_folders AS (
    INSERT INTO temet_work.folders (key, kind, body, updated_at, position, seq)
    SELECT key, kind, body, now(), position, seq FROM puts WHERE tbl = 'folders'
    ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, body = excluded.body,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.folders.kind, temet_work.folders.body) IS DISTINCT FROM (excluded.kind, excluded.body)
), put_workflows AS (
    INSERT INTO temet_work.workflows (key, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'workflows'
    ON CONFLICT (key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.workflows.body IS DISTINCT FROM excluded.body
), put_steps AS (
    INSERT INTO temet_work.steps (issue, step, stage, machine, started_ms, ended_ms, until_ms,
        body, updated_at, position, seq)
    SELECT key, n, body ->> 'stage', body ->> 'machine', (body ->> 'started_ms')::bigint,
        (body ->> 'ended_ms')::bigint, (body ->> 'until_ms')::bigint, body, now(), position, seq
    FROM puts WHERE tbl = 'steps'
    ON CONFLICT (issue, step) DO UPDATE SET stage = excluded.stage, machine = excluded.machine,
        started_ms = excluded.started_ms, ended_ms = excluded.ended_ms,
        until_ms = excluded.until_ms, body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
    WHERE temet_work.steps.body IS DISTINCT FROM excluded.body
), put_records AS (
    -- A record put again without its body, as a daemon that gains a project's claim puts
    -- them, keeps the body it has.
    INSERT INTO temet_work.records (project, kind, key, version, at_ms, body, updated_at,
        position, seq)
    SELECT body ->> 'project', body ->> 'kind', body ->> 'key', (body ->> 'version')::bigint,
        (body ->> 'at_ms')::bigint, nullif(body -> 'body', 'null'::jsonb), now(), position, seq
    FROM puts WHERE tbl = 'records'
    ON CONFLICT (project, kind, key) DO UPDATE SET version = excluded.version,
        at_ms = excluded.at_ms, body = coalesce(excluded.body, temet_work.records.body),
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.records.version, temet_work.records.at_ms)
            IS DISTINCT FROM (excluded.version, excluded.at_ms)
        OR (excluded.body IS NOT NULL AND excluded.body IS DISTINCT FROM temet_work.records.body)
), put_record_versions AS (
    INSERT INTO temet_work.record_versions (project, version, updated_at, position, seq)
    SELECT key, (body #>> '{}')::bigint, now(), position, seq FROM puts
    WHERE tbl = 'record_versions'
    ON CONFLICT (project) DO UPDATE SET version = excluded.version,
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE temet_work.record_versions.version IS DISTINCT FROM excluded.version
), put_texts AS (
    -- The same for a text put again without its text.
    INSERT INTO temet_work.texts (project, key, version, at_ms, text, updated_at, position, seq)
    SELECT body ->> 'project', body ->> 'key', (body ->> 'version')::bigint,
        (body ->> 'at_ms')::bigint, body ->> 'text', now(), position, seq
    FROM puts WHERE tbl = 'texts'
    ON CONFLICT (project, key) DO UPDATE SET version = excluded.version,
        at_ms = excluded.at_ms, text = coalesce(excluded.text, temet_work.texts.text),
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
    WHERE (temet_work.texts.version, temet_work.texts.at_ms)
            IS DISTINCT FROM (excluded.version, excluded.at_ms)
        OR (excluded.text IS NOT NULL AND excluded.text IS DISTINCT FROM temet_work.texts.text)
), put_leases AS (
    INSERT INTO temet_work.leases (project, kind, key, machine, pid, epoch, until_ms, body,
        updated_at, position, seq)
    SELECT body ->> 'project', body ->> 'kind', body ->> 'key', body -> 'holder' ->> 'machine',
        (body -> 'holder' ->> 'pid')::bigint, (body ->> 'epoch')::bigint,
        (body ->> 'until_ms')::bigint, body, now(), position, seq
    FROM puts WHERE tbl = 'leases'
    ON CONFLICT (project, kind, key) DO UPDATE SET machine = excluded.machine,
        pid = excluded.pid, epoch = excluded.epoch, until_ms = excluded.until_ms,
        body = excluded.body, updated_at = excluded.updated_at, position = excluded.position,
        seq = excluded.seq
    WHERE temet_work.leases.body IS DISTINCT FROM excluded.body
), put_notes AS (
    -- A note is written once and never changed: the same id again keeps the first.
    INSERT INTO temet_work.notes (id, issue, kind, stage, round, session, at, body, position, seq)
    SELECT key::uuid, (body -> 'issue' ->> 'project') || '#' || (body -> 'issue' ->> 'key'),
        kind, body ->> 'stage', n, body ->> 'session', now(), body, position, seq
    FROM puts WHERE tbl = 'notes'
    ON CONFLICT (id) DO NOTHING
), put_case_projects AS (
    INSERT INTO temet_work.case_projects (project, body, updated_at, position, seq)
    SELECT key, body, now(), position, seq FROM puts WHERE tbl = 'case_projects'
    ON CONFLICT (project) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at,
        position = excluded.position, seq = excluded.seq
), case_rows AS (
    -- A case's body ('cases') and its diff and text ('case_bodies') are put apart, in
    -- either order and in one commit or two, and kept in one row: one insert writes both,
    -- since one statement may write a row once. Each names its case in its body.
    SELECT coalesce(m.project, b.project) AS project, coalesce(m.key, b.key) AS key,
        m.body, b.diff, b.text, coalesce(m.position, b.position) AS position,
        coalesce(m.seq, b.seq) AS seq
    FROM (SELECT body ->> 'project' AS project, body ->> 'key' AS key, body, position, seq
        FROM puts WHERE tbl = 'cases') m
    FULL JOIN (SELECT body ->> 'project' AS project, body ->> 'key' AS key,
            body ->> 'diff' AS diff, body ->> 'text' AS text, position, seq
        FROM puts WHERE tbl = 'case_bodies') b
        ON b.project = m.project AND b.key = m.key
), put_cases AS (
    -- A row put again without its body, diff or text keeps the one it has.
    INSERT INTO temet_work.cases (project, key, body, diff, text, updated_at, position, seq)
    SELECT project, key, body, diff, text, now(), position, seq FROM case_rows
    ON CONFLICT (project, key) DO UPDATE SET
        body = coalesce(excluded.body, temet_work.cases.body),
        diff = coalesce(excluded.diff, temet_work.cases.diff),
        text = coalesce(excluded.text, temet_work.cases.text),
        updated_at = excluded.updated_at, position = excluded.position, seq = excluded.seq
), del_facts AS (
    DELETE FROM temet_work.facts t USING dels d
    WHERE d.tbl = 'facts' AND t.kind = d.kind AND t.key = d.key
), del_issues AS (
    DELETE FROM temet_work.issues t USING dels d WHERE d.tbl = 'issues' AND t.key = d.key
), del_plans AS (
    DELETE FROM temet_work.plans t USING dels d WHERE d.tbl = 'plans' AND t.key = d.key
), del_rounds AS (
    DELETE FROM temet_work.rounds t USING dels d
    WHERE d.tbl = 'rounds' AND t.issue = d.key AND t.round = d.n
), del_agents AS (
    DELETE FROM temet_work.agents t USING dels d WHERE d.tbl = 'agents' AND t.key = d.key
), del_decisions AS (
    DELETE FROM temet_work.decisions t USING dels d WHERE d.tbl = 'decisions' AND t.key = d.key
), del_rules AS (
    DELETE FROM temet_work.rules t USING dels d WHERE d.tbl = 'rules' AND t.key = d.key
), del_experiments AS (
    DELETE FROM temet_work.experiments t USING dels d
    WHERE d.tbl = 'experiments' AND t.key = d.key
), del_writes AS (
    DELETE FROM temet_work.writes t USING dels d WHERE d.tbl = 'writes' AND t.key = d.key
), del_projects AS (
    DELETE FROM temet_work.projects t USING dels d WHERE d.tbl = 'projects' AND t.key = d.key
), del_groups AS (
    DELETE FROM temet_work.groups t USING dels d WHERE d.tbl = 'groups' AND t.key = d.key
), del_folders AS (
    DELETE FROM temet_work.folders t USING dels d WHERE d.tbl = 'folders' AND t.key = d.key
), del_workflows AS (
    DELETE FROM temet_work.workflows t USING dels d WHERE d.tbl = 'workflows' AND t.key = d.key
), del_steps AS (
    DELETE FROM temet_work.steps t USING dels d
    WHERE d.tbl = 'steps' AND t.issue = d.key AND t.step = d.n
), del_records AS (
    -- A record's row is named `project key`; a key holds no space.
    DELETE FROM temet_work.records t USING dels d
    WHERE d.tbl = 'records' AND t.kind = d.kind
        AND t.project = regexp_replace(d.key, ' [^ ]*$', '')
        AND t.key = substring(d.key FROM '[^ ]*$') COLLATE "C"
), del_record_versions AS (
    DELETE FROM temet_work.record_versions t USING dels d
    WHERE d.tbl = 'record_versions' AND t.project = d.key
), del_texts AS (
    DELETE FROM temet_work.texts t USING dels d
    WHERE d.tbl = 'texts' AND t.project = regexp_replace(d.key, ' [^ ]*$', '')
        AND t.key = substring(d.key FROM '[^ ]*$')
), del_leases AS (
    DELETE FROM temet_work.leases t USING dels d
    WHERE d.tbl = 'leases' AND t.kind = d.kind AND t.project || '#' || t.key = d.key
), del_case_projects AS (
    DELETE FROM temet_work.case_projects t USING dels d
    WHERE d.tbl = 'case_projects' AND t.project = d.key
), del_cases AS (
    -- A case's row is named `project#key`; a project id holds no `#`.
    DELETE FROM temet_work.cases t USING dels d
    WHERE d.tbl = 'cases' AND t.project || '#' || t.key = d.key
), del_case_bodies AS (
    -- A case's diff and text removed leave its body.
    UPDATE temet_work.cases t SET diff = NULL, text = NULL, updated_at = now()
    FROM dels d
    WHERE d.tbl = 'case_bodies' AND t.project || '#' || t.key = d.key
)
SELECT
    (SELECT ok FROM ok) AS ok,
    (SELECT array_agg(l.kind || ' ' || l.key || ' ' || l.epoch ORDER BY l.kind, l.key) FROM lost l) AS lost,
    (SELECT array_agg(t.kind || ' ' || t.key || ' ' || t.daemon ORDER BY t.kind, t.key) FROM theirs t) AS theirs,
    (SELECT array_agg(s.kind || ' ' || s.key || ' ' || s.seq || ' ' || s.expected
        ORDER BY s.kind, s.key) FROM stale s) AS stale,
    -- Each stream's last number as this commit left it, for the daemon's next one.
    (SELECT array_agg(i.stream || ' ' || i.seq ORDER BY i.stream)
     FROM (SELECT stream, max(seq) AS seq FROM ins GROUP BY stream) i) AS seqs,
    -- What notify.sql sends once this has committed, one per stream.
    (SELECT array_agg(json_build_object(
        'stream', s.stream, 'xid', s.xid::text, 'position', s.position, 'kinds', s.kinds)::text
        ORDER BY s.stream)
     FROM (
        SELECT stream, max(xid) AS xid, max(position) AS position,
            array_agg(DISTINCT kind ORDER BY kind) AS kinds
        FROM ins GROUP BY stream
     ) s
     WHERE (SELECT ok FROM ok)) AS notes
