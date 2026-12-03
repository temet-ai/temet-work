-- An account's usage windows are kept as a fact of kind 'usage' (temet-work#216), keyed by
-- the account, its runtime and machine as JSON, with each window as the body. The check on
-- the kinds a fact may have takes it in; every other kind stays as it was.
--
-- As in 20261203120000_limit_facts.sql, the wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_usage_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage')
    OR kind LIKE 'kept %') NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_known_kind_check;
