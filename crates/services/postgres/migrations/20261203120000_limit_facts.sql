-- An account's usage limit is kept as a fact of kind 'limit' (temet-work#72), keyed by the
-- account, its runtime and machine as JSON. The check on the kinds a fact may have takes it
-- in; every other kind stays as it was.

ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_check;

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit')
    OR kind LIKE 'kept %');
