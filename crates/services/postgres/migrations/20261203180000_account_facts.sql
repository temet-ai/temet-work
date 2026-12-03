-- An account the machine file declares is kept as a fact of kind 'account' (temet-work#215),
-- keyed by its name, with its runtime, machine and config folder as the body. The check on the
-- kinds a fact may have takes it in; every other kind stays as it was.
--
-- As in 20261203140000_usage_facts.sql, the wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_account_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account')
    OR kind LIKE 'kept %') NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_usage_check;
