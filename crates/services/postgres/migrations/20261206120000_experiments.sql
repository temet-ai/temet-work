-- An experiment (temet-work#390): a change tried on a share of one project's new issues,
-- with its members and their arms, kept as the rules are, one row per experiment keyed by
-- its number. It is the global stream's.
CREATE TABLE temet_work.experiments (
    key text PRIMARY KEY,
    body jsonb NOT NULL,
    updated_at timestamptz NOT NULL,
    position bigint,
    seq bigint
);

-- An experiment's outcome is kept as a decision of kind 'experiment'. The check on the kinds
-- a decision may have takes it in; the others stay as they were.
--
-- As in 20261205120000_variant_facts.sql, the wider check is added NOT VALID, so adding it
-- scans no rows: every row already there passed the narrower check it replaces. Only then
-- is the narrower check dropped, so no row is ever written unchecked.

ALTER TABLE temet_work.decisions ADD CONSTRAINT decisions_kind_with_experiment_check
    CHECK (kind IN ('ruling', 'choice', 'experiment')) NOT VALID;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.decisions DROP CONSTRAINT decisions_kind_check;
