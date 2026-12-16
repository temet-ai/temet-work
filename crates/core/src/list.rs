//! Open tracker rows, local stages and authorized edits for one project.

use temet_work_world::list::Palette;
pub use temet_work_world::list::{Inputs, Issue, Milestone, RowId, Snapshot};

pub use temet_work_model::list::{
    IssueRow, Listing, MilestoneRow, OpenRows, Reconciliation, RowLabel, Source,
};

mod watch;
pub use watch::Frame;
pub(crate) use watch::Watches;

#[cfg(test)]
use crate::World;
#[cfg(test)]
use crate::ids::IssueId;
use crate::ids::ProjectId;
#[cfg(test)]
use crate::version;
use crate::version::MirrorObject;
#[cfg(test)]
use crate::write::{LabelAction, Write, Written};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The same fields returned by the one-shot listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Row {
    Issue(Issue),
    Milestone(Milestone),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub project: ProjectId,
    pub id: RowId,
    pub row: Row,
}

/// Pairs a temporary creation with its own client id even when other edits also mark it.
pub fn followed(
    inputs: Inputs,
    project: &ProjectId,
    rows: OpenRows,
    history: &mut Reconciliation,
    repo: &str,
    revisions: &BTreeMap<MirrorObject, u64>,
) -> Result<crate::follow::Snapshot, String> {
    use crate::follow::{Item, Snapshot};
    let temporary: Vec<_> = inputs
        .creations
        .iter()
        .filter(|c| c.number.is_none())
        .map(|c| c.id.clone())
        .collect();
    let mut ids = temporary.into_iter();
    let listing = inputs.project(rows, history, repo, revisions)?;
    let mut held = Snapshot::default();
    let mut put = |id, row| {
        let item = Item::List(Box::new(Entry {
            project: project.clone(),
            id,
            row,
        }));
        held.items.insert(item.key(), item);
    };
    for m in listing.milestones {
        put(RowId::Milestone(m.number), Row::Milestone(m));
    }
    for i in listing.issues {
        let id = match i.number {
            Some(n) => RowId::Issue(n),
            None => RowId::Creating(ids.next().ok_or("a creation has no client id")?),
        };
        put(id, Row::Issue(i));
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use crate::command::Commands as _;

    use super::*;
    use crate::Event;
    use serde_json::{Value, json};

    const REPO: &str = "fake:ankh-morpork/watch";

    fn row(number: u64, name: &str) -> IssueRow {
        IssueRow {
            number,
            title: "Lamp".into(),
            milestone: Some(3),
            labels: vec![RowLabel {
                name: name.into(),
                color: "#111111".into(),
            }],
            state: "open".into(),
            updated_at: None,
            closed_at: None,
            mark: "secret-mark".into(),
        }
    }

    fn ask(world: &mut World, id: &str, write: Write) {
        world.apply_at(
            10,
            &Event::WriteAsked {
                id: id.into(),
                repo: REPO.into(),
                write,
            },
        );
    }

    fn done(world: &mut World, id: &str, done: Written) {
        world.apply_at(
            20,
            &Event::WriteDone {
                id: id.into(),
                repo: REPO.into(),
                done,
            },
        );
    }

    fn fail(world: &mut World, id: &str) {
        world.apply_at(
            21,
            &Event::WriteFailed {
                id: id.into(),
                repo: REPO.into(),
                kind: "issue_edit".into(),
                why: "secret-error".into(),
                status: Some(403),
            },
        );
    }

    #[test]
    fn open_rows_reconcile_authorized_writes() {
        let project = ProjectId::new("watch");
        let issue = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&Event::ProjectFileRead {
            project: project.clone(),
            commit: "c0ffee11111111".into(),
            text: None,
            briefs: BTreeMap::from([(
                crate::flow::FILE.into(),
                include_str!("../../../tests/fixtures/stage-files/own/.temet/flow.toml").into(),
            )]),
        });
        for id in [issue.clone(), IssueId::new("guild", "13")] {
            world.apply(&Event::IssueSynced {
                labels: None,
                issue: id,
                title: "private-world".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
        }
        world.issues.get_mut(&issue).unwrap().stage = crate::model::Stage::Working;
        let mut history = Reconciliation::default();
        let milestone = MilestoneRow {
            number: 3,
            title: "Rota".into(),
            state: "open".into(),
            due_on: None,
            open: 2,
            closed: 4,
            updated_at: None,
            mark: "secret-mark".into(),
        };
        let mut rows = OpenRows {
            generation: 1,
            issues: vec![
                row(12, "day"),
                row(13, "night"),
                IssueRow {
                    state: "closed".into(),
                    ..row(14, "secret-closed")
                },
            ],
            milestones: vec![
                milestone.clone(),
                MilestoneRow {
                    number: 4,
                    state: "closed".into(),
                    ..milestone
                },
            ],
        };
        let mut read = |world: &World, rows: &OpenRows, at| {
            let inputs = Inputs::capture(
                world,
                &project,
                |repo| version::same_repository(repo, REPO),
                at,
                100,
            );
            let snapshot = inputs
                .project(rows.clone(), &mut history, REPO, &BTreeMap::new())
                .unwrap();
            let wire = serde_json::to_string(&snapshot).unwrap();
            for forbidden in [
                "secret",
                "private-world",
                "raw-write",
                "description",
                "body",
                "mark",
                "generation",
                "closed",
            ] {
                assert!(!wire.contains(forbidden), "{forbidden} in {wire}");
            }
            serde_json::from_str::<Value>(&wire).unwrap()
        };
        let labels = |name: &str| Write::Labels {
            issue: 12,
            labels: vec![name.into()],
        };
        for repo in ["other:ankh-morpork/watch", "ankh-morpork/guild"] {
            world.apply_at(
                10,
                &Event::WriteAsked {
                    id: repo.into(),
                    repo: repo.into(),
                    write: labels("secret"),
                },
            );
        }
        ask(&mut world, "z", labels("night"));
        world.writes.get_mut("z").unwrap().repo = "Ankh-Morpork/Watch".into();
        let list = read(&world, &rows, 10);
        assert_eq!(list["issues"].as_array().unwrap().len(), 2);
        assert_eq!(list["milestones"].as_array().unwrap().len(), 1);
        assert_eq!(list["issues"][1]["stage"], Value::Null);
        assert_eq!(
            list["issues"][0],
            json!({
                "number":12,"title":"Lamp","labels":[{"name":"night","color":"#111111"}],"state":"open",
                "milestone":3,"stage":"build","stage_version":world.updated.revision(&issue),"updated_at":null,
                "version":version::token(&((REPO,MirrorObject::Issue(12)),0,Some("secret-mark"))),"pending":["z"]
            })
        );
        assert_eq!(
            list["milestones"][0],
            json!({
                "number":3,"title":"Rota","state":"open","updated_at":null,"due_on":null,"pending":[],
                "version":version::token(&((REPO,MirrorObject::Milestone(3)),0,Some("secret-mark")))
            })
        );
        let back = crate::Command::Move {
            issue: issue.clone(),
            stage: "new".into(),
            guard: version::Guard {
                expect: Some(
                    serde_json::from_value(list["issues"][0]["stage_version"].clone()).unwrap(),
                ),
                force: false,
            },
        };
        for event in world.events(None, &back).unwrap() {
            world.apply_at(11, &event);
        }
        assert_eq!(read(&world, &rows, 11)["issues"][0]["stage"], "plan");
        assert!(crate::version::check_version(&world, None, &back).is_err());
        done(
            &mut world,
            "z",
            Written::Labels {
                issue: 12,
                labels: vec!["night".into()],
            },
        );
        for (source, expected) in [("day", "night"), ("night", "night"), ("dawn", "dawn")] {
            rows.generation += 1;
            rows.issues[0] = row(12, source);
            let list = read(&world, &rows, 21);
            assert_eq!(list["issues"][0]["labels"][0]["name"], expected, "{source}");
            assert_eq!(list["issues"][0]["pending"], json!([]), "{source}");
        }
        let title = |name: &str| Write::IssueEdit {
            issue: 12,
            title: Some(name.into()),
            body: Some("secret-body".into()),
        };
        let mut full = World::default();
        for id in ["colon", "nobby"] {
            ask(&mut full, id, title("Watch"));
            fail(&mut full, id);
        }
        ask(&mut full, "sybil", title("Bell"));
        ask(&mut full, "sybil", title("Bell"));
        let mut kept = full.objects();
        kept.objects.retain(
            |_, object| !matches!(object, crate::Object::Write(w) if w.finished_ms.is_some()),
        );
        let mut reloaded = World::from_loaded(kept, BTreeMap::new());
        assert_eq!(reloaded.writes.len(), 1);
        assert_eq!(reloaded.writes["sybil"].accepted, 3);
        ask(&mut full, "detritus", title("Lantern"));
        ask(&mut reloaded, "detritus", title("Lantern"));
        assert_eq!(reloaded.writes["detritus"].accepted, 4);
        assert_eq!(reloaded.writes["detritus"], full.writes["detritus"]);
        assert_eq!(reloaded.counters, full.counters);
        let list = Inputs::capture(&reloaded, &project, |repo| repo == REPO, 22, 100)
            .project(
                rows.clone(),
                &mut Reconciliation::default(),
                REPO,
                &BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(list.issues[0].pending, ["sybil", "detritus"]);
        assert_eq!(list.issues[0].title, "Lantern");

        ask(&mut world, "vimes", title("Bell"));
        ask(
            &mut world,
            "carrot",
            Write::Move {
                issue: 12,
                milestone: None,
            },
        );
        ask(&mut world, "angua", title("Boots"));
        ask(
            &mut world,
            "raw-write",
            Write::IssueEdit {
                issue: 12,
                title: None,
                body: Some("secret-body".into()),
            },
        );
        ask(
            &mut world,
            "rota",
            Write::MilestoneEdit {
                milestone: 3,
                title: Some("Watch".into()),
                due_on: Some("2026-12-31".into()),
                description: Some("secret-description".into()),
            },
        );
        let list = read(&world, &rows, 22);
        assert_eq!(
            list["issues"][0]["pending"],
            json!(["vimes", "carrot", "angua"])
        );
        assert_eq!(list["issues"][0]["title"], "Boots");
        assert_eq!(list["issues"][0]["milestone"], Value::Null);
        assert_eq!(list["milestones"][0]["pending"], json!(["rota"]));
        assert_eq!(list["milestones"][0]["due_on"], "2026-12-31");
        let confirmed = |name: &str| Written::IssueEdit {
            issue: 12,
            title: Some(name.into()),
            body: Some("secret-body".into()),
            updated_at: Some("noon".into()),
        };
        done(&mut world, "angua", confirmed("Dry boots"));
        done(&mut world, "vimes", confirmed("Bell"));
        done(
            &mut world,
            "rota",
            Written::MilestoneEdit {
                milestone: 3,
                title: Some("Night".into()),
                description: Some("secret".into()),
                due_on: Some("2026-12-31T00:00:00Z".into()),
            },
        );
        ask(&mut world, "late", title("Gate"));
        assert_eq!(read(&world, &rows, 22)["issues"][0]["title"], "Gate");
        fail(&mut world, "late");
        let list = read(&world, &rows, 23);
        assert_eq!(list["issues"][0]["title"], "Dry boots");
        assert_eq!(list["issues"][0]["updated_at"], "noon");
        assert_eq!(list["issues"][0]["pending"], json!(["carrot"]));
        assert_eq!(list["milestones"][0]["title"], "Night");
        rows.issues[0].title = "Dry boots".into();
        rows.milestones[0].title = "Night".into();
        read(&world, &rows, 24);
        rows.issues[0].title = "Wicks".into();
        rows.milestones[0].title = "Morning".into();
        let list = read(&world, &rows, 25);
        assert_eq!(list["issues"][0]["title"], "Wicks");
        assert_eq!(list["milestones"][0]["title"], "Morning");
        assert_eq!(list["milestones"][0]["due_on"], "2026-12-31T00:00:00Z");
        let label = |action, name: &str| Write::Label {
            action,
            name: name.into(),
            label_id: Some(7),
            new_name: (action == LabelAction::Rename).then(|| "dusk".into()),
            color: (action == LabelAction::Recolour).then(|| "ABCDEF".into()),
        };
        ask(&mut world, "rename", label(LabelAction::Rename, "dawn"));
        ask(&mut world, "colour", label(LabelAction::Recolour, "dusk"));
        let list = read(&world, &rows, 26);
        assert_eq!(
            list["issues"][0]["pending"],
            json!(["carrot", "rename", "colour"])
        );
        assert_eq!(
            list["issues"][0]["labels"],
            json!([{"name":"dusk","color":"#abcdef"}])
        );
        assert_eq!(list["issues"][1]["pending"], json!([]));
        done(
            &mut world,
            "rename",
            Written::Label {
                action: LabelAction::Rename,
                label_id: 7,
                name: "dusk".into(),
                previous_name: Some("dawn".into()),
                color: None,
            },
        );
        ask(&mut world, "drop", label(LabelAction::Delete, "dusk"));
        assert_eq!(read(&world, &rows, 27)["issues"][0]["labels"], json!([]));
        fail(&mut world, "drop");
        assert_eq!(
            read(&world, &rows, 28)["issues"][0]["labels"][0]["name"],
            "dusk"
        );
        ask(
            &mut world,
            "new",
            Write::Issue {
                depends_on: Vec::new(),
                workflow: None,
                milestone_name: None,
                title: "Kettle".into(),
                body: "secret".into(),
                labels: vec![],
                milestone: None,
            },
        );
        let list = read(&world, &rows, 29);
        assert_eq!(list["issues"][2]["pending"], json!(["new"]));
        assert_eq!(list["issues"][2]["number"], Value::Null);
        done(
            &mut world,
            "new",
            Written::Issue {
                issue: 15,
                url: "secret".into(),
            },
        );
        let list = read(&world, &rows, 30);
        assert_eq!(list["issues"][2]["number"], 15);
        assert_eq!(list["issues"][2]["pending"], json!([]));
        rows.issues.push(row(15, "night"));
        assert_eq!(
            read(&world, &rows, 31)["issues"].as_array().unwrap().len(),
            3
        );
        rows.issues.retain(|r| r.number != 15 && r.number != 12);
        assert_eq!(
            read(&world, &rows, 32)["issues"].as_array().unwrap().len(),
            1
        );
        rows.issues.push(row(12, "dawn"));
        let list = read(&world, &rows, 120);
        assert_eq!(list["milestones"][0]["due_on"], Value::Null);
        assert_eq!(list["issues"][1]["updated_at"], Value::Null);
        assert_eq!(list["issues"][1]["pending"], json!(["carrot"]));
        let current = history.generation;
        rows.generation = current - 1;
        assert!(
            Inputs::default()
                .project(rows, &mut history, REPO, &BTreeMap::new())
                .is_err()
        );
        assert_eq!(history.generation, current);
    }
}
