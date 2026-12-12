-- Resolve the cursor in the project before selecting a kind.
WITH start_at AS (
    SELECT CASE WHEN $2::text IS NULL THEN 0 ELSE (
        SELECT seq FROM temet_work.events
        WHERE stream = $1 AND kind = 'RepositoryChanged'
          AND body #>> '{RepositoryChanged,change,id}' = $2
    ) END AS seq
)
SELECT s.seq IS NOT NULL AS known, changes.item
FROM start_at s
LEFT JOIN LATERAL (
    SELECT seq, (body #> '{RepositoryChanged,change}')::text AS item
    FROM temet_work.events
    WHERE stream = $1 AND kind = 'RepositoryChanged' AND seq > s.seq
      AND ($3::text IS NULL OR body #>> '{RepositoryChanged,change,kind}' = $3)
    ORDER BY seq
    LIMIT $4
) changes ON true
ORDER BY changes.seq
