use std::sync::Arc;
use temet_work_core::{Command, Part, World, follow::Change};

#[derive(Clone, Default)]
pub struct Rota {
    pub reads: Arc<std::sync::atomic::AtomicU64>,
    pub generation: Arc<std::sync::atomic::AtomicU64>,
    pub race: bool,
}

impl Part for Rota {
    fn id(&self) -> &'static str {
        "rota"
    }

    fn listing_source(
        &mut self,
        world: &World,
        p: &temet_work_core::ids::ProjectId,
        rows: bool,
    ) -> Option<Result<temet_work_core::list::Source, String>> {
        use std::sync::atomic::Ordering;
        use temet_work_core::list::{IssueRow, OpenRows, Source};
        if p.0 != "ankh" {
            return Some(Err("no local rota".into()));
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let title = if world.held {
            "Closed"
        } else if generation == 0 {
            "Dawn"
        } else {
            "Dusk"
        };
        Some(Ok(Source {
            repository: "fake:city/ankh".into(),
            default_service: true,
            history: None,
            generation: generation * 2 + u64::from(world.held),
            recent_ms: 60_000,
            rows: rows.then(|| {
                if self.reads.fetch_add(1, Ordering::SeqCst) == 0 && self.race {
                    self.generation.store(1, Ordering::SeqCst);
                }
                OpenRows {
                    generation: generation * 2 + u64::from(world.held),
                    issues: vec![IssueRow {
                        number: 12,
                        title: title.into(),
                        state: "open".into(),
                        labels: Vec::new(),
                        milestone: None,
                        updated_at: None,
                        closed_at: None,
                        mark: "not on the wire".into(),
                    }],
                    milestones: Vec::new(),
                }
            }),
        }))
    }
}

pub fn roster() -> Command {
    Command::Follow {
        what: temet_work_core::follow::Followed::List(temet_work_core::ids::ProjectId::new("ankh")),
    }
}

pub fn only_title(changes: &[Change]) -> &str {
    use temet_work_core::{follow::Item, list::Row};
    let [Change::Put(Item::List(row))] = changes else {
        panic!("{changes:?}")
    };
    let Row::Issue(issue) = &row.row else {
        panic!()
    };
    assert_eq!(issue.number, Some(12));
    &issue.title
}
