use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Check;
use crate::model::Issue;
use crate::model::Plan;
use crate::model::Role;
use crate::model::Stage;
use crate::world::World;
use temet_work_model::brief::STOP;
use temet_work_model::brief::Workplace;
use temet_work_model::brief::write;

/// The text of a brief before its [`STOP`] paragraph, for tests of how the task itself ends.
/// Panics when the brief has no such paragraph.
pub fn before_stop(task: &str) -> &str {
    task.split_once(&format!("\n\n{STOP}"))
        .map(|(before, _)| before)
        .unwrap_or_else(|| panic!("no stop paragraph in: {task}"))
}

pub fn lamp_task(role: Role, issue: &Issue) -> String {
    write(
        role,
        issue,
        Some("ankh-morpork/watch"),
        &[],
        Workplace::default(),
        &[],
        &[],
    )
    .task
}

/// `watch#12` with its arbiter due after `reviews`.
pub fn gate_in_arbitration(reviews: Vec<crate::model::Review>) -> World {
    let id = IssueId::new("watch", "12");
    let mut world = World::default();
    world.apply(&Event::IssueSynced {
        labels: None,
        issue: id.clone(),
        title: "Shut the gate at dusk".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let issue = world.issues.get_mut(&id).expect("synced");
    let round = reviews.last().map_or(0, |r| r.round);
    issue.stage = Stage::Arbitration { round };
    issue.round = round;
    issue.reviews = reviews;
    world
}

/// A block of `round` whose `points` have had no reply.
pub fn block_of(round: u8, points: Vec<String>) -> crate::model::Review {
    crate::model::Review {
        size: None,
        opened: None,
        took_ms: None,
        round,
        reviewer: None,
        approve: false,
        states: vec![crate::model::PointState::Open; points.len()],
        points,
        replies: Vec::new(),
        outcome: None,
        ran_as: None,
        tests: None,
        heads: Default::default(),
    }
}

/// `n` texts of 2 KB each, no two alike, each starting with `what` and its
/// number.
pub fn two_kb(what: &str, n: usize) -> Vec<String> {
    (1..=n)
        .map(|i| {
            let head = format!("{what} {i}: ");
            format!("{head}{}", "x".repeat(2048 - head.len()))
        })
        .collect()
}

/// Ten blocks of six points of 2 KB, each but the last with a 2 KB reply to
/// each point.
pub fn ten_rounds() -> Vec<crate::model::Review> {
    (1..=10)
        .map(|round| {
            let mut r = block_of(round, two_kb(&format!("point of round {round}"), 6));
            if round < 10 {
                r.replies = two_kb(&format!("reply of round {round}"), 6);
            }
            r
        })
        .collect()
}

/// A plan with a check for each of `done`.
pub fn plan_of(done: Vec<String>) -> Plan {
    Plan {
        checks: done
            .into_iter()
            .map(|d| Check::new(d, "the gate test"))
            .collect(),
        ..Plan::default()
    }
}

/// What a brief or message cuts short of `watch#n` points to.
pub fn pointer(n: u8) -> String {
    format!(" (cut here; temet-work issue watch#{n} prints it whole)")
}

/// A world where the group watch, over ankh and the area guild (whose tracker
/// holds its repositories' issues), investigates.
pub fn investigating() -> World {
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::ProjectAdded {
            project: ProjectId::new("ui"),
            tracker: String::new(),
            name: String::new(),
            code_host: Some("fake".into()),
            repo: Some("guild/ui".into()),
        },
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![ProjectId::new("ui")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: vec![ProjectId::new("guild")],
            milestones: vec![MilestoneId::new("First"), MilestoneId::new("Second")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ];
    events.push(Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 1_795_784_700_000,
    });
    World::replay(&events).0
}
