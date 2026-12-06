-- An analyst's work is kept as facts (temet-work#391): a group's 'analysis', a 'variant' it
-- offered, the 'fall' of a score group an analysis was started for, a score group's 'trend'
-- (its daily counts and sums for 37 days), and the 'case' and 'corpus' records the analyst
-- reads. The check on the kinds a fact may have takes them in; every other kind stays as it was.
--
-- As in 20261203180000_account_facts.sql, the wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_variant_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'analysis', 'variant', 'fall', 'trend', 'case', 'corpus')
    OR kind LIKE 'kept %') NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_account_check;
