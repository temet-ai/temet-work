-- Deletes up to 1,000 agent state changes (kind AgentChanged) of issues that were done
-- and last changed at or before $1, in milliseconds since 1970, and gives each one's
-- stream. The agents' rows stay as they are, so what a daemon loads does not change. Each
-- run is its own transaction; the store runs it again until fewer than 1,000 go.
WITH gone AS (
    SELECT e.position
    FROM temet_work.issues i
    JOIN temet_work.events e ON e.issue = i.key AND e.kind = 'AgentChanged'
    WHERE i.done AND (i.body ->> 'updated')::bigint <= $1
    LIMIT 1000
)
DELETE FROM temet_work.events e
USING gone g
WHERE e.position = g.position
RETURNING e.stream
