-- Whether the store holds any event: an import goes only into a store that holds none.
SELECT EXISTS (SELECT 1 FROM temet_work.events) AS any
