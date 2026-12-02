-- Takes over the claim on one stream ($1 kind, $2 key) for daemon $3, for $4 seconds, when it
-- is still as the daemon saw it (epoch $5, lapse $6 in ms) and that lapse has passed by the
-- database's clock. A claim renewed or taken over since is left, and so is one another
-- statement has locked: it is skipped, never waited for. The epoch moves on, so a commit
-- under the old one writes nothing.
WITH seen AS (
    SELECT kind, key
    FROM temet_work.claims
    WHERE kind = $1 AND key = $2 AND epoch = $5
        AND (extract(epoch FROM until) * 1000)::bigint = $6 AND until < now()
    FOR UPDATE SKIP LOCKED
)
UPDATE temet_work.claims c
SET daemon = $3, epoch = c.epoch + 1, until = now() + make_interval(secs => $4::double precision)
FROM seen s
WHERE c.kind = s.kind AND c.key = s.key
RETURNING c.epoch, (extract(epoch FROM c.until) * 1000)::bigint AS until_ms
