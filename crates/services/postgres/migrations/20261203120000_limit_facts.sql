-- An account's usage limit is kept as a fact of kind 'limit' (temet-work#72), keyed by the
-- account, its runtime and machine as JSON. The check on the kinds a fact may have takes it
-- in; every other kind stays as it was.
--
-- The wider check is added NOT VALID, so adding it scans no rows: every row already there
-- passed the narrower check it replaces, and PostgreSQL checks each new row against it as
-- it does a valid one. Only then is the narrower check dropped, so no row is ever written
-- unchecked. The wider check keeps the name it is added under, facts_known_kind_check.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_known_kind_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit')
    OR kind LIKE 'kept %') NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_check;
