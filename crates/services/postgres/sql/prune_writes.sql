-- Deletes up to 1,000 outside clients' writes that finished at or before $1, in
-- milliseconds since 1970, and gives each one's key. The events that asked for and
-- finished them stay. Each run is its own transaction; the store runs it again until
-- fewer than 1,000 go.
WITH gone AS (
    SELECT key
    FROM temet_work.writes
    WHERE (body ->> 'finished_ms')::bigint <= $1
    LIMIT 1000
)
DELETE FROM temet_work.writes w
USING gone g
WHERE w.key = g.key
RETURNING w.key
