-- The notes on one issue ($1, as project#key), in the order they were written: of kind $2
-- and written by stage $3 when given, after the note numbered $4, at most $5 rows. Through
-- notes_in_order.
SELECT ord AS position, body::text AS body
FROM temet_work.notes
WHERE issue = $1
    AND ($2::text IS NULL OR kind = $2)
    AND ($3::text IS NULL OR stage = $3)
    AND ord > $4
ORDER BY ord
LIMIT $5
