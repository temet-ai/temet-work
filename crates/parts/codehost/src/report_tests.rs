//! The comment a schedule keeps on a pull request, counted through the part's fake service.

use super::*;
use std::collections::BTreeMap;
use temet_work_core::Host;
use temet_work_core::flow::FILE;
use temet_work_core::ids::ProjectId;
use temet_work_core::repository_change::{Change, Detail, Source, Ticket};
use temet_work_core::schedule::ResultOfRun::{self, Passed};
use temet_work_core::schedule_report::fake::{Bells, begin, end};
use temet_work_core::schedule_report::has_line;
use temet_work_core::schedule_run::Execution;

const REPO: &str = "ankh-morpork/watch";

fn happened(h: &mut Host, at: u64, detail: Detail) {
    let change = Box::new(Change {
        project: ProjectId::new("watch"),
        id: format!("yard-{at}"),
        at_ms: at,
        source: Source::Channel,
        detail,
    });
    h.handle(at, Event::RepositoryChanged { change }).unwrap();
}

#[test]
fn schedule_reports_edit_the_same_comment() {
    let watch = ProjectId::new("watch");
    let mut fake = FakeCodeHost::default();
    for number in ["7", "9", "12"] {
        fake.pulls.push((
            REPO.into(),
            Pull {
                title: None,
                base: None,
                number: number.into(),
                state: PullState::Merged,
                checks: None,
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: "rota".into(),
                head: "a".repeat(40),
                runs: None,
            },
        ));
    }
    let threads = Arc::clone(&fake.threads);
    let mut part = CodeHosts::default();
    part.add(Box::new(fake));
    part.schedule_texts(Arc::new(|_, _| Ok(Some("Three lamps".into()))));
    let rota = [("bell", "merged"), ("drum", "merged"), ("gong", "closed")].map(|(name, on)| {
        format!(
            "[[schedule]]\nname='{name}'\non='{on}'\nrun='ring'\noverlap='allow'\nretries=0\n\
             report_on='event'\n"
        )
    });
    let mut world = World::default();
    world.apply(&Event::ProjectAdded {
        project: watch.clone(),
        tracker: "yard".into(),
        name: REPO.into(),
        code_host: Some("fake".into()),
        repo: None,
    });
    world.apply(&Event::ProjectFileRead {
        project: watch.clone(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: BTreeMap::from([(FILE.into(), rota.concat())]),
    });
    let mut h = Host::new(world, vec![Box::new(part), Box::new(Bells)]);
    h.flush(0).unwrap();
    let calls = || std::mem::take(&mut threads.lock().unwrap().calls);
    let ours = |key: &str| Detail::Merged {
        number: key.into(),
        branch: None,
    };
    let theirs = |key: &str| {
        Detail::Closed(Ticket {
            number: key.into(),
            milestone: None,
        })
    };
    let run = |h: &mut Host, at: u64, detail: Detail, name: &str| -> Execution {
        happened(h, at, detail);
        begin(h, &watch, name, at).unwrap()
    };
    let ends = |h: &mut Host, e: Execution, result: ResultOfRun, at: u64| {
        end(h, e, result, at).unwrap();
        h.flush(at).unwrap();
    };

    let first = run(&mut h, 10, ours("12"), "bell");
    ends(&mut h, first, Passed, 11);
    assert_eq!(calls(), ["create"]);
    let second = run(&mut h, 20, ours("12"), "bell");
    let third = run(&mut h, 21, ours("12"), "bell");
    ends(&mut h, third.clone(), Passed, 22);
    assert_eq!(calls(), ["edit"], "a later run edits the comment once");
    ends(&mut h, second, Passed, 23);
    assert!(
        calls().is_empty(),
        "an older run that ends later writes nothing"
    );
    h.handle(24, h.world().schedule_runs[&third.key()].event())
        .unwrap();
    h.flush(1_000_000).unwrap();
    assert!(calls().is_empty(), "nor does the same end again, or time");
    {
        let threads = threads.lock().unwrap();
        let [(repo, key, comment)] = &threads.kept[..] else {
            panic!("{:?}", threads.kept)
        };
        assert_eq!((repo.as_str(), key.as_str()), (REPO, "12"));
        let run = format!("<!-- temet-work:run {} -->", third.id);
        assert!(has_line(&comment.text, &run), "{}", comment.text);
        assert!(comment.text.ends_with("Three lamps"), "{}", comment.text);
    }

    for (at, detail, name) in [(30, ours("7"), "bell"), (40, ours("7"), "drum")] {
        let e = run(&mut h, at, detail, name);
        ends(&mut h, e, Passed, at + 1);
        assert_eq!(calls(), ["create"], "another target, then another schedule");
    }
    let other = run(&mut h, 50, theirs("12"), "gong");
    ends(&mut h, other, Passed, 51);
    assert!(calls().is_empty(), "an issue is the other part's to write");

    for (at, fault) in [
        (60, Fault::Refused("not allowed".into())),
        (70, Fault::Missing("gone".into())),
    ] {
        threads.lock().unwrap().refuse = Some(fault);
        let e = run(&mut h, at, ours("9"), "bell");
        ends(&mut h, e, Passed, at + 1);
        h.flush(at + 1_000_000).unwrap();
        assert_eq!(calls(), ["create"], "a refusal is not tried again");
        assert!(h.problems().keys().any(|k| k.contains("pull request 9")));
    }
    assert_eq!(threads.lock().unwrap().kept.len(), 3);
}
