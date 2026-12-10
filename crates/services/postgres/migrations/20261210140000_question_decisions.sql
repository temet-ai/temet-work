-- The arbiter's ruling on a question an agent put to it (temet-work#530) is kept as a decision
-- of kind 'question'. The check on the kinds a decision may have takes it in; the others stay
-- as they were.
--
-- As in 20261206120000_experiments.sql, the wider check is added NOT VALID, so adding it
-- scans no rows, and is then validated, which every row passes because each passed the
-- narrower check it replaces. Only then is the narrower check dropped, so no row is ever
-- written unchecked.

ALTER TABLE temet_work.decisions ADD CONSTRAINT decisions_kind_with_question_check
    CHECK (kind IN ('ruling', 'choice', 'experiment', 'question')) NOT VALID;

ALTER TABLE temet_work.decisions VALIDATE CONSTRAINT decisions_kind_with_question_check;

-- The check dropped here is replaced by the wider one above, which every row passes.
-- squawk-ignore ban-drop-constraint
ALTER TABLE temet_work.decisions DROP CONSTRAINT decisions_kind_with_experiment_check;
