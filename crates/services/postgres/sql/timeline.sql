-- What happened to one issue: its stream's ($1) events, oldest first, after number $2,
-- at most $3 rows. Through the (stream, seq) key.
SELECT seq AS position, (extract(epoch FROM at) * 1000)::bigint AS at_ms, body::text AS body
FROM temet_work.events
WHERE stream = $1 AND seq > $2
ORDER BY seq
LIMIT $3
