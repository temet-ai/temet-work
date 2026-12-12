-- Personal schedules and a project queue survive a daemon restart.
ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_schedules_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends', 'milestone_run',
    'account_health', 'launches', 'quota', 'setting_revision', 'mirror_revision',
    'repository_feed', 'personal_schedule', 'schedule_queue')
    OR kind LIKE 'kept %') NOT VALID;

-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_repository_feeds_check;
