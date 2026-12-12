-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS repository_change_history
ON temet_work.events (stream, seq)
WHERE kind = 'RepositoryChanged';
