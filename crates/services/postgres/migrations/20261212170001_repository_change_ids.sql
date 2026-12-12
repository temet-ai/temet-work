-- no-transaction
CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS repository_change_ids
ON temet_work.events (stream, (body #>> '{RepositoryChanged,change,id}'))
WHERE kind = 'RepositoryChanged';
