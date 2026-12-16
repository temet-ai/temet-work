-- What a daemon starts from, as (table, kind, key, round, body), in one snapshot: every
-- object but the plan, review rounds, notes, decisions and ended agents of a done
-- issue, and every client record and text without its body or text, which records.sql and
-- text.sql read, and every eval case without its diff and text, which cases.sql and case.sql
-- read. An experiment's outcome decision is the global stream's (temet-work#390),
-- so it loads even when its issue is done. Each stream's last number ('streams') and the oldest transaction still running
-- ('after') say where a reader of the events after the load starts. The number of the 'after' row
-- is the time of the last event in that order, in milliseconds since 1970. For each done issue that has a plan or rounds, a 'held_out' row says whether
-- it has a plan (body 'true' or 'false') and how many rounds (round), so the daemon knows they are kept and can remove them when the
-- issue is reopened. issue.sql reads a done issue's whole rows.
SELECT 'facts' AS tbl, kind, key, NULL::bigint AS n, body::text AS body FROM temet_work.facts
UNION ALL SELECT 'issues', '', key, NULL, body::text FROM temet_work.issues
UNION ALL SELECT 'plans', '', p.key, NULL, p.body::text FROM temet_work.plans p
    WHERE NOT EXISTS (SELECT 1 FROM temet_work.issues i WHERE i.key = p.key AND i.done)
UNION ALL SELECT 'rounds', '', r.issue, r.round, r.body::text FROM temet_work.rounds r
    WHERE NOT EXISTS (SELECT 1 FROM temet_work.issues i WHERE i.key = r.issue AND i.done)
UNION ALL SELECT 'held_out', '', i.key,
    (SELECT count(*) FROM temet_work.rounds r WHERE r.issue = i.key),
    (EXISTS (SELECT 1 FROM temet_work.plans p WHERE p.key = i.key))::text
    FROM temet_work.issues i
    WHERE i.done AND (EXISTS (SELECT 1 FROM temet_work.plans p WHERE p.key = i.key)
        OR EXISTS (SELECT 1 FROM temet_work.rounds r WHERE r.issue = i.key))
UNION ALL SELECT 'agents', a.kind, a.key, NULL, a.body::text FROM temet_work.agents a
    WHERE a.body -> 'state' IS DISTINCT FROM '"Ended"'::jsonb
        OR NOT EXISTS (SELECT 1 FROM temet_work.issues i WHERE i.key = a.issue AND i.done)
UNION ALL SELECT 'decisions', d.kind, d.key, NULL, d.body::text FROM temet_work.decisions d
    WHERE d.kind = 'experiment'
        OR NOT EXISTS (SELECT 1 FROM temet_work.issues i WHERE i.key = d.issue AND i.done)
UNION ALL SELECT 'rules', '', key, NULL, body::text FROM temet_work.rules
UNION ALL SELECT 'experiments', '', key, NULL, body::text FROM temet_work.experiments
UNION ALL SELECT 'writes', kind, key, NULL, body::text FROM temet_work.writes
UNION ALL SELECT 'projects', '', key, NULL, body::text FROM temet_work.projects
UNION ALL SELECT 'groups', '', key, NULL, body::text FROM temet_work.groups
UNION ALL SELECT 'folders', kind, key, NULL, body::text FROM temet_work.folders
UNION ALL SELECT 'workflows', '', key, NULL, body::text FROM temet_work.workflows
UNION ALL SELECT 'steps', '', issue, step, body::text FROM temet_work.steps
UNION ALL SELECT 'records', kind, project || ' ' || key, NULL, json_build_object('project',
    project, 'kind', kind, 'key', key, 'version', version, 'at_ms', at_ms,
    'body', CASE WHEN kind = 'order' AND (key = 'milestones' OR key LIKE 'issues/%') THEN body END)::text
    FROM temet_work.records
UNION ALL SELECT 'record_versions', '', project, NULL, version::text
    FROM temet_work.record_versions
UNION ALL SELECT 'texts', '', project || ' ' || key, NULL, json_build_object('project', project,
    'key', key, 'version', version, 'at_ms', at_ms, 'text', NULL)::text FROM temet_work.texts
UNION ALL SELECT 'leases', kind, project || '#' || key, NULL, body::text FROM temet_work.leases
UNION ALL SELECT 'case_projects', '', project, NULL, body::text FROM temet_work.case_projects
UNION ALL SELECT 'cases', '', project || '#' || key, NULL, body::text FROM temet_work.cases
    WHERE body IS NOT NULL
UNION ALL SELECT 'streams', '', s.stream, s.seq, '' FROM temet_work.streams s
UNION ALL SELECT 'after', '', pg_snapshot_xmin(pg_current_snapshot())::text,
    (SELECT (extract(epoch FROM e.at) * 1000)::bigint FROM temet_work.events e
        ORDER BY e.xid DESC, e.position DESC LIMIT 1), ''
UNION ALL SELECT 'notes', n.kind, n.id::text, n.round, n.body::text FROM temet_work.notes n
    WHERE NOT EXISTS (SELECT 1 FROM temet_work.issues i WHERE i.key = n.issue AND i.done)
