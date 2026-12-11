SELECT seq, (extract(epoch FROM at) * 1000)::bigint AS at_ms, body::text AS body,
       count(*) OVER () AS total
FROM temet_work.events
WHERE stream = $1 AND seq < $2
ORDER BY seq DESC
LIMIT $3
