-- Launch attempts and account recovery waits are retained across daemon restarts.
ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_launch_safety_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends', 'milestone_run',
    'account_health', 'launches', 'quota')
    OR kind LIKE 'kept %') NOT VALID;

-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_milestone_run_check;

WITH limited AS (
    SELECT body ->> 'runtime' AS runtime, body -> 'account' ->> 'name' AS account,
        greatest(coalesce((body ->> 'limits_in_row')::bigint, 1), 1) AS failures,
        coalesce((body ->> 'limited_ms')::bigint, 0) AS at_ms,
        body -> 'state' -> 'Errored' ->> 'line' AS line
    FROM temet_work.agents
    WHERE body ->> 'runtime' IS NOT NULL
        AND (body -> 'state' -> 'Errored' ->> 'limit' = 'true'
            OR body -> 'state' -> 'Errored' ->> 'resets_ms' IS NOT NULL)
), latest AS (
    SELECT DISTINCT ON (runtime, account) *
    FROM limited ORDER BY runtime, account, at_ms DESC
)
INSERT INTO temet_work.facts (kind, key, body, updated_at)
SELECT 'quota', '{"runtime":' || to_json(runtime)::text || ',"name":'
        || coalesce(to_json(account)::text, 'null') || '}',
    jsonb_build_object('failures', failures,
        'retry_ms', at_ms + CASE failures WHEN 1 THEN 900000 WHEN 2 THEN 1800000
            WHEN 3 THEN 3600000 ELSE 7200000 END,
        'line', coalesce(line, ''), 'probe', NULL, 'agent', NULL, 'sent', false),
    now()
FROM latest
ON CONFLICT (kind, key) DO NOTHING;
