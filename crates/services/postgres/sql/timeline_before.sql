-- The newest events of one issue's stream ($1) before position $2 that a person sees in
-- Activity: of the kinds in $4, an agent's state change only where it ended, lost its
-- program, errored or is blocked. At most $3, and how many such events there are in all.
SELECT seq, (extract(epoch FROM at) * 1000)::bigint AS at_ms, body::text AS body,
       count(*) OVER () AS total
FROM temet_work.events
WHERE stream = $1 AND seq < $2
    AND kind = ANY ($4::text[])
    AND (
        kind <> 'AgentChanged'
        OR body #> '{AgentChanged,state}' = '"Ended"'::jsonb
        OR body #> '{AgentChanged,lost}' = 'true'::jsonb
        OR jsonb_exists(body #> '{AgentChanged,state}', 'Errored')
        OR jsonb_exists(body #> '{AgentChanged,state}', 'Blocked')
    )
ORDER BY seq DESC
LIMIT $3
