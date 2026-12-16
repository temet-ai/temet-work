use crate::command::Commands as _;
use crate::ids::{AgentId, IssueId, MilestoneId, ProjectId};
use crate::milestone_run::Action;
use crate::model::Stage;
use crate::settings::{Scope, Target as SettingTarget, Value};
use crate::version::{self, Guard, MirrorObject, Version};
use crate::write::{LabelAction, Write};
use crate::{Command, Event, Peer, Sender, World};

const AT: u64 = 42;
const REPO: &str = "ankh-morpork/watch";

fn set(value: &str) -> Command {
    Command::Set {
        target: SettingTarget::Global,
        role: None,
        key: "sync_every".into(),
        value: value.into(),
        guard: Guard::default(),
    }
}

fn apply(world: &mut World, events: impl IntoIterator<Item = Event>) {
    for event in events {
        world.apply_at(AT, &event);
    }
}

fn read(world: &World, command: &Command) -> Version {
    if let Command::Write { repo, write, .. } = command {
        let key = version::mirror_key(repo, MirrorObject::edited(write).unwrap());
        return version::token(&(
            &key,
            world.mirror_revisions.get(&key).copied().unwrap_or(0),
            world.mirror_marks.get(&key),
        ));
    }
    crate::version::version(world, None, &command.version_target().unwrap()).unwrap()
}

fn guard(mut command: Command, guard: Guard) -> Command {
    command.set_guard(guard).unwrap();
    command
}

#[test]
fn each_guarded_command_checks_the_version_before_it_makes_any_event() {
    let mut world = World::default();
    let project = ProjectId::new("watch");
    let issue = IssueId::new("watch", "12");
    let milestone = MilestoneId::new("Night Watch");
    apply(
        &mut world,
        [
            Event::ProjectAdded {
                project: project.clone(),
                tracker: "fake".into(),
                name: REPO.into(),
                code_host: None,
                repo: None,
            },
            Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: "Mend the clock".into(),
                milestone: Some(milestone.clone()),
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::SettingSet {
                scope: Scope::Global,
                role: None,
                key: "sync_every".into(),
                value: Value::Number(30),
                by: "person".into(),
            },
            Event::MilestoneRunSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action: Action::Pause,
                until: None,
                until_stage: None,
            },
            Event::MilestoneActionSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action: Action::Run,
                until: None,
                until_stage: None,
                at_ms: AT + 1,
            },
        ],
    );
    world.issues.get_mut(&issue).unwrap().stage = Stage::Ready;
    for object in [
        MirrorObject::Issue(12),
        MirrorObject::Milestone(3),
        MirrorObject::Label(7),
    ] {
        world
            .mirror_marks
            .insert(version::mirror_key(REPO, object), "observed".into());
    }
    let local = [
        ("set", set("60")),
        (
            "unset",
            Command::Unset {
                guard: Guard::default(),
                target: SettingTarget::Global,
                role: None,
                key: "sync_every".into(),
            },
        ),
        (
            "move",
            Command::Move {
                guard: Guard::default(),
                issue: issue.clone(),
                stage: "new".into(),
            },
        ),
        (
            "workflow",
            Command::SetWorkflow {
                issue,
                stages: None,
                planned: false,
                runs: true,
                until: None,
                at_ms: 100,
                expect: None,
                force: false,
            },
        ),
        (
            "run",
            Command::RunMilestone {
                guard: Guard::default(),
                project: project.clone(),
                milestone: milestone.clone(),
                until: Some("plan-review".into()),
                at_ms: None,
            },
        ),
        (
            "schedule run",
            Command::RunMilestone {
                guard: Guard::default(),
                project: project.clone(),
                milestone: milestone.clone(),
                until: Some("plan-review".into()),
                at_ms: Some(100),
            },
        ),
        (
            "pause",
            Command::PauseMilestone {
                guard: Guard::default(),
                project: project.clone(),
                milestone: milestone.clone(),
                at_ms: Some(100),
            },
        ),
        (
            "resume",
            Command::ResumeMilestone {
                guard: Guard::default(),
                project: project.clone(),
                milestone: milestone.clone(),
                at_ms: None,
            },
        ),
        (
            "stop",
            Command::StopMilestone {
                guard: Guard::default(),
                project: project.clone(),
                milestone: milestone.clone(),
                at_ms: None,
            },
        ),
        (
            "cancel",
            Command::CancelMilestoneAt {
                guard: Guard::default(),
                project,
                milestone,
                action: Action::Run,
            },
        ),
    ];
    let mirror = [
        (
            "labels",
            Write::Labels {
                issue: 12,
                labels: vec!["boots".into()],
            },
        ),
        (
            "mirror move",
            Write::Move {
                issue: 12,
                milestone: Some(3),
            },
        ),
        (
            "issue edit",
            Write::IssueEdit {
                issue: 12,
                title: Some("Dry boots".into()),
                body: None,
            },
        ),
        (
            "milestone edit",
            Write::MilestoneEdit {
                milestone: 3,
                title: Some("Watch".into()),
                description: None,
                due_on: None,
            },
        ),
        (
            "label rename",
            Write::Label {
                action: LabelAction::Rename,
                name: "boots".into(),
                label_id: Some(7),
                new_name: Some("shoes".into()),
                color: None,
            },
        ),
        (
            "label recolour",
            Write::Label {
                action: LabelAction::Recolour,
                name: "boots".into(),
                label_id: Some(7),
                new_name: None,
                color: Some("123456".into()),
            },
        ),
        (
            "label delete",
            Write::Label {
                action: LabelAction::Delete,
                name: "boots".into(),
                label_id: Some(7),
                new_name: None,
                color: None,
            },
        ),
    ]
    .map(|(name, write)| {
        (
            name,
            Command::Write {
                repo: REPO.into(),
                id: "vimes-1".into(),
                write,
                guard: Guard::default(),
            },
        )
    });
    for (name, command) in local.into_iter().chain(mirror) {
        let before = world.objects();
        let seen = read(&world, &command);
        let missing = world.versioned_events(None, &command).expect_err(name);
        assert_eq!(missing.current, None, "{name}");
        assert!(missing.why.contains("expect"), "{name}: {missing:?}");
        let forced = guard(command.clone(), Guard::FORCE);
        assert!(
            !world
                .versioned_events(None, &forced)
                .expect(name)
                .is_empty(),
            "{name}: force"
        );
        assert!(
            crate::sender::admit(
                &world,
                &Sender {
                    by: None,
                    proof: None,
                    peer: Peer::NONE
                },
                &forced
            )
            .is_err(),
            "{name}"
        );
        assert!(
            world
                .versioned_events(Some(&AgentId::new("carrot")), &forced)
                .is_err(),
            "{name}"
        );

        let mut checked = guard(
            command.clone(),
            Guard {
                expect: Some(seen.clone()),
                force: false,
            },
        );
        let mut changed = world.clone();
        apply(
            &mut changed,
            world.versioned_events(None, &checked).expect(name),
        );
        let current = read(&changed, &command);
        assert_ne!(seen, current, "{name}");
        if let Command::Write { id, .. } = &mut checked {
            *id = "vimes-2".into();
        }
        let changed_before = changed.objects();
        let refused = changed.versioned_events(None, &checked).expect_err(name);
        assert_eq!(refused.current, Some(current), "{name}");
        assert_eq!(changed.objects(), changed_before, "{name}: stale refusal");
        assert_eq!(world.objects(), before, "{name}: missing refusal");
    }
}
