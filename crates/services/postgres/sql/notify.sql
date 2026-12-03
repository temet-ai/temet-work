-- Sends the notifications a commit gave ($1), in a transaction of their own that does not
-- wait for its commit record to reach the disk. PostgreSQL holds one lock per database
-- from queueing a transaction's notifications until it has committed, so a notification
-- sent inside the commit's own transaction made every other writer wait out that
-- transaction's flush to disk. Measured from the Mac against omit, eight writers at once
-- took 25 ms a commit at the median with it and 15 ms without
-- (docs/findings/store-measurements.md).
WITH quick AS (
    SELECT set_config('synchronous_commit', 'off', true)
)
SELECT count(pg_notify('temet_work_events', n)) AS sent
FROM unnest($1::text[]) AS n, quick
