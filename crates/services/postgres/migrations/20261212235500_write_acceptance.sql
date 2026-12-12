-- Replay counts the first request for each id, including writes pruned from the object table.
WITH first_ask AS (
    SELECT DISTINCT ON (body #>> '{WriteAsked,id}')
        body #>> '{WriteAsked,id}' AS id, xid, position
    FROM temet_work.events
    WHERE kind = 'WriteAsked'
    ORDER BY body #>> '{WriteAsked,id}', xid, position
), numbered AS (
    SELECT id, row_number() OVER (ORDER BY xid, position) AS accepted
    FROM first_ask
), backfill AS (
    UPDATE temet_work.writes w
    SET body = w.body || jsonb_build_object('accepted', n.accepted)
    FROM numbered n
    WHERE w.key = n.id
)
INSERT INTO temet_work.facts AS f (kind, key, body, updated_at)
SELECT 'counters', '', jsonb_build_object('writes', count(*)), now()
FROM numbered
HAVING count(*) > 0
ON CONFLICT (kind, key) DO UPDATE SET body = f.body || excluded.body;
