-- Up to $3 events after the cursor ($1 transaction, $2 position), of every kind, in the
-- order a reader takes them. Only events of transactions older than the oldest one still
-- running are read, so one that commits later is never passed over. The first row always
-- carries that bound (`below`), with no event when there is none.
WITH snap AS (
    SELECT pg_snapshot_xmin(pg_current_snapshot()) AS below
)
SELECT snap.below::text AS below, e.position, e.xid::text AS xid,
    (extract(epoch FROM e.at) * 1000)::bigint AS at_ms, e.stream, e.seq, e.daemon, e.body::text AS body
FROM snap
LEFT JOIN LATERAL (
    SELECT position, xid, at, stream, seq, daemon, body
    FROM temet_work.events
    WHERE (xid, position) > ($1::text::xid8, $2::bigint) AND xid < snap.below
    ORDER BY xid, position
    LIMIT $3
) e ON true
ORDER BY e.xid, e.position
