ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_project_pause_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends', 'milestone_run',
    'account_health', 'launches', 'quota', 'setting_revision', 'mirror_revision',
    'repository_feed', 'personal_schedule', 'schedule_queue', 'merge', 'slot_request', 'slot_grant',
    'summary_body', 'summary_input', 'summary_history', 'summary_budget', 'schedule_run', 'tidy', 'notices',
    'schedule_report', 'machine_listing', 'project_pause')
    OR kind LIKE 'kept %') NOT VALID;

-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_machine_listing_check;
