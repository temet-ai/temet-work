-- As events_after.sql, for the kinds in $4 only, through the index on (kind, xid, position).
WITH snap AS (
    SELECT pg_snapshot_xmin(pg_current_snapshot()) AS below
)
SELECT snap.below::text AS below, e.position, e.xid::text AS xid,
    (extract(epoch FROM e.at) * 1000)::bigint AS at_ms, e.stream, e.seq, e.daemon, e.body::text AS body
FROM snap
LEFT JOIN LATERAL (
    SELECT position, xid, at, stream, seq, daemon, body
    FROM temet_work.events
    WHERE kind = ANY ($4::text[])
        AND (xid, position) > ($1::text::xid8, $2::bigint) AND xid < snap.below
    ORDER BY xid, position
    LIMIT $3
) e ON true
ORDER BY e.xid, e.position
