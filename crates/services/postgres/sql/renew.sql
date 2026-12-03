-- Moves the lapse of every claim daemon $1 still holds at the epoch it knows ($2 kinds, $3
-- keys, $4 epochs) to $5 seconds from now, locking them in key order, and gives those it
-- still holds. One another daemon took over is not among them.
WITH mine AS (
    SELECT c.kind, c.key
    FROM temet_work.claims c
    JOIN unnest($2::text[], $3::text[], $4::bigint[]) AS h(kind, key, epoch)
        ON c.kind = h.kind AND c.key = h.key AND c.epoch = h.epoch
    WHERE c.daemon = $1
    ORDER BY c.kind, c.key
    FOR UPDATE OF c
)
UPDATE temet_work.claims c
SET until = now() + make_interval(secs => $5::double precision)
FROM mine m
WHERE c.kind = m.kind AND c.key = m.key
RETURNING c.kind, c.key, c.epoch, (extract(epoch FROM c.until) * 1000)::bigint AS until_ms
