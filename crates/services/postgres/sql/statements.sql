-- What each statement sent to this database has cost since PostgreSQL last reset its
-- counts: calls, total time in milliseconds, and the text with its values left out. The
-- store keeps samples of it to give the last hour's figures. It fails when the
-- pg_stat_statements extension is not in the database. A statement another role ran has no
-- queryid for this role, which may not see it, so only those with one are read.
SELECT s.queryid::text AS id, s.calls::bigint AS calls,
    s.total_exec_time::double precision AS total_ms, s.query
FROM pg_stat_statements s
WHERE s.dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
    AND s.queryid IS NOT NULL
