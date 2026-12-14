ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_notices_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends', 'milestone_run',
    'account_health', 'launches', 'quota', 'setting_revision', 'mirror_revision',
    'repository_feed', 'personal_schedule', 'schedule_queue', 'merge', 'slot_request', 'slot_grant',
    'summary_body', 'summary_input', 'summary_history', 'summary_budget', 'schedule_run', 'tidy', 'notices')
    OR kind LIKE 'kept %') NOT VALID;

-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_schedule_runs_check;

-- Each daemon claims the stream of the notices only it observes.
ALTER TABLE temet_work.claims ADD CONSTRAINT claims_kind_with_origin_check
    CHECK (kind IN ('global', 'project', 'issue', 'origin')) NOT VALID;

-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.claims DROP CONSTRAINT claims_kind_check;
