-- Takes the claim on one stream ($1 kind, $2 key) for daemon $3, for $4 seconds: a claim
-- that is free or already the daemon's is taken, and a new one is made. A claim another
-- daemon holds is left, lapsed or not (take_over.sql moves a lapsed one), and so is one
-- another statement has locked: it is skipped, never waited for. A claim that changes hands
-- moves its epoch.
WITH free AS (
    SELECT kind, key
    FROM temet_work.claims
    WHERE kind = $1 AND key = $2 AND (daemon IS NULL OR daemon = $3)
    FOR UPDATE SKIP LOCKED
), taken AS (
    UPDATE temet_work.claims c
    SET epoch = CASE WHEN c.daemon IS NOT DISTINCT FROM $3 THEN c.epoch ELSE c.epoch + 1 END,
        daemon = $3,
        until = now() + make_interval(secs => $4::double precision)
    FROM free f
    WHERE c.kind = f.kind AND c.key = f.key
    RETURNING c.epoch, c.until
), made AS (
    INSERT INTO temet_work.claims (kind, key, daemon, epoch, until)
    SELECT $1, $2, $3, 1, now() + make_interval(secs => $4::double precision)
    WHERE NOT EXISTS (SELECT 1 FROM temet_work.claims WHERE kind = $1 AND key = $2)
    ON CONFLICT (kind, key) DO NOTHING
    RETURNING epoch, until
)
SELECT epoch, (extract(epoch FROM until) * 1000)::bigint AS until_ms FROM taken
UNION ALL
SELECT epoch, (extract(epoch FROM until) * 1000)::bigint FROM made
