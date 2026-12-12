-- The constraint and ledger entry were created in the same transaction. A
-- rewritten ledger or logical restore can lose that evidence. Leave an explicit
-- unknown boundary in that case, without changing any launch or quota.
WITH installed AS (
    SELECT m.xmin AS tid,
        age(m.xmin) BETWEEN 0 AND 2147483646
        AND EXISTS (
            SELECT FROM pg_catalog.pg_constraint c
            WHERE c.conrelid = 'temet_work.facts'::regclass
                AND c.conname = 'facts_kind_with_launch_safety_check'
                AND c.xmin = m.xmin
        )
        AND NOT EXISTS (
            SELECT FROM public.temet_work_migrations other
            WHERE other.version < m.version AND other.xmin = m.xmin
        ) AS proven
    FROM public.temet_work_migrations m WHERE m.version = '20261211180000'
), boundary AS (
    SELECT proven, (
        SELECT e.xid::text::numeric FROM temet_work.events e
        WHERE age(e.xmin) > age(installed.tid)
        ORDER BY e.xid DESC, e.position DESC LIMIT 1
    ) AS last_xid FROM installed
)
INSERT INTO temet_work.facts (kind, key, body, updated_at)
SELECT 'kept store', 'launch_safety', CASE WHEN proven THEN to_jsonb(last_xid) ELSE 'null'::jsonb END, now()
FROM boundary
WHERE (last_xid IS NOT NULL OR NOT proven) AND EXISTS (SELECT FROM temet_work.events)
ON CONFLICT (kind, key) DO NOTHING;
