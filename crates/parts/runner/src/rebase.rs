//! Bring an issue's own branch up to date, with a lease on the fetched head.

use temet_work_world::launch::Program;
use temet_work_world::stage_check::{ResultOf, Update};

pub(crate) const SCRIPT: &str = include_str!("rebase.sh");

pub fn program(path: &str, branch: &str, expected: &str) -> Program {
    crate::prepare::script(SCRIPT, &[path, branch, expected], true)
}

pub(crate) fn read(output: &str) -> Option<ResultOf> {
    let mut lines = output.lines();
    let line = lines.next()?;
    if let Some(reason) = line.strip_prefix("@@dirty ") {
        return Some(ResultOf::Dirty {
            reason: reason.into(),
        });
    }
    if let Some(fields) = line.strip_prefix("@@conflict ") {
        let mut fields = fields.splitn(3, ' ');
        return Some(ResultOf::Conflict {
            branch: fields.next()?.into(),
            base: fields.next()?.into(),
            files: fields.next()?.into(),
        });
    }
    let fields: Vec<_> = line.split(' ').collect();
    let update = match fields.as_slice() {
        ["@@current", base, head] => Update {
            base: (*base).into(),
            head: (*head).into(),
            ..Default::default()
        },
        ["@@rebased", base, old, head, total, default] => {
            let merged: Vec<_> = lines
                .take(30)
                .map(|s| s.chars().take(4300).collect())
                .collect();
            Update {
                base: (*base).into(),
                previous: (*old).into(),
                default_branch: (*default).into(),
                head: (*head).into(),
                omitted: total
                    .parse::<u64>()
                    .ok()?
                    .saturating_sub(merged.len() as u64),
                merged,
            }
        }
        _ => return None,
    };
    Some(ResultOf::Updated(update))
}

#[cfg(test)]
#[test]
fn rebase_before_review_runs_once_reports_conflicts_and_skips_when_disabled() {
    use crate::stage_check::tests::{once, ready};
    use temet_work_core::Effect;
    let (mut w, id, out) = ready("", "");
    let mut conflict = w.clone();
    let (_, argv) = once(
        &mut w,
        &out,
        "@@rebased bbbb cafe feed 1 main\nbbbb The watch house\n",
    );
    assert_eq!(argv[4..], ["/work/watch", "issue-12", ""]);
    assert_eq!(w.issues[&id].heads[&id.project], "feed");
    assert!(w.issues[&id].preparation.stale(&id.project, "cafe"));
    once(
        &mut conflict,
        &out,
        "@@conflict issue-12 main README,src/watch.txt\n",
    );
    let i = &conflict.issues[&id];
    assert_eq!(i.fix.len(), 1);
    assert!(i.fix[0].contains("README,src/watch.txt"));
    assert_eq!(i.send_backs, 0);
    let (off, _, out) = ready("rebase_before_review=false", "");
    assert!(
        !out.into_iter()
            .chain(off.missing().start)
            .any(|e| matches!(e, Effect::PrepareReview { .. }))
    );
}
