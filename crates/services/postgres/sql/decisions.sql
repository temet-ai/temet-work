-- The decisions made on one issue ($1, as project#key), done or open, oldest first,
-- after decision number $2, at most $3 rows. Through decisions_by_issue.
SELECT key::bigint AS position, body::text AS body
FROM temet_work.decisions
WHERE issue = $1 AND key::bigint > $2
ORDER BY key::bigint
LIMIT $3
