pub(crate) use crate::fixture::workflow::{apply, chain, preview, watch};

use crate::command::Command;
use crate::event::Event;

#[test]
fn workflow_batches_preview_apply_or_refuse_the_whole_change() {
    workflow_preview_and_apply_walk_each_open_branch_once();
}

pub fn workflow_preview_and_apply_walk_each_open_branch_once() {
    for (case, keys, edges) in [
        ("single", vec!["12"], 0),
        ("direct", vec!["12", "7"], 1),
        ("diamond", vec!["12", "7", "8", "9"], 6),
    ] {
        let (mut w, mut edit) = chain();
        edit.chain = case != "single";
        if case == "diamond" {
            w.issues
                .get_mut(&edit.issue)
                .unwrap()
                .depends_on
                .extend([watch("8"), watch("10")]);
            w.issues
                .get_mut(&watch("7"))
                .unwrap()
                .depends_on
                .push(watch("9"));
        }
        let expected: Vec<_> = keys.into_iter().map(watch).collect();
        if edit.chain {
            let mut visited = Vec::new();
            let mut links = 0;
            w.walk(
                &w.issues[&edit.issue],
                |i| {
                    visited.push(i.id.clone());
                    links += i.depends_on.len();
                    &i.depends_on
                },
                |_, _, _| {},
            );
            assert_eq!(visited, expected, "{case}");
            assert_eq!(links, edges, "{case}");
        }
        let before = crate::selection::RESOLUTIONS.get();
        let mut rows = preview(&w, &edit);
        assert!(w.workflows.is_empty(), "{case}");
        assert_eq!(
            rows.iter().map(|r| r.issue.clone()).collect::<Vec<_>>(),
            expected,
            "{case}"
        );
        assert!(rows.iter().all(|r| r.runs
            && r.until.as_deref() == Some("plan-review")
            && r.at_ms == 0
            && !r.planned
            && r.stages.is_none()));
        let mut command = apply(&edit, &rows, false);
        if let Command::ApplyWorkflow { members, .. } = &mut command {
            members.reverse();
        }
        let plan = crate::workflow::workflow_plan(&w, None, &command).unwrap();
        assert_eq!(
            crate::selection::RESOLUTIONS.get() - before,
            2 * rows.len(),
            "{case}"
        );
        assert_eq!(plan.events.len(), rows.len(), "{case}");
        for (row, event) in rows.iter_mut().zip(plan.events) {
            row.at_ms = 1;
            assert_eq!(
                event,
                Event::WorkflowSet {
                    workflow: row.clone()
                }
            );
            w.apply(&event);
        }
        assert_eq!(plan.workflows, rows, "{case}");
        assert_eq!(w.workflows.len(), rows.len());
        assert!(
            crate::workflow::workflow_plan(&w, None, &apply(&edit, &rows, false))
                .unwrap()
                .events
                .is_empty()
        );
    }
}
