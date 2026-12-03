-- One project's ($1) client text under the key $2, whole. Through texts_pkey.
SELECT version, at_ms, text
FROM temet_work.texts
WHERE project = $1 AND key = $2
