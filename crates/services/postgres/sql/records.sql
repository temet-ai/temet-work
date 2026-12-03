-- One kind ($2) of one project's ($1) client records, newest write first: of keys that start
-- with $3 when given, and below version $4 when given, at most $5 rows. Through
-- records_newest.
SELECT key, version, at_ms, body::text AS body
FROM temet_work.records
WHERE project = $1 AND kind = $2
    AND ($3::text IS NULL OR starts_with(key, $3))
    AND ($4::bigint IS NULL OR version < $4)
ORDER BY version DESC
LIMIT $5
