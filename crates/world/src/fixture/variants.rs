use crate::event::Event;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Plan;
use crate::world::World;
use temet_work_model::variants::Do;
use temet_work_model::variants::Piece;
use temet_work_model::variants::Place;
use temet_work_model::variants::Variant;

pub fn rota12() -> IssueId {
    IssueId::new("rota", "12")
}

pub fn piece(place: Place, path: &str, action: Do, text: Option<&str>) -> Piece {
    Piece {
        place,
        path: path.into(),
        action,
        text: text.map(String::from),
    }
}

pub fn variant(id: &str, pieces: Vec<Piece>) -> Variant {
    Variant {
        id: id.into(),
        pieces,
    }
}

/// A world where rota#12 has a plan and a work folder, with `declared` as the
/// variants the machine file declares.
pub fn planned(declared: &[Variant]) -> World {
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("rota"),
            tracker: "fake".into(),
            name: "ankh-morpork/rota".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("rota")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Hogswatch")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("rota"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/rota/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: rota12(),
            plan: Plan::default(),
        },
    ];
    for v in declared {
        events.push(Event::VariantSet {
            id: v.id.clone(),
            variant: v.clone(),
        });
    }
    World::replay(&events).0
}
