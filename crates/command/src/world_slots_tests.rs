//! Session admission, worktree placement and handoff between roles.

pub use temet_work_world::fixture::world_slots::{MAC, apply_all, issue, machine, sync};
pub(crate) use temet_work_world::fixture::world_slots::{closed, tree};

use crate::command::Commands as _;

use super::*;
use crate::event::Event;
use crate::ids::{FolderId, ProjectId};
use crate::model::Stage;

#[test]
fn tidy_proof_is_bound_to_the_completed_issue_and_repository_across_reloads() {
    use crate::tidy::{Branch, Proof, Retire, Source, proof};
    use crate::{Claims, ObjectKey, Stream};
    let project = ProjectId::new("ankh");
    let id = issue("1");
    let src = Source {
        project: project.clone(),
        host: "fake".into(),
        repo: "ankh-morpork/watch".into(),
        number: "51".into(),
        branch: "issue-1".into(),
        head: "a".repeat(40),
    };
    let branch = Branch {
        project: project.clone(),
        issue: id.clone(),
        host: src.host.clone(),
        repo: src.repo.clone(),
        run: 3,
        machine: machine(MAC),
        checkout: "/srv/watch".into(),
        origin: "c".repeat(40),
        path: "/srv/watch/issue-1".into(),
        name: src.branch.clone(),
        source: None,
        local_done: false,
        remote_done: false,
    };
    let mut seed = World::default();
    apply_all(
        &mut seed,
        &[
            Event::ProjectAdded {
                project: project.clone(),
                tracker: "fake".into(),
                name: src.repo.clone(),
                repo: None,
                code_host: None,
            },
            tree("f1", MAC),
            tree("f2", MAC),
            sync("1", 1),
            sync("2", 2),
        ],
    );
    let i = seed.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.pulls.insert(project.clone(), src.number.clone());
    let created = proof(
        &id,
        Proof::Created {
            project: project.clone(),
            branch: Box::new(branch.clone()),
        },
    );
    let merged = proof(&id, Proof::Merged(src.clone()));
    let finish = Event::Merged {
        snapshot: None,
        issue: id.clone(),
        repo: Some(project.clone()),
        commit: Some("b".repeat(40)),
    };
    let count = |w: &World| w.tidy_request(&None, false).unwrap().sources().len();
    for (case, events) in [
        ("tracker", vec![&created, &closed("1", 1)]),
        ("external", vec![&created, &finish]),
        ("personal", vec![&merged, &finish]),
        ("unfinished", vec![&created, &merged]),
        (
            "other repo",
            vec![
                &created,
                &proof(
                    &id,
                    Proof::Merged(Source {
                        project: ProjectId::new("lancre"),
                        ..src.clone()
                    }),
                ),
                &finish,
            ],
        ),
    ] {
        assert_eq!(count(&seed.clone().replay_onto(events).0), 0, "{case}");
    }
    let mut moved = seed.clone();
    moved.apply(&created);
    assert!(moved.owns_branch(&id, &project, &src.branch));
    for (stage, kept) in [("review", true), ("plan", false)] {
        let event = moved
            .check(
                None,
                &crate::Command::Move {
                    issue: id.clone(),
                    stage: stage.into(),
                    guard: crate::version::Guard::FORCE,
                },
            )
            .unwrap()
            .unwrap();
        moved.apply(&event);
        moved = World::from_loaded(moved.objects(), Default::default());
        assert_eq!(
            moved.owns_branch(&id, &project, &src.branch),
            kept,
            "{stage}"
        );
        assert_eq!(
            moved.issues[&id].pulls.contains_key(&project),
            kept,
            "{stage}"
        );
    }
    let (mut w, effects) = seed.replay_onto([&created, &merged, &finish]);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Tidy { .. })));
    assert_eq!(count(&w), 1);
    assert_eq!(w.stream(&created), Stream::Issue(id.clone()));
    assert_eq!(
        w.owner(&ObjectKey::Issue(id.clone()), None),
        Stream::Issue(id.clone())
    );
    let reload =
        |w: &World| World::from_loaded(w.objects().without_done_plans(), Default::default());
    assert_eq!(count(&reload(&w)), 1);
    for case in [
        "held",
        "in use",
        "reopen",
        "new pull",
        "wrong repo",
        "removing",
        "pending",
    ] {
        let mut trial = w.clone();
        match case {
            "held" => {
                trial.folders.get_mut(&FolderId::new("f2")).unwrap().holder = Some(id.clone())
            }
            "in use" => {
                trial
                    .issues
                    .get_mut(&issue("2"))
                    .unwrap()
                    .branches
                    .insert(project.clone(), src.branch.clone());
            }
            "reopen" => {
                trial.issues.get_mut(&id).unwrap().closed_by_loop = false;
                trial.apply(&sync("1", 1));
                assert!(trial.issues[&id].tidy.is_empty());
            }
            "new pull" => {
                trial
                    .issues
                    .get_mut(&id)
                    .unwrap()
                    .pulls
                    .insert(project.clone(), "55".into());
            }
            "wrong repo" => trial.projects.get_mut(&project).unwrap().repo = "lancre/watch".into(),
            "removing" => {
                trial
                    .folders
                    .get_mut(&FolderId::new("f2"))
                    .unwrap()
                    .removing = Some(crate::model::Removal {
                    machine: machine(MAC),
                    path: branch.path.clone(),
                    checkout: branch.checkout.clone(),
                })
            }
            _ => {
                trial.apply(&trial.tidy_request(&None, false).unwrap().reservation());
                trial = reload(&trial);
            }
        }
        assert_eq!(count(&trial), 0, "{case}");
    }
    let scope = Some(project.clone());
    w.claims = Some(Claims {
        projects: [project.clone()].into(),
        ..Default::default()
    });
    assert!(w.tidy_request(&scope, true).is_ok());
    assert!(w.tidy_request(&scope, false).is_err());
    assert!(w.tidy_request(&None, true).is_err());
    w.claims.as_mut().unwrap().global = true;
    let request = w.tidy_request(&scope, false).unwrap();
    w.apply(&request.reservation());
    let mut report = request.report(&machine(MAC));
    report.retired = vec![branch.local(), Retire::Remote(src)];
    let event = report.event();
    let stream = Stream::Project(project);
    assert_eq!(w.stream(&event), stream);
    assert_eq!(w.owner(&ObjectKey::Tidy(stream.clone()), None), stream);
    w.apply(&event);
    w.apply(&Event::TidyFinished {
        request: request.id,
    });
    assert_eq!(count(&reload(&w)), 0);
}
