-- The notes on every issue whose text holds the words $1, newest first: on project $2's
-- issues and of kind $3 when given, before the note numbered $4, at most $5 rows. Through
-- notes_by_words.
SELECT ord AS position, body::text AS body
FROM temet_work.notes
WHERE words @@ plainto_tsquery('english', $1)
    AND ($2::text IS NULL OR issue LIKE replace(replace($2, '%', '\%'), '_', '\_') || '#%')
    AND ($3::text IS NULL OR kind = $3)
    AND ord < $4
ORDER BY ord DESC
LIMIT $5
