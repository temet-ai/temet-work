-- The analyst's analyses, the offerings it writes and their gates (temet-work#391) are kept as
-- facts: an analysis of kind 'analysis' keyed by its group, an offering of kind 'offering' keyed
-- by its id number, a score group's fall of kind 'fall' keyed by the group, and the last trend
-- read of kind 'trends' under an empty key. The check on the kinds a fact may have takes them
-- in; every other kind stays as it was.
--
-- As in 20261205120000_variant_facts.sql, the wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_offering_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends')
    OR kind LIKE 'kept %') NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_variant_check;
