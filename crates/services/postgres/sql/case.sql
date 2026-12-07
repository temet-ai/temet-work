-- One eval case of a project ($1) under its key ($2), whole, as (tbl, n, body, diff, text)
-- rows: the case with its diff and its text (its own, or else the client text its body's
-- text_key names), and, joined by its issue (a canary's: the case it copies), whether done
-- or open, the issue's plan, its review rounds by number, its rulings by decision number
-- and the notes its review and arbitrate stages wrote, in the order they were written. No
-- row when there is no such case. Through cases_pkey.
WITH c AS (
    SELECT k.body, k.diff,
        coalesce(k.text, (
            SELECT t.text FROM temet_work.texts t
            WHERE t.project = k.project AND t.key = k.body ->> 'text_key'
        )) AS text,
        k.project || '#' || coalesce(k.body ->> 'canary_of', k.key) AS issue
    FROM temet_work.cases k
    WHERE k.project = $1 AND k.key = $2 AND k.body IS NOT NULL
)
SELECT 'case' AS tbl, NULL::bigint AS n, c.body::text AS body, c.diff, c.text FROM c
UNION ALL SELECT 'plan', NULL, p.body::text, NULL, NULL
    FROM c JOIN temet_work.plans p ON p.key = c.issue
UNION ALL SELECT 'round', r.round, r.body::text, NULL, NULL
    FROM c JOIN temet_work.rounds r ON r.issue = c.issue
UNION ALL SELECT 'ruling', d.key::bigint, d.body::text, NULL, NULL
    FROM c JOIN temet_work.decisions d ON d.issue = c.issue AND d.kind = 'ruling'
UNION ALL SELECT 'note', n.ord, n.body::text, NULL, NULL
    FROM c JOIN temet_work.notes n ON n.issue = c.issue AND n.stage IN ('review', 'arbitrate')
