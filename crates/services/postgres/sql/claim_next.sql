-- Takes the claim on the first ready issue of the projects in $1, in the tracker's order,
-- whose claim is free or lapsed, for daemon $2, for $3 seconds. The issue's row is locked
-- with SKIP LOCKED, so two daemons claiming at once never wait on each other: the second
-- passes over the issue the first is taking.
WITH pick AS (
    SELECT i.key
    FROM temet_work.issues i
    LEFT JOIN temet_work.claims c ON c.kind = 'issue' AND c.key = i.key
    WHERE i.project = ANY ($1::text[]) AND i.stage = 'Ready'
        AND (c.key IS NULL OR c.daemon IS NULL OR c.until < now())
    ORDER BY i.ord, i.key
    LIMIT 1
    FOR UPDATE OF i SKIP LOCKED
), taken AS (
    INSERT INTO temet_work.claims AS c (kind, key, daemon, epoch, until)
    SELECT 'issue', key, $2, 1, now() + make_interval(secs => $3::double precision)
    FROM pick
    ON CONFLICT (kind, key) DO UPDATE
        SET daemon = excluded.daemon, epoch = c.epoch + 1, until = excluded.until
        WHERE c.daemon IS NULL OR c.until < now()
    RETURNING c.key, c.epoch, c.until
)
SELECT key, epoch, (extract(epoch FROM until) * 1000)::bigint AS until_ms FROM taken
