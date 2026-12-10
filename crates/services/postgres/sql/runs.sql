-- The rows one issue's runs are built from: its stream's ($1) events of the kinds in $2,
-- oldest first, an agent's state change only where the agent ended or its turn errored.
-- Through the (stream, seq) key; at most 5,000 rows.
SELECT seq AS position, (extract(epoch FROM at) * 1000)::bigint AS at_ms, body::text AS body
FROM temet_work.events
WHERE stream = $1
    AND kind = ANY ($2::text[])
    AND (
        kind <> 'AgentChanged'
        OR body #> '{AgentChanged,state}' = '"Ended"'::jsonb
        OR jsonb_exists(body #> '{AgentChanged,state}', 'Errored')
    )
ORDER BY seq
LIMIT 5000
