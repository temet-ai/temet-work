-- The newest changes of one kind on a project's stream.
SELECT (body #> '{RepositoryChanged,change}')::text AS item
FROM temet_work.events
WHERE stream = $1 AND kind = 'RepositoryChanged'
  AND body #>> '{RepositoryChanged,change,kind}' = $2
ORDER BY seq DESC
LIMIT $3
