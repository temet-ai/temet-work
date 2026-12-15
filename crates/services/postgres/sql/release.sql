-- Ends now the lease of every claim daemon $1 still holds at the epoch it knows ($2 kinds,
-- $3 keys, $4 epochs), locking them in key order. The claim stays the daemon's at that epoch,
-- lapsed, so another daemon takes it over as it does any lapsed claim (take_over.sql).
WITH mine AS (
    SELECT c.kind, c.key
    FROM temet_work.claims c
    JOIN unnest($2::text[], $3::text[], $4::bigint[]) AS h(kind, key, epoch)
        ON c.kind = h.kind AND c.key = h.key AND c.epoch = h.epoch
    WHERE c.daemon = $1 AND c.until > now()
    ORDER BY c.kind, c.key
    FOR UPDATE OF c
)
UPDATE temet_work.claims c
SET until = now()
FROM mine m
WHERE c.kind = m.kind AND c.key = m.key
