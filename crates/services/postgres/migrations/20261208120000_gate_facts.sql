-- The gate on changes to the instructions keeps each piece of instruction text as a fact of
-- kind 'piece', keyed by its key as JSON, and each gate as a fact of kind 'gate', keyed by its
-- id number. A direct change's revert is a decision of kind 'gate'. An agent row's kind is its
-- role, so the analyst's and the corpus reviewer's roles are taken in as well. Every other kind
-- stays as it was.
--
-- As in 20261205120000_variant_facts.sql, each wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.facts ADD CONSTRAINT facts_kind_with_gate_check CHECK (kind IN (
    'log', 'held', 'held_since', 'applied', 'plain_models', 'as_of', 'gone', 'area',
    'project_file', 'milestones', 'channel', 'stopped_issue', 'machine_slots', 'slot_holder',
    'investigation', 'activity', 'person_stop', 'setting', 'counters', 'limit', 'usage',
    'account', 'variant', 'analysis', 'offering', 'fall', 'trends', 'piece', 'gate')
    OR kind LIKE 'kept %') NOT VALID;

ALTER TABLE temet_work.decisions ADD CONSTRAINT decisions_kind_with_gate_check
    CHECK (kind IN ('ruling', 'choice', 'experiment', 'gate')) NOT VALID;

ALTER TABLE temet_work.agents ADD CONSTRAINT agents_kind_with_gate_check
    CHECK (kind IN (
        'refiner', 'author', 'reviewer', 'arbiter', 'investigator', 'analyst', 'corpus-reviewer'
    )) NOT VALID;

-- The checks dropped here are replaced by the wider ones above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.facts DROP CONSTRAINT facts_kind_with_offering_check;
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.decisions DROP CONSTRAINT decisions_kind_with_experiment_check;
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.agents DROP CONSTRAINT agents_kind_check;
