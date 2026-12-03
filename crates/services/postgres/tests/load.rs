//! What a daemon loads: open work only, however many issues are done.

mod common;

use common::Db;
use store::Store;
use store::block_on;
use store::core::{Object, ObjectKey};
use store::tests::done_history;

/// The agents, decisions and notes a load gives, by key.
fn work(store: &dyn Store) -> Vec<ObjectKey> {
    block_on(store.load())
        .expect("a load")
        .objects
        .into_iter()
        .filter(|(_, o)| {
            matches!(
                o,
                Object::Agent(_) | Object::Decision(_) | Object::Note(_) | Object::Plan(_)
            )
        })
        .map(|(k, _)| k)
        .collect()
}

#[test]
fn a_store_with_a_thousand_done_issues_loads_the_same_work_as_one_with_none() {
    let db = Db::new();
    let store = db.store("vimes");
    let (batches, _) =
        store::history::import_batches(&done_history(1_700_000_000_000), Default::default());
    block_on(store.import(batches)).expect("an import");
    let before = work(&store);
    // A thousand more done issues, each with the done issue's agents, plan,
    // decisions and notes copied onto it, in one statement per table.
    db.run(
        "INSERT INTO temet_work.issues (key, body, updated_at)
         SELECT 'ankh#' || g, jsonb_set(body, '{issue,key}', to_jsonb(g::text)), now()
         FROM temet_work.issues, generate_series(1000, 1999) g WHERE key = 'ankh#12';
         INSERT INTO temet_work.plans (key, body, updated_at)
         SELECT 'ankh#' || g, body, now()
         FROM temet_work.plans, generate_series(1000, 1999) g WHERE key = 'ankh#12';
         INSERT INTO temet_work.agents (key, kind, body, updated_at)
         SELECT key || '-' || g, kind, jsonb_set(body, '{issue,key}', to_jsonb(g::text)), now()
         FROM temet_work.agents, generate_series(1000, 1999) g WHERE issue = 'ankh#12';
         INSERT INTO temet_work.decisions (key, kind, body, updated_at)
         SELECT (1000000 + g)::text, 'choice',
             jsonb_build_object('id', 1000000 + g, 'issue',
                 jsonb_build_object('project', 'ankh', 'key', g::text),
                 'by', 'author-1', 'kind', 'Choice', 'question', 'Which lamp?',
                 'options', jsonb_build_array('oil', 'gas'), 'chosen', 0, 'reason', 'cheaper'),
             now()
         FROM generate_series(1000, 1999) g;
         INSERT INTO temet_work.notes (id, issue, kind, at, body)
         SELECT uuidv7(), 'ankh#' || g, 'finding', now(),
             jsonb_build_object('id', 'x', 'issue',
                 jsonb_build_object('project', 'ankh', 'key', g::text),
                 'kind', 'finding', 'at', g, 'text', 'The lamp is dry')
         FROM generate_series(1000, 1999) g;",
    );
    let issues = block_on(store.load())
        .expect("a load")
        .objects
        .keys()
        .filter(|k| matches!(k, ObjectKey::Issue(_)))
        .count();
    assert!(issues > 1000, "the done issues load as issues: {issues}");
    assert_eq!(work(&store), before);
}
