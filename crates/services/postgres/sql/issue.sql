-- One issue's rows ($1, as project#key), as load.sql gives them: the issue, its plan, its
-- review rounds, its notes, its decisions and the agents that worked on it, whether or not
-- it is done.
SELECT 'issues' AS tbl, '' AS kind, key, NULL::bigint AS n, body::text AS body
    FROM temet_work.issues WHERE key = $1
UNION ALL SELECT 'plans', '', key, NULL, body::text FROM temet_work.plans WHERE key = $1
UNION ALL SELECT 'rounds', '', issue, round, body::text FROM temet_work.rounds WHERE issue = $1
UNION ALL SELECT 'notes', kind, id::text, round, body::text FROM temet_work.notes WHERE issue = $1
UNION ALL SELECT 'decisions', kind, key, NULL, body::text FROM temet_work.decisions
    WHERE issue = $1
UNION ALL SELECT 'agents', kind, key, NULL, body::text FROM temet_work.agents WHERE issue = $1
