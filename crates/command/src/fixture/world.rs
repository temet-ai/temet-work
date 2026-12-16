use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Role;
use temet_work_world::fixture::world::approve_12;
use temet_work_world::fixture::world::folder;
use temet_work_world::fixture::world::group;
use temet_work_world::fixture::world::issue;
use temet_work_world::fixture::world::pid;
use temet_work_world::fixture::world::planned;
use temet_work_world::fixture::world::started;
use temet_work_world::fixture::world::sync;
use temet_work_world::fixture::world::watch_12;
use temet_work_world::fixture::world::watch_12_working;
use temet_work_world::world::World;

/// Runs `temet-work ready` as `agent`, naming `pull` when there is one, with
/// `replies` to the points of a block.
pub fn run_ready(w: &mut World, agent: &str, pull: Option<&str>, replies: &[&str]) {
    let ready = Command::Ready {
        issue: issue("1"),
        pull: pull.map(Into::into),
        pulls: Default::default(),
        replies: replies.iter().map(ToString::to_string).collect(),
    };
    for event in w.events(Some(&AgentId::new(agent)), &ready).expect("ready") {
        w.apply(&event);
    }
}

/// A world where author-1 works on issue 1 of a project whose code is
/// ankh-morpork/watch, and has said pull request 57 is ready.
pub fn pull_57_ready() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: Some("fake".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    for event in [
        group(&["m1"], 1),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        planned("1"),
        started("author-1", Role::Author, "1"),
    ] {
        w.apply(&event);
    }
    run_ready(&mut w, "author-1", Some("57"), &[]);
    w
}

/// `temet-work ready` on watch#12 as `agent`, naming `pull` when there is one.
pub fn ready_12(w: &World, agent: &str, pull: Option<&str>) -> Result<Vec<Event>, String> {
    let ready = Command::Ready {
        issue: watch_12(),
        pull: pull.map(Into::into),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    w.events(Some(&AgentId::new(agent)), &ready)
}

pub fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

/// watch#12 merging pull request 57, on branch watch-12-night-shift, which
/// review approved and whose checks passed.
pub fn watch_12_merging_57() -> World {
    let mut w = watch_12_working();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "watch-12-night-shift".into(),
    });
    let effects = approve_12(&mut w, 1);
    assert!(effects.contains(&Effect::Merge { issue: watch_12() }));
    w
}

pub fn closed_57() -> Event {
    Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
    }
}

/// What the author of watch#12 is told when a person closed pull request 57.
pub const CLOSED_57: &str = "pull request 57 was closed without merging: reopen it if its branch \
                         still exists, or open a new one";

/// watch#12 in review round 1 with pull request 57, on branch
/// watch-12-night-shift, while CI runs on it and no reviewer has started.
pub fn watch_12_ci_running_57() -> World {
    let mut w = watch_12_working();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "watch-12-night-shift".into(),
    });
    w
}

/// The review's verdict on watch#12: a block with no points.
pub fn block_12(round: u8) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict: Verdict::Block { points: vec![] },
        failed: None,
        open: None,
    }
}

pub fn failed_rust_12() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: false,
        failing: vec!["rust".into()],
        on_main: Vec::new(),
    }
}

pub fn named(w: &World, id: &IssueId, stage: &str) -> Command {
    Command::StartStage {
        issue: id.clone(),
        stage: stage.into(),
        guard: crate::version::Guard {
            expect: Some(crate::version::Version::Revision(w.updated.revision(id))),
            force: false,
        },
    }
}

pub fn stopped_after_plan() -> Vec<Event> {
    let id = issue("12");
    let Event::WorkflowSet { mut workflow } = temet_work_world::fixture::flow::saved(
        &id,
        serde_json::json!([
            {"name":"plan"},
            {"name":"plan-review","reviewers":["vimes"],"rounds":2,"on_revise":"plan"},
            {"name":"implement","checkout":"worktree"},
            {"name":"review","reviewers":["angua"]},
            {"name":"merge","merge":true}
        ]),
        1,
    ) else {
        unreachable!()
    };
    workflow.until = Some("plan-review".into());
    let mut work = folder("f1");
    if let Event::FolderAdded { kind, .. } = &mut work {
        *kind = crate::model::FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        };
    }
    let mut log = vec![
        Event::ProjectAdded {
            project: id.project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        group(&["m1"], 2),
        work,
        Event::Held,
        sync("12", "m1", 1, &[]),
        Event::WorkflowSet { workflow },
        Event::Resumed,
        planned("12"),
    ];
    let (w, _) = World::replay(&log);
    let review = w.issues[&id].active_review().unwrap();
    log.push(Event::SeatReviewRecorded {
        issue: id,
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    });
    log
}

pub fn prepared_watch() -> Event {
    Event::FolderPrepared {
        folder: FolderId::new("f1"),
        issue: issue("12"),
        commit: None,
    }
}

pub fn review_submission() -> Vec<Event> {
    let mut log = stopped_after_plan();
    let id = issue("12");
    let (w, _) = World::replay(&log);
    let mut workflow = w.workflows[&id].clone();
    workflow.runs = false;
    workflow.at_ms += 1;
    log.push(Event::WorkflowSet { workflow });
    let (w, _) = World::replay(&log);
    log.extend(w.events(None, &named(&w, &id, "implement")).unwrap());
    log.extend([
        prepared_watch(),
        started("carrot", Role::Author, "12"),
        Event::PullRequestReady {
            issue: id.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: vec![],
            tests: None,
        },
        Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: "cafe".into(),
        },
        observed(&id, "cafe"),
    ]);
    log
}

pub fn observed(id: &IssueId, head: &str) -> Event {
    Event::PullReadiness {
        issue: id.clone(),
        repo: id.project.clone(),
        withdrawn: false,
        observation: crate::workflow::PullReadiness {
            number: "57".into(),
            head: head.into(),
            draft: false,
            conflicting: false,
            checks: crate::workflow::PullChecks::Passed,
        },
    }
}
