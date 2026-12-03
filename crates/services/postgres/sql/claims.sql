-- Every claim a daemon holds, with its daemon, epoch and lapse in ms, and the database's time
-- on the first row (with no claim when there is none), so a daemon tells a lapsed claim by the
-- clock that lapses it. At most $1 rows.
SELECT (extract(epoch FROM now()) * 1000)::bigint AS now_ms, c.kind, c.key, c.daemon, c.epoch,
    (extract(epoch FROM c.until) * 1000)::bigint AS until_ms
FROM (SELECT 1) AS one
LEFT JOIN LATERAL (
    SELECT kind, key, daemon, epoch, until
    FROM temet_work.claims
    WHERE daemon IS NOT NULL
    ORDER BY kind, key
    LIMIT $1
) c ON true
