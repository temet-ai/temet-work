-- One project's ($1) eval cases, by key, each without its diff and text: whether its diff
-- is held, whether its text is (its own, or the client text its body's text_key names), and
-- whether its issue (a canary's: the case it copies) recorded review, as a round with points
-- or a note a review or arbitrate stage wrote. Through cases_pkey.
WITH c AS (
    SELECT k.key, k.body, k.diff IS NOT NULL AS has_diff,
        k.text IS NOT NULL OR EXISTS (
            SELECT 1 FROM temet_work.texts t
            WHERE t.project = k.project AND t.key = k.body ->> 'text_key' AND t.text IS NOT NULL
        ) AS has_text,
        k.project || '#' || coalesce(k.body ->> 'canary_of', k.key) AS issue
    FROM temet_work.cases k
    WHERE k.project = $1 AND k.body IS NOT NULL
)
SELECT c.key, c.body::text AS body, c.has_diff, c.has_text,
    EXISTS (
        SELECT 1 FROM temet_work.rounds r
        WHERE r.issue = c.issue AND jsonb_array_length(r.body -> 'points') > 0
    ) OR EXISTS (
        SELECT 1 FROM temet_work.notes n
        WHERE n.issue = c.issue AND n.stage IN ('review', 'arbitrate')
    ) AS review
FROM c
ORDER BY c.key
