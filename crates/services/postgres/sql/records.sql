-- One kind ($2) of one project's ($1) client records, newest write first, below version $4
-- when given, at most $5 rows. With no prefix ($3) the read walks records_newest. With one,
-- it reads the range of records_pkey whose keys start with it, keys and versions only, takes
-- the newest $5 of those and reads their rows: a prefix that few keys of a large kind start
-- with reads those few. A key holds no character above 'z' and sorts in byte order, so
-- every key that starts with $3 lies between $3 and $3 followed by '~'. Only one of the two
-- parts reads rows.
WITH ranged AS MATERIALIZED (
    SELECT key, version
    FROM temet_work.records
    WHERE $3::text IS NOT NULL AND project = $1 AND kind = $2
        AND key >= $3::text COLLATE "C" AND key < ($3::text || '~') COLLATE "C"
        AND starts_with(key, $3::text COLLATE "C")
        AND ($4::bigint IS NULL OR version < $4)
), newest AS (
    SELECT key FROM ranged ORDER BY version DESC LIMIT $5
)
(SELECT key, version, at_ms, body::text AS body
FROM temet_work.records
WHERE $3::text IS NULL AND project = $1 AND kind = $2
    AND ($4::bigint IS NULL OR version < $4)
ORDER BY version DESC
LIMIT $5)
UNION ALL
(SELECT r.key, r.version, r.at_ms, r.body::text AS body
FROM newest n
JOIN temet_work.records r ON r.project = $1 AND r.kind = $2 AND r.key = n.key)
ORDER BY version DESC
