use super::*;
use crate::command::Commands as _;
use crate::event::Event;
use crate::ids::{FolderId, MachineId};
use crate::model::{self, AgentState, Role};
use crate::world::World;

const NOTE: &str = "Sam Vimes counted the spoons twice";

fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

fn events() -> Vec<Event> {
    let added = |project: &str, name: &str| Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: name.into(),
        code_host: None,
        repo: None,
    };
    let synced = |issue: IssueId, title: &str| Event::IssueSynced {
        labels: None,
        issue,
        title: title.into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    vec![
        added("watch", "ankh-morpork/watch"),
        added("guild", "ankh-morpork/guild"),
        Event::GroupCreated {
            group: GroupId::new("night"),
            name: "Night shift".into(),
            projects: vec![ProjectId::new("watch"), ProjectId::new("guild")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        synced(watch_12(), "A night shift rota"),
        synced(IssueId::new("watch", "13"), "Feed the swamp dragon"),
        synced(IssueId::new("guild", "3"), "Count the spoons"),
        Event::AgentStarted {
            agent: AgentId::new("vimes"),
            group: GroupId::new("night"),
            role: Role::Author,
            issue: Some(watch_12()),
            machine: MachineId::new("pseudopolis"),
            folder: Some(FolderId::new("w1")),
            fresh: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        },
        Event::AgentChanged {
            agent: AgentId::new("vimes"),
            state: AgentState::Working {
                doing: "winding the clock".into(),
            },
            lost: false,
        },
        Event::NoteWritten {
            note: model::Note {
                id: "n1".into(),
                issue: watch_12(),
                kind: model::NoteKind::Result,
                by: Some(AgentId::new("vimes")),
                stage: None,
                round: None,
                step: None,
                session: None,
                heads: Default::default(),
                replaces: None,
                at: 0,
                at_ms: 0,
                text: NOTE.into(),
            },
        },
        Event::MessageSent {
            message: model::Message {
                n: 1,
                issue: watch_12(),
                from: AgentId::new("vimes"),
                from_role: Role::Author,
                to: Role::Reviewer,
                text: "Is the rota fair to Nobby?".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: None,
            },
        },
    ]
}

fn view(extra: &[Event]) -> View {
    let mut all = events();
    all.extend_from_slice(extra);
    let (mut world, _) = World::replay(&all);
    world
        .issues
        .get_mut(&watch_12())
        .expect("synced")
        .reviews
        .push(model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: None,
            approve: false,
            points: vec!["Mend the clock first".into()],
            replies: Vec::new(),
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        });
    View::new(&world, &BTreeMap::new())
}

fn blocked() -> Event {
    Event::AgentChanged {
        agent: AgentId::new("vimes"),
        state: AgentState::Blocked {
            reason: "the lamp is out".into(),
        },
        lost: false,
    }
}

fn text(changes: &[Change]) -> String {
    serde_json::to_string(changes).expect("json")
}

#[test]
fn a_summary_holds_a_line_per_project_and_a_change_names_only_what_changed() {
    let view = view(&[]);
    let mut all = Snapshot::of(&view, 1);
    let mut first = all.heard_by(&Following::default());
    let keys: Vec<&Key> = first.items.keys().collect();
    let projects = keys.iter().filter(|k| matches!(k, Key::Project(_))).count();
    assert_eq!(projects, 2, "{keys:?}");
    assert!(
        keys.iter()
            .all(|k| !matches!(k, Key::Issue(_) | Key::Detail(_))),
        "{keys:?}"
    );
    let sent = text(&first.puts());
    assert!(
        !sent.contains(NOTE) && !sent.contains("rota fair"),
        "{sent}"
    );
    assert!(
        sent.contains("watch#12"),
        "the issue at work is named: {sent}"
    );

    let after = Snapshot::of(&view_after_vimes_is_blocked(), 2);
    let summary = after.heard_by(&Following::default());
    let changes = first.diff(&summary);
    assert_eq!(
        changes.iter().map(Change::key).collect::<Vec<_>>(),
        [
            Key::Project(ProjectId::new("watch")),
            Key::Agent(AgentId::new("vimes"))
        ],
    );
    first.apply(&changes);
    assert_eq!(first.items, summary.items);

    let all_changes = all.diff(&after);
    assert_eq!(
        all_changes.iter().map(Change::key).collect::<Vec<_>>(),
        [
            Key::Project(ProjectId::new("watch")),
            Key::Agent(AgentId::new("vimes")),
            Key::Issue("watch#12".into())
        ],
    );
    all.apply(&all_changes);
    assert_eq!(all.items, after.items);
    assert_eq!(
        Snapshot::of(&view, 3).view(),
        view,
        "a whole snapshot reads back as its view"
    );
    followers_hear_each_change_of_a_schedule();
}

fn followers_hear_each_change_of_a_schedule() {
    use crate::schedule::{self, Change as Queued, ResultOfRun, State};
    use crate::{Claims, Host, Stream};
    let watch = ProjectId::new("watch");
    let definitions = |text: &str| Event::PersonalSchedulesSet {
        definitions: schedule::personal(&text.parse().expect("toml")).expect("schedules"),
    };
    let mut host = schedule::tests::Runs::default().host(World::replay(&events()).0);
    host.flush(0).unwrap();
    let mut all = Snapshot::default();
    let mut version = 0;
    let mut hears = |host: &Host, case: &str, changed: bool| {
        version += 1;
        let next = Snapshot::of(&host.view(), version).heard_by(&Following::default());
        let changes = all.diff(&next);
        let mut keys: Vec<_> = changes.iter().map(Change::key).collect();
        if changed {
            keys.retain(|key| *key != Key::Daemon);
        }
        if version > 1 {
            let wanted = vec![Key::Project(watch.clone()); usize::from(changed)];
            assert_eq!(keys, wanted, "{case}");
        }
        let wire = serde_json::to_string(&changes).unwrap();
        assert!(!wire.contains("ring the"), "{case}: {wire}");
        all.apply(&serde_json::from_str::<Vec<Change>>(&wire).unwrap());
        let view = all.view();
        let line = view.projects.iter().find(|p| p.id == watch).unwrap();
        assert_eq!(
            line.schedules,
            host.world().schedule_summaries(&watch, host.problems()),
            "{case}"
        );
        line.schedules.first().cloned()
    };
    let queued = |change| Event::ScheduleChanged {
        project: watch.clone(),
        name: "bells".into(),
        change: Box::new(change),
    };
    assert_eq!(hears(&host, "none", true), None);
    let bells = "[[schedule]]\nproject='watch'\nname='bells'\nevery='hour'\nrun='ring the bells'";
    host.handle(1, definitions(bells)).unwrap();
    host.flush(1).unwrap();
    let line = hears(&host, "added", true).unwrap();
    assert_eq!((line.state, line.next_ms), (State::On, Some(3_600_000)));
    host.flush(2).unwrap();
    hears(&host, "idle", false);
    host.handle(3, queued(Queued::Asked)).unwrap();
    assert!(hears(&host, "asked", true).unwrap().waiting.is_some());
    let id = host.world().schedule_queues[&watch].serial + 1;
    host.handle(4, queued(Queued::Requested { id })).unwrap();
    assert_eq!(hears(&host, "started", true).unwrap().running, [id]);
    let result = ResultOfRun::Passed;
    host.handle(5, queued(Queued::Finished { id, result }))
        .unwrap();
    assert!(hears(&host, "ended", true).unwrap().running.is_empty());
    host.handle(6, queued(Queued::Switched { off: true }))
        .unwrap();
    assert_eq!(hears(&host, "off", true).unwrap().state, State::Off);
    let mut claims = Claims::default();
    claims
        .others
        .insert(Stream::Project(watch.clone()), "yard".into());
    host.set_claims(Some(claims));
    let line = hears(&host, "moved", true).unwrap();
    assert_eq!(line.decided_by.as_deref(), Some("yard"));
    host.follow(7, &definitions("")).unwrap();
    assert_eq!(hears(&host, "removed", true), None);
}

#[test]
fn a_tracker_read_changes_one_item_only_for_the_followed_project() {
    use crate::view::{ReadFailure, TrackerState};
    let (w, _) = World::replay(&events());
    let id = ProjectId::new("watch");
    let read = TrackerState {
        read_ms: Some(500),
        failed: Some(ReadFailure {
            why: "clacks down".into(),
            since_ms: 600,
        }),
        held_until_ms: Some(900),
        reading: false,
    };
    let snapshot = |state| {
        let reads = [(id.clone(), state)].into();
        Snapshot::of(&View::with_tracker_reads(&w, &BTreeMap::new(), &reads), 1)
    };
    let before = snapshot(read.clone());
    let mut following = Following::default();
    following.follow(&Followed::Project(ProjectId::new("guild")));
    let after = snapshot(TrackerState {
        read_ms: Some(901),
        ..Default::default()
    });
    assert!(
        before
            .heard_by(&following)
            .diff(&after.heard_by(&following))
            .is_empty()
    );
    following.follow(&Followed::Project(id.clone()));
    let sent = before.heard_by(&following);
    assert_eq!(
        sent.view()
            .projects
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .tracker
            .as_ref(),
        Some(&read)
    );
    assert_eq!(
        sent.diff(&after.heard_by(&following))
            .iter()
            .map(Change::key)
            .collect::<Vec<_>>(),
        [Key::Tracker(id)]
    );
}

fn view_after_vimes_is_blocked() -> View {
    view(&[blocked()])
}

pub(crate) fn editable_workflow_reaches_only_the_followed_issue_detail() {
    let id = watch_12();
    let mut watching = Following::default();
    watching.follow(&Followed::Project(id.project.clone()));
    let mut reading = Following::default();
    reading.follow(&Followed::Project(id.project.clone()));
    reading.follow(&Followed::Issue(id.clone()));
    let mut mirror = Mirror::default();
    let mut read = |extra: &[Event]| {
        let mut history = events();
        history.extend_from_slice(extra);
        let (world, _) = World::replay(&history);
        let view = View::new(&world, &BTreeMap::new());
        assert!(view.issues.iter().all(|i| i.editor.is_none()));
        let snapshot = Snapshot::for_followers(&view, &world, 1);
        let summary = snapshot.heard_by(&watching);
        let Some(Item::Issue(line)) = summary.items.get(&Key::Issue(id.to_string())) else {
            panic!("missing issue line")
        };
        let row = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
        let json = serde_json::to_value(&line.issue).unwrap();
        let full = serde_json::to_value(row).unwrap();
        for field in ["workflow_stop", "workflow_stop_state", "waits"] {
            assert_eq!(json.get(field), full.get(field), "{field}");
        }
        let plain = text(&summary.puts());
        assert!(!plain.contains("Count the spoons again") && !plain.contains("\"editor\""));
        let followed = snapshot.heard_by(&reading);
        let changes = mirror.summary_diff(&followed);
        assert_eq!(
            changes
                .iter()
                .filter(|c| c.key() == Key::Detail(id.to_string()))
                .count(),
            1
        );
        let wire = text(&changes);
        assert!(wire.contains("\"editor\"") && !wire.contains("Private orders"));
        mirror.apply(&serde_json::from_str::<Vec<Change>>(&wire).unwrap());
        assert!(mirror.diff(&followed).is_empty());
        let mut loaded = mirror.clone();
        let leave = loaded.diff(&summary);
        assert_eq!(leave, [Change::Gone(Key::Detail(id.to_string()))]);
        loaded.apply(&leave);
        assert!(!text(&loaded.puts()).contains("Count the spoons again"));
        assert!(loaded.view().issues.iter().all(|i| i.editor.is_none()));
        let mut view = mirror.view();
        view.issues
            .iter_mut()
            .find(|i| i.id == "watch#12")
            .unwrap()
            .editor
            .take()
            .unwrap()
    };
    let initial = read(&[]);
    assert!(initial.inherited && initial.workflow.runs && initial.workflow.at_ms == 0);
    assert_eq!(initial.aliases["working"], "implement");
    let stages = initial.workflow.stages.as_ref().unwrap().checked().unwrap();
    let mut previous = serde_json::to_value(&stages[0]).unwrap();
    let form = previous["form"].as_object_mut().unwrap();
    assert!(form.remove("uneditable").is_some());
    assert_eq!(
        serde_json::from_value::<crate::flow::Stage>(previous).unwrap(),
        stages[0]
    );
    assert_eq!(
        initial.workflow.stages.as_ref().unwrap().checked().unwrap(),
        World::default().project_flow(&id.project).stages
    );
    let project_file = |brief: &str| {
        let flow = format!(
            "[[stage]]\nname='patrol'\nkey='round'\ncheckout='worktree'\nagent='carrot'\nbrief='{brief}'\n\
             [[stage]]\nname='land'\nafter=['patrol']\nmerge='rebase'"
        );
        Event::ProjectFileRead {
            project: id.project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), flow)].into(),
        }
    };
    let file = project_file("Count the spoons again");
    let project = read(std::slice::from_ref(&file));
    assert!(project.inherited);
    let stages = project.workflow.stages.as_ref().unwrap().to_values();
    assert_eq!(
        stages,
        [
            serde_json::json!({"key":"round","name":"patrol","checkout":"worktree","agent":"carrot","brief":"Count the spoons again"}),
            serde_json::json!({"name":"land","after":["patrol"],"merge":"rebase"})
        ]
    );
    assert_eq!(project.aliases["working"], "round");
    let revised = read(&[project_file("Count the spoons again at dawn")]);
    assert_eq!(revised.workflow.at_ms, 0);
    assert_ne!(revised.workflow.stages, project.workflow.stages);
    let mut override_list = initial.workflow;
    override_list.at_ms = 9;
    override_list.runs = true;
    override_list.planned = true;
    override_list.until = Some("patrol".into());
    override_list
        .agents
        .insert("watch".into(), "Private orders".into());
    let saved = read(&[
        file.clone(),
        Event::WorkflowSet {
            workflow: override_list.clone(),
        },
    ]);
    assert!(!saved.inherited && saved.workflow.planned);
    assert_eq!(saved.workflow.stages, override_list.stages);
    assert!(saved.workflow.agents.is_empty());
    assert_eq!(saved.workflow.at_ms, 9);
    override_list.at_ms = 10;
    override_list.runs = false;
    override_list.until = None;
    let controls = read(&[
        file.clone(),
        Event::WorkflowSet {
            workflow: override_list.clone(),
        },
    ]);
    assert_eq!(controls.workflow.at_ms, 10);
    assert!(controls.workflow.planned && !controls.workflow.runs);
    assert_eq!(controls.workflow.until, None);
    override_list.runs = true;
    override_list.until = Some("patrol".into());
    override_list.stages = None;
    override_list.planned = false;
    override_list.at_ms = 11;
    let cleared = read(&[
        file,
        Event::WorkflowSet {
            workflow: override_list,
        },
    ]);
    assert!(cleared.inherited && !cleared.workflow.planned && cleared.workflow.runs);
    assert_eq!(cleared.workflow.at_ms, 11);
    assert_eq!(cleared.workflow.until.as_deref(), Some("patrol"));
    assert_eq!(cleared.workflow.stages, project.workflow.stages);
}

#[test]
fn notes_messages_and_reviews_are_heard_only_while_their_issue_is_followed() {
    let mut original = view(&[]);
    let summary = crate::summary::example();
    let row = original
        .issues
        .iter_mut()
        .find(|i| i.id == "watch#12")
        .unwrap();
    row.summary = Some(summary.line.clone());
    row.summary_detail = Some(summary.clone());
    let hogswatch = Some(crate::ids::MilestoneId::new("Hogswatch"));
    row.milestone = hogswatch.clone();
    let all = Snapshot::of(&original, 1);
    let mut following = Following::default();
    let mut sent = all.heard_by(&following);
    let detail = Key::Detail("watch#12".into());
    let Some(Item::Project(project)) = sent.items.get(&Key::Project(ProjectId::new("watch")))
    else {
        panic!("watch is in the summary");
    };
    assert_eq!(
        project
            .project
            .stages
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["plan", "plan-review", "implement", "review", "merge"]
    );
    assert_eq!(project.at_work[0].column.as_deref(), Some("plan"));
    assert_eq!(project.at_work[0].status, StatusWord::Busy);
    assert_eq!(project.at_work[0].milestone, hogswatch);
    let unfollowed = sent.view();
    let thin = unfollowed.issues.iter().find(|i| i.id == "watch#12");
    assert_eq!(
        thin.map(|i| &i.milestone),
        Some(&hogswatch),
        "a project not followed lists its issue at work in its milestone"
    );
    assert!(!sent.items.contains_key(&detail));

    following.follow(&Followed::Issue(watch_12()));
    assert!(following.hears(&detail));
    assert!(
        !following.hears(&Key::Issue("watch#12".into())),
        "an issue line comes with its project"
    );
    let want = all.heard_by(&following);
    let changes = sent.diff(&want);
    let heard = text(&changes);
    assert!(
        heard.contains(NOTE) && heard.contains("rota fair") && heard.contains("Mend the clock"),
        "{heard}"
    );
    assert_eq!(sent.apply(&changes), vec![detail.clone()]);
    assert_eq!(sent, want, "applying the changes gives the new snapshot");

    following.follow(&Followed::Project(ProjectId::new("watch")));
    let changes = sent.diff(&all.heard_by(&following));
    let keys: Vec<Key> = changes.iter().map(Change::key).collect();
    assert_eq!(
        keys,
        vec![Key::Issue("watch#12".into()), Key::Issue("watch#13".into())],
        "the followed project's issues and none of guild's"
    );
    sent.apply(&changes);
    let view = sent.view();
    let issue = view
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .expect("held");
    assert_eq!(issue.notes.len(), 1);
    assert_eq!(issue.stages.len(), 5);
    let Some(Item::Issue(line)) = sent.items.get(&Key::Issue("watch#12".into())) else {
        panic!("watch#12 has a line");
    };
    assert_eq!(line.issue.summary.as_ref(), Some(&summary.line));
    assert!(line.issue.summary_detail.is_none());
    assert_eq!(issue.summary_detail.as_ref(), Some(&summary));
    assert!(
        matches!(sent.items.get(&detail), Some(Item::Detail(d)) if d.summary.as_ref() == Some(&summary))
    );
    assert_eq!(line.issue.column.as_deref(), Some("plan"));
    assert_eq!(line.issue.status, StatusWord::Busy);
    assert!(
        serde_json::to_value(line).expect("line")["issue"]
            .get("stages")
            .is_none()
    );
    assert!(
        !view.issues.iter().any(|i| i.id == "guild#3"),
        "an unfollowed project lists only its issues at work"
    );

    following.unfollow(&Followed::Issue(watch_12()));
    assert!(!following.hears(&detail));
    let changes = sent.diff(&all.heard_by(&following));
    assert_eq!(changes, vec![Change::Gone(detail)]);
    sent.apply(&changes);
    assert_eq!(sent, all.heard_by(&following));
    assert!(
        sent.view()
            .issues
            .iter()
            .all(|issue| issue.stages.is_empty())
    );
    assert!(
        !text(&sent.puts()).contains(NOTE),
        "nothing about the issue's notes stays after it stops being followed"
    );
}

#[test]
fn issue_role_settings_guard_writes_reach_launches_and_only_change_the_followed_detail() {
    use crate::Command;
    use crate::settings::{BRIEF_TEXT_BYTES, Choice, Scope, Takes, Target};
    let (mut w, _) = World::replay(&events());
    w.catalog.insert(
        "runtime".into(),
        Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into()],
            default: Some("alpha".into()),
            takes: [(
                "alpha".into(),
                Takes {
                    models: vec!["sonnet".into(), "opus".into()],
                    efforts: vec!["low".into(), "high".into()],
                    permissions: vec![],
                },
            )]
            .into(),
            accounts: vec![],
            resumes: vec![],
        },
    );
    for role in [Role::Author, Role::Reviewer] {
        w.groups
            .get_mut(&GroupId::new("night"))
            .expect("group")
            .agents
            .insert(
                role,
                model::AgentSpec {
                    id: "vimes".into(),
                    runtime: "alpha".into(),
                    model: "sonnet".into(),
                    effort: Some("low".into()),
                    escalate_to: None,
                },
            );
    }
    let workflow = model::IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: watch_12(),
        stages: Some(model::WorkflowStages::Legacy(serde_json::json!([
            {"key":"implement", "unknown":{"keep":true}}
        ]))),
        planned: true,
        runs: true,
        until: Some("implement".into()),
        at_ms: 10,
    };
    w.apply(&Event::WorkflowSet {
        workflow: workflow.clone(),
    });
    let set = |key: &str, value: &str| Command::Set {
        guard: crate::version::Guard::FORCE,
        target: Target::Issue(watch_12()),
        role: Some(Role::Author),
        key: key.into(),
        value: value.into(),
    };
    let before = Snapshot::of(&View::new(&w, &BTreeMap::new()), 1);
    for command in [
        set("model", "opus"),
        set("effort", "high"),
        set("brief", NOTE),
    ] {
        for event in w.events(None, &command).expect("person's setting") {
            w.apply(&event);
        }
    }
    let after_view = View::new(&w, &BTreeMap::new());
    let after = Snapshot::of(&after_view, 2);
    let changed = before.diff(&after);
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(matches!(&changed[0], Change::Put(Item::Detail(d)) if d.id == "watch#12"));
    let own = after_view
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .expect("issue");
    let author = own
        .choices
        .iter()
        .find(|c| c.role == Role::Author)
        .expect("author");
    assert_eq!(author.model.as_deref(), Some("opus"));
    assert_eq!(
        author.set["model"].version,
        Some(w.setting_version(
            &crate::settings::Scope::Task(watch_12()),
            Some(Role::Author),
            "model.alpha"
        ))
    );
    assert!(author.set["model"].source.contains("person"));
    assert_eq!(own.offers[0].efforts, ["low", "high"]);
    for choice in &own.choices {
        let effective = w.in_effect(&Scope::Task(watch_12()), Some(choice.role));
        for (key, value) in [
            ("runtime", &choice.runtime),
            ("model", &choice.model),
            ("effort", &choice.effort),
        ] {
            let resolved = effective.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
            assert_eq!(*value, resolved.map(|v| v.value.to_string()), "{key}");
            assert_eq!(
                choice.set[key].source,
                resolved
                    .map(|v| v.source())
                    .unwrap_or_else(|| "default".into()),
                "{key}"
            );
        }
    }
    if let Item::Issue(line) = &after.items[&Key::Issue("watch#12".into())] {
        let json = serde_json::to_value(line).expect("json");
        assert!(json["issue"].get("choices").is_none());
        assert!(json["issue"].get("offers").is_none());
    } else {
        panic!("issue line");
    }
    for (id, role, model, effort, brief) in [
        (watch_12(), Role::Author, "opus", "high", true),
        (watch_12(), Role::Reviewer, "sonnet", "low", false),
        (
            IssueId::new("watch", "13"),
            Role::Author,
            "sonnet",
            "low",
            false,
        ),
    ] {
        let launch = w
            .launch(&GroupId::new("night"), role, &id, None)
            .expect("launch");
        assert_eq!(launch.brief.model.as_deref(), Some(model));
        assert_eq!(launch.brief.effort.as_deref(), Some(effort));
        assert_eq!(
            launch
                .brief
                .task
                .contains("Person's instructions for watch#12"),
            brief
        );
        if brief {
            assert!(launch.brief.task.contains(NOTE));
        }
    }
    assert_eq!(
        crate::workflow::workflows_of(&w, Some(&watch_12()), None),
        std::slice::from_ref(&workflow)
    );
    let too_long = "ü".repeat(BRIEF_TEXT_BYTES / 2 + 1);
    let workflow_set = |expect| Command::SetWorkflow {
        force: false,
        issue: watch_12(),
        stages: workflow
            .stages
            .as_ref()
            .map(model::WorkflowStages::to_values),
        planned: true,
        runs: true,
        until: workflow.until.clone(),
        at_ms: 20,
        expect: Some(expect),
    };
    let agent = AgentId::new("vimes");
    for (name, by, command, reason) in [
        (
            "effort",
            None,
            set("effort", "max"),
            "not an effort alpha takes",
        ),
        (
            "model",
            None,
            set("model", "nonesuch"),
            "not a model alpha takes",
        ),
        (
            "runtime",
            None,
            set("runtime", "nonesuch"),
            "not in this build",
        ),
        (
            "brief cap",
            None,
            set("brief", &too_long),
            "at most 4096 bytes",
        ),
        (
            "agent brief",
            Some(&agent),
            set("brief", "change"),
            "only a person sets brief",
        ),
        (
            "agent runtime",
            Some(&agent),
            set("runtime", "alpha"),
            "only a person sets runtime",
        ),
        (
            "stale set",
            None,
            {
                let mut command = set("model", "sonnet");
                command
                    .set_guard(crate::version::Guard {
                        expect: Some(crate::version::Version::Token("earlier".into())),
                        force: false,
                    })
                    .unwrap();
                command
            },
            "record changed",
        ),
        ("stale workflow", None, workflow_set(9), "record changed"),
        (
            "agent workflow",
            Some(&agent),
            workflow_set(10),
            "is an agent",
        ),
    ] {
        let why = w.events(by, &command).expect_err(name);
        assert!(why.contains(reason), "{name}: {why}");
    }
    assert_eq!(
        w.setting_text(&watch_12(), Some(Role::Author), "brief")
            .as_deref(),
        Some(NOTE)
    );
    assert!(w.settings.contains_key(&(
        Scope::Task(watch_12()),
        Some(Role::Author),
        "model.alpha".into()
    )));
}

#[test]
fn both_followers_hear_pending_and_the_actual_result_of_each_setting_edit() {
    use crate::follow::{CommandProgress, CommandState};
    use crate::reply::ConflictCode;
    use crate::version::{Guard, Target as RecordTarget};
    use crate::{Command, settings::Target};
    followed_start_decisions();
    for start in [false, true] {
        let (mut world, _) = World::replay(&crate::world::tests::stopped_after_plan());
        let issue = IssueId::new("ankh", "12");
        let target = if start {
            RecordTarget::Issue {
                issue: issue.clone(),
            }
        } else {
            RecordTarget::Setting {
                target: Target::Global,
                role: None,
                key: "sync_every".into(),
            }
        };
        let seen = crate::version::version(&world, None, &target).unwrap();
        let mut followers: [Vec<CommandProgress>; 2] = [vec![], vec![]];
        let mut publish = |progress: CommandProgress| {
            let line = serde_json::to_string(&crate::Reply::Progress { progress }).unwrap();
            for follower in &mut followers {
                let crate::Reply::Progress { progress } = serde_json::from_str(&line).unwrap()
                else {
                    panic!("not progress: {line}");
                };
                follower.push(progress);
            }
        };
        for (id, value) in [("vimes-1", "30"), ("carrot-1", "60")] {
            let command = if start {
                Command::StartStage {
                    issue: issue.clone(),
                    stage: "implement".into(),
                    guard: Guard {
                        expect: Some(seen.clone()),
                        force: false,
                    },
                }
            } else {
                Command::Set {
                    guard: Guard {
                        expect: Some(seen.clone()),
                        force: false,
                    },
                    target: Target::Global,
                    role: None,
                    key: "sync_every".into(),
                    value: value.into(),
                }
            };
            publish(CommandProgress::pending(id.into()));
            let result = match world.versioned_events(None, &command) {
                Ok(events) => {
                    for event in events {
                        world.apply_at(42, &event);
                    }
                    crate::Reply::Applied {
                        text: value.into(),
                        version: crate::version::version(&world, None, &target).unwrap(),
                    }
                }
                Err(refusal) => crate::Reply::version_refused(refusal),
            };
            publish(result.finished(id.into()).expect("terminal status"));
        }
        if start {
            assert_eq!(world.issues[&issue].selection.requests, 1);
        }
        let current = crate::version::version(&world, None, &target).unwrap();
        for follower in followers {
            assert_eq!(
                follower.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
                ["vimes-1", "vimes-1", "carrot-1", "carrot-1"]
            );
            assert_eq!(follower[0].state, CommandState::Pending);
            assert_eq!(follower[1].state, CommandState::Done);
            assert_eq!(follower[2].state, CommandState::Pending);
            assert!(matches!(&follower[3].state,
                CommandState::Refused { why, conflict: Some(conflict) }
                    if why.contains("changed") && conflict.code == ConflictCode::Changed && conflict.current == current
            ));
        }
    }
}

#[test]
fn list_followers_reconstruct_the_project_list() {
    use crate::Reply;
    use crate::list::{
        Inputs, IssueRow, MilestoneRow, OpenRows, Reconciliation, RowId, RowLabel, Source, Watches,
    };
    use crate::write::{Write, Written};

    const REPO: &str = "fake:ankh-morpork/watch";
    let project = ProjectId::new("watch");
    let following = Followed::List(project.clone());
    let (mut world, _) = World::replay(&events());
    let mut lists = Watches::default();
    let issue = |number| IssueRow {
        number,
        title: "Lamp".into(),
        milestone: Some(12),
        labels: vec![RowLabel {
            name: "night".into(),
            color: "#113355".into(),
        }],
        state: "open".into(),
        updated_at: None,
        closed_at: None,
        mark: "private-source".into(),
    };
    let mut rows = OpenRows {
        generation: 1,
        issues: vec![issue(12), issue(17)],
        milestones: vec![MilestoneRow {
            number: 12,
            title: "Rota".into(),
            state: "open".into(),
            due_on: None,
            open: 2,
            closed: 0,
            updated_at: None,
            mark: "private-source".into(),
        }],
    };
    let refresh = |lists: &mut Watches, world: &World, rows: &OpenRows| {
        lists
            .prime(
                &project,
                Source {
                    repository: REPO.into(),
                    default_service: true,
                    history: None,
                    generation: rows.generation,
                    recent_ms: 1_000,
                    rows: Some(rows.clone()),
                },
                world,
                30,
            )
            .unwrap();
    };
    refresh(&mut lists, &world, &rows);
    let mut followers = [Snapshot::default(), Snapshot::default()];
    let mut subscriptions = Following::default();
    subscriptions.follow(&following);
    for follower in &mut followers {
        let Reply::Changed { changes, .. } = lists.baseline(&project).unwrap() else {
            panic!()
        };
        assert_eq!(changes.len(), 3);
        assert_eq!(follower.apply(&changes).len(), 3);
        assert_eq!(follower.list(&project).count(), 3);
        assert_eq!(follower.list(&ProjectId::new("guild")).count(), 0);
        assert_eq!(follower.heard_by(&subscriptions).items, follower.items);
        assert!(follower.summary_diff(&Snapshot::default()).is_empty());
    }
    assert!(lists.drain().is_empty());
    let mut history = Reconciliation::default();
    let mut check = |lists: &mut Watches, world: &World, rows: &OpenRows, keys: &[RowId]| {
        let frames = lists.drain();
        assert_eq!(
            frames.len(),
            usize::from(!keys.is_empty()),
            "keys {keys:?} generation {}",
            rows.generation
        );
        let revisions = world
            .mirror_revisions
            .iter()
            .filter_map(|((repo, object), v)| (repo == REPO).then_some((*object, *v)))
            .collect();
        let inputs = Inputs::capture(world, &project, |repo| repo == REPO, 30, 1_000);
        let expected = crate::list::followed(
            inputs,
            &project,
            rows.clone(),
            &mut history,
            REPO,
            &revisions,
        )
        .unwrap();
        if frames.is_empty() {
            for follower in &followers {
                assert_eq!(follower.items, expected.items);
            }
        }
        for frame in frames {
            let changes = frame.changes.unwrap();
            let wire = serde_json::to_string(&*changes).unwrap();
            assert!(!wire.contains("private"), "{wire}");
            let changes: Vec<Change> = serde_json::from_str(&wire).unwrap();
            let wanted: Vec<_> = keys
                .iter()
                .cloned()
                .map(|id| Key::List(project.clone(), id))
                .collect();
            assert_eq!(changes.len(), wanted.len());
            for follower in &mut followers {
                assert!(frame.version > follower.version);
                follower.version = frame.version;
                assert_eq!(follower.apply(&changes), wanted);
                assert_eq!(follower.items, expected.items);
            }
        }
    };
    let ask = |id: &str, repo: &str, write| Event::WriteAsked {
        id: id.into(),
        repo: repo.into(),
        write,
    };
    let done = |id: &str, done| Event::WriteDone {
        id: id.into(),
        repo: REPO.into(),
        done,
    };
    let title = || Write::IssueEdit {
        issue: 12,
        title: Some("Lamp oil".into()),
        body: Some("private-note".into()),
    };
    let apply = |event: Event, lists: &mut Watches, world: &mut World| {
        world.apply_at(20, &event);
        lists.applied(world, &event, 20);
    };
    apply(
        ask("nobby", "fake:ankh-morpork/guild", title()),
        &mut lists,
        &mut world,
    );
    check(&mut lists, &world, &rows, &[]);
    apply(ask("vimes", REPO, title()), &mut lists, &mut world);
    check(&mut lists, &world, &rows, &[RowId::Issue(12)]);
    apply(
        done(
            "vimes",
            Written::IssueEdit {
                issue: 12,
                title: Some("New lamp".into()),
                body: Some("private-body".into()),
                updated_at: None,
            },
        ),
        &mut lists,
        &mut world,
    );
    check(&mut lists, &world, &rows, &[RowId::Issue(12)]);
    refresh(&mut lists, &world, &rows);
    check(&mut lists, &world, &rows, &[]);
    rows.generation += 1;
    rows.issues[0].labels[0].color = "#aabbcc".into();
    refresh(&mut lists, &world, &rows);
    check(&mut lists, &world, &rows, &[RowId::Issue(12)]);
    world.issues.get_mut(&watch_12()).unwrap().stage = model::Stage::Working;
    world.apply_at(20, &Event::Held);
    refresh(&mut lists, &world, &rows);
    check(&mut lists, &world, &rows, &[RowId::Issue(12)]);
    rows.milestones[0].title = "Night shift".into();
    rows.generation += 1;
    refresh(&mut lists, &world, &rows);
    check(&mut lists, &world, &rows, &[RowId::Milestone(12)]);
    let rename = Write::Label {
        action: crate::write::LabelAction::Rename,
        name: "night".into(),
        label_id: Some(7),
        new_name: Some("dusk".into()),
        color: None,
    };
    for event in [
        ask("carrot", REPO, rename),
        Event::WriteFailed {
            id: "carrot".into(),
            repo: REPO.into(),
            kind: "label".into(),
            why: "private refusal".into(),
            status: Some(403),
        },
    ] {
        apply(event, &mut lists, &mut world);
        check(
            &mut lists,
            &world,
            &rows,
            &[RowId::Issue(12), RowId::Issue(17)],
        );
    }
    rows.issues[1].state = "closed".into();
    rows.generation += 1;
    refresh(&mut lists, &world, &rows);
    check(&mut lists, &world, &rows, &[RowId::Issue(17)]);
    apply(
        ask(
            "angua",
            REPO,
            Write::Issue {
                depends_on: Vec::new(),
                workflow: None,
                title: "Kettle".into(),
                body: "private-tea".into(),
                labels: vec![],
                milestone: None,
                milestone_name: None,
            },
        ),
        &mut lists,
        &mut world,
    );
    check(
        &mut lists,
        &world,
        &rows,
        &[RowId::Creating("angua".into())],
    );
    apply(
        done(
            "angua",
            Written::Issue {
                issue: 21,
                url: "private-url".into(),
            },
        ),
        &mut lists,
        &mut world,
    );
    check(
        &mut lists,
        &world,
        &rows,
        &[RowId::Issue(21), RowId::Creating("angua".into())],
    );
    subscriptions.follow(&Followed::Project(project.clone()));
    subscriptions.unfollow(&following);
    assert!(subscriptions.hears(&Key::Issue(watch_12().to_string())));
    assert!(followers[0].heard_by(&subscriptions).items.is_empty());
    lists.retain(|_| false);
    assert!(lists.baseline(&project).is_none());
    refresh(&mut lists, &world, &rows);
    let Reply::Changed { changes, .. } = lists.baseline(&project).unwrap() else {
        panic!()
    };
    let mut again = Snapshot::default();
    again.apply(&changes);
    assert_eq!(again.items, followers[1].items);
    assert!(lists.drain().is_empty());
}

#[test]
fn creations_change_only_their_project_and_replay_without_a_sync() {
    use crate::write::{Progress, SHOWN_MS, Write, Written};
    use crate::{Command, Effect};
    let repo = "fake:Ankh-Morpork/Watch".to_string();
    let mut log = events();
    let mut world = World::replay(&log).0;
    let snapshot = |w: &World| Snapshot::of(&View::new(w, &BTreeMap::new()), 0);
    let mut before = snapshot(&world);
    let issue = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        title: "Boots".into(),
        body: format!(
            "Filed by session watch-12.\n## What it is for\n## What changes\n## Done when\n## Out of scope\n{NOTE}"
        ),
        milestone: None,
        milestone_name: Some("Night".into()),
        labels: vec![NOTE.into()],
    };
    for (id, write, done) in [
        (
            "night",
            Write::Milestone {
                title: "Night".into(),
                description: NOTE.into(),
                due: Some("2028-02-29".into()),
            },
            Some(Written::Milestone {
                milestone: 7,
                url: String::new(),
            }),
        ),
        (
            "boots",
            issue.clone(),
            Some(Written::Issue {
                issue: 23,
                url: String::new(),
            }),
        ),
        ("refused", issue, None),
    ] {
        let command = Command::Write {
            guard: Default::default(),
            repo: repo.clone(),
            id: id.into(),
            write,
        };
        let asked = world.events(None, &command).unwrap();
        assert!(matches!(&asked[..], [Event::WriteAsked { .. }]));
        let result = match done {
            Some(done) => Event::WriteDone {
                id: id.into(),
                repo: repo.clone(),
                done,
            },
            None => Event::WriteFailed {
                id: id.into(),
                repo: repo.clone(),
                kind: "issue".into(),
                why: "closed".into(),
                status: None,
            },
        };
        for event in asked.into_iter().chain([result]) {
            let effects = world.apply_at(1000, &event);
            if matches!(
                event,
                Event::WriteDone {
                    done: Written::Issue { .. },
                    ..
                }
            ) {
                assert_eq!(
                    effects,
                    [Effect::ReadIssue {
                        issue: IssueId::new("watch", "23")
                    }]
                );
            }
            log.push(event);
            assert!(world.events(None, &command).unwrap().is_empty());
            let after = snapshot(&world);
            let changes = before.diff(&after);
            let projects: Vec<_> = changes
                .iter()
                .filter_map(|c| match c {
                    Change::Put(Item::Project(p)) => Some(&p.project.id.0),
                    _ => None,
                })
                .collect();
            assert_eq!(projects, ["watch"]);
            assert!(!text(&changes).contains(NOTE));
            before = after;
        }
    }
    assert!(matches!(
        world.writes["night"].progress,
        Progress::Done { .. }
    ));
    let v = before.view();
    assert!(
        v.milestones
            .iter()
            .any(|m| m.id.0 == "Night" && m.due.as_deref() == Some("2028-02-29"))
    );
    assert_eq!(v.writes.len(), 3);
    let mut replay = World::default();
    for e in &log {
        replay.apply_at(1000, e);
    }
    assert_eq!(world.milestones, replay.milestones);
    assert_eq!(world.writes, replay.writes);
    world.apply_at(1000 + SHOWN_MS, &Event::Held);
    assert!(snapshot(&world).view().writes.is_empty());
}

#[test]
fn peer_questions_page_by_number() {
    let world = crate::tell::tests::many_questions();
    let view = View::new(&world, &Default::default());
    let snapshot = Snapshot::of(&view, 1);
    let mut following = Following::default();
    following.follow(&Followed::Project(watch_12().project));
    let thin = snapshot.heard_by(&following);
    assert!(!text(&thin.puts()).contains("Gate 42?"));
    following.follow(&Followed::Issue(watch_12()));
    let full = snapshot.heard_by(&following);
    let wire = text(&thin.diff(&full));
    assert!(wire.contains("Gate 42?") && !wire.contains("Gate 23?") && !wire.contains("East"));
    let mut mirror = thin;
    mirror.apply(&serde_json::from_str::<Vec<Change>>(&wire).unwrap());
    assert!(
        mirror
            .diff(&Snapshot::of(&view, 2).heard_by(&following))
            .is_empty()
    );
    let issue = mirror
        .view()
        .issues
        .into_iter()
        .find(|i| i.id == "watch#12")
        .unwrap();
    assert_eq!(
        issue.peer_questions.iter().map(|q| q.n).collect::<Vec<_>>(),
        (24..=43).rev().collect::<Vec<_>>()
    );
    let newest = &issue.peer_questions[0];
    assert_eq!(newest.question.text, "é".repeat(1000));
    assert!(newest.question.cut);
    assert_eq!(newest.answer.as_ref().unwrap().text, "West");
    assert!(issue.messages.is_empty());
}

pub(crate) fn compare_start(w: &World, id: &IssueId, name: &str, why: &str) {
    let mut following = Following::default();
    following.follow(&Followed::Issue(id.clone()));

    let view = View::new(w, &Default::default());
    let snapshot = Snapshot::for_followers(&view, w, 1).heard_by(&following);
    let Item::Detail(detail) = &snapshot.items[&Key::Detail(id.to_string())] else {
        unreachable!()
    };
    let row = detail.stages.iter().find(|s| s.stage == name).unwrap();
    let direct = crate::view::issue_view(w, &w.issues[id]);
    assert_eq!(row, direct.stages.iter().find(|s| s.stage == name).unwrap());
    let mut json = serde_json::to_value(row).unwrap();
    let command = crate::world::tests::named(w, id, name);
    let result = w.events(None, &command);
    assert_eq!(json["can_start"], result.is_ok(), "{name} {why}");
    if why.is_empty() {
        assert!(result.is_ok(), "{result:?}");
        assert!(json.get("start_refusal").is_none());
        assert!(matches!(
            result.as_ref().unwrap().as_slice(),
            [Event::StageStartRequested { .. }]
        ));
    } else {
        let reason = result.unwrap_err();
        assert!(reason.contains(why), "{why}: {reason}");
        assert_eq!(json["start_refusal"], reason);
        assert!(!reason.contains("/srv") && !reason.contains("secret"));
        let mut forced = command;
        forced.set_guard(crate::version::Guard::FORCE).unwrap();
        assert_eq!(w.events(None, &forced), Err(reason));
    }
    json.as_object_mut().unwrap().remove("can_start");
    json.as_object_mut().unwrap().remove("start_refusal");
    let old: crate::view::StageRow = serde_json::from_value(json).unwrap();
    assert!(!old.can_start && old.start_refusal.is_none());
}

fn followed_merge_decisions() {
    use crate::merge_check::tests::{policy, run, stages, start, waiting};
    use crate::workflow::PullChecks;
    use crate::world::tests::named;
    for name in ["merge", "land"] {
        let (ready, id) = waiting(name);
        let repo = id.project.clone();
        let morpork = MachineId::new("morpork");
        compare_start(&ready, &id, name, "");
        type Change = Box<dyn Fn(&mut World)>;
        let obs = |f: fn(&mut crate::workflow::PullReadiness)| -> Change {
            let (id, repo) = (id.clone(), repo.clone());
            Box::new(move |w| {
                let i = w.issues.get_mut(&id).unwrap();
                f(i.selection.readiness.get_mut(&repo).unwrap())
            })
        };
        let issue = |f: fn(&mut model::Issue)| -> Change {
            let id = id.clone();
            Box::new(move |w| f(w.issues.get_mut(&id).unwrap()))
        };
        let place = |f: fn(&mut crate::machine::Limits)| -> Change {
            let on = morpork.clone();
            Box::new(move |w| f(w.slots.entry(on.clone()).or_default()))
        };
        let cases: Vec<(&str, Change)> = vec![
            ("missing pull request", issue(|i| i.pulls.clear())),
            ("readiness is unknown", issue(|i| i.heads.clear())),
            ("draft", obs(|o| o.draft = true)),
            ("conflicts", obs(|o| o.conflicting = true)),
            ("CI is pending", obs(|o| o.checks = PullChecks::Pending)),
            ("CI failed", obs(|o| o.checks = PullChecks::Failed)),
            ("CI is unknown", obs(|o| o.checks = PullChecks::None)),
            ("main is red", obs(|o| o.checks = PullChecks::MainRed)),
            (
                "has not approved",
                issue(|i| {
                    i.flow.as_mut().unwrap().completed.remove("review");
                }),
            ),
            (
                "a person merges",
                Box::new(|w| {
                    w.apply(&Event::SettingSet {
                        scope: crate::settings::Scope::Global,
                        role: None,
                        key: "merged_by".into(),
                        value: crate::settings::Value::Text("person".into()),
                        by: "person".into(),
                    });
                }),
            ),
            ("held", Box::new(|w| w.held = true)),
            (
                "dependency",
                issue(|i| i.depends_on.push(IssueId::new("watch", "13"))),
            ),
            (
                "milestone",
                issue(|i| i.milestone = Some(crate::ids::MilestoneId::new("m1"))),
            ),
            (
                "claim",
                Box::new(|w| w.claims = Some(crate::Claims::default())),
            ),
            (
                "unavailable",
                place(|m| m.accept = Some(Default::default())),
            ),
            ("no free command slot", place(|m| m.commands = Some(0))),
            (
                "no checkout",
                Box::new(|w| {
                    for f in w.folders.values_mut() {
                        f.path.clear();
                    }
                }),
            ),
            (
                "disk",
                Box::new(|w| {
                    let on = MachineId::new("morpork");
                    w.disk_limits.insert(on.clone(), 1);
                    let empty = model::DiskReading {
                        free_bytes: 0,
                        read_ms: 1,
                    };
                    w.disk_free.insert(on, empty);
                }),
            ),
        ];
        for (why, change) in cases {
            let mut blocked = ready.clone();
            if why == "milestone" {
                blocked
                    .milestone_runs
                    .entry((repo.clone(), crate::ids::MilestoneId::new("m1")))
                    .or_default()
                    .state = crate::milestone_run::RunState::Paused;
            }
            change(&mut blocked);
            let before = blocked.clone();
            compare_start(&blocked, &id, name, why);
            assert_eq!(blocked, before, "{why}");
            assert!(blocked.missing().start.is_empty(), "{why}");
        }

        let stale = named(&ready, &id, name);
        let mut changed = ready.clone();
        let mut observation = changed.issues[&id].selection.readiness[&repo].clone();
        observation.draft = true;
        let mut read = Event::PullReadiness {
            issue: id.clone(),
            repo: repo.clone(),
            observation,
            withdrawn: false,
        };
        assert!(changed.apply(&read).is_empty());
        let refusal = crate::version::check_version(&changed, None, &stale).unwrap_err();
        assert_eq!(
            refusal.current,
            Some(crate::version::Version::Revision(
                changed.updated.revision(&id)
            ))
        );
        compare_start(&changed, &id, name, "draft");
        if let Event::PullReadiness { observation, .. } = &mut read {
            observation.draft = false;
        }
        changed.apply(&read);
        compare_start(&changed, &id, name, "");

        let mut w = ready;
        assert_eq!(start(&mut w, &id, name), [run(&id)]);
        compare_start(&w, &id, name, "already pending");
        w.issues.get_mut(&id).unwrap().selection.start = None;
        w.apply(&policy(&id, &stages(name), true, 3));
        compare_start(&w, &id, name, "under way");
        w.apply(&policy(&id, &stages(name), false, 4));
        let slot = w.slot_for(&run(&id)).unwrap();
        w.active_slots.insert(slot.clone());
        compare_start(&w, &id, name, "already running");
        w.active_slots.remove(&slot);
        compare_start(&w, &id, name, "");
        w.stopped_issues.insert(id.clone(), AgentId::new("vimes"));
        compare_start(&w, &id, name, "person stopped");
    }
}

fn followed_start_decisions() {
    followed_merge_decisions();
    use crate::world::tests::{named, prepared_watch, started, stopped_after_plan};
    let id = IssueId::new("ankh", "12");
    let (base, _) = World::replay(&stopped_after_plan());
    let compare = |w: &World, name: &str, why: &str| compare_start(w, &id, name, why);
    compare(&base, "implement", "");
    compare(&base, "plan", "not due");
    compare(&base, "review", "missing pull request for ankh");
    let (ready, _) = World::replay(&crate::world::tests::review_submission());
    assert!(ready.issues[&id].waiting_for_review());
    compare(&ready, "review", "");
    use crate::workflow::PullChecks;
    for (why, checks) in [
        ("draft", PullChecks::Passed),
        ("conflicts", PullChecks::Passed),
        ("CI is unknown", PullChecks::Unknown),
        ("CI is pending", PullChecks::Pending),
        ("CI failed", PullChecks::Failed),
        ("main is red", PullChecks::MainRed),
        ("check failed", PullChecks::Passed),
    ] {
        let mut blocked = ready.clone();
        let i = blocked.issues.get_mut(&id).unwrap();
        let obs = i.selection.readiness.get_mut(&id.project).unwrap();
        obs.checks = checks;
        obs.draft = why == "draft";
        obs.conflicting = why == "conflicts";
        if why == "check failed" {
            i.selection.failed_check = Some((id.project.clone(), "cafe".into(), "review".into()));
        }
        let before = blocked.clone();
        compare(&blocked, "review", why);
        assert_eq!(blocked, before, "{why}");
        blocked.issues.get_mut(&id).unwrap().selection.failed_check = None;
        blocked.apply(&crate::world::tests::observed(&id, "cafe"));
        compare(&blocked, "review", "");
    }
    let mut active = ready.clone();
    let request = active.events(None, &named(&active, &id, "review")).unwrap();
    assert_eq!(active.apply(&request[0]).len(), 1);
    for e in crate::world::tests::seat_ack(&active, &id, "angua", Some("angua")) {
        active.apply(&e);
    }
    compare(&active, "review", "busy");
    let mut returned = active.clone();
    returned.apply(&Event::ChecksFinished {
        issue: id.clone(),
        passed: false,
        failing: vec!["lamps".into()],
        on_main: vec![],
    });
    compare(&returned, "review", "CI failed");
    let mut voted = active.clone();
    let rev = voted
        .issues
        .get_mut(&id)
        .unwrap()
        .flow
        .as_mut()
        .unwrap()
        .review
        .as_mut()
        .unwrap();
    rev.seat_state.entry("angua".into()).or_default().verdict = Some(model::SeatVerdict {
        agent: None,
        approve: true,
        points: vec![],
        failed: vec![],
        open: vec![],
        dispute: false,
    });
    compare(&voted, "review", "have voted");
    let mut ruling = active.clone();
    let rev = ruling.issues[&id].active_review().unwrap().clone();
    ruling.apply(&Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: rev.stage.clone(),
        generation: rev.generation,
        round: rev.round,
        seat: "angua".into(),
        agent: None,
        verdict: crate::event::Verdict::Block {
            points: vec!["lamps".into()],
        },
        failed: vec![1],
        open: vec![],
        dispute: true,
        report: None,
    });
    compare(&ruling, "review", "");
    let key = crate::admission::Key::Seat {
        issue: id.clone(),
        role: Role::Arbiter,
        stage: "review".into(),
        seat: None,
    };
    ruling.checking.insert(
        crate::ids::AgentId::new("vimes"),
        Some((key, Some(rev.generation))),
    );
    compare(&ruling, "review", "arbiter");
    ruling.checking.clear();
    compare(&ruling, "review", "");
    assert!(
        base.events(None, &named(&base, &id, "absent"))
            .unwrap_err()
            .contains("unknown")
    );
    let command = named(&base, &id, "implement");
    let mut missing = command.clone();
    missing.set_guard(Default::default()).unwrap();
    assert!(base.events(None, &missing).is_err());
    let mut w = base.clone();
    w.folders.clear();
    compare(&w, "implement", "worktree");
    let mut w = base.clone();
    w.issues
        .get_mut(&id)
        .unwrap()
        .depends_on
        .push(IssueId::new("ankh", "13"));
    compare(&w, "implement", "waiting on");
    let mut w = base.clone();
    w.held = true;
    compare(&w, "implement", "held");
    w.held = false;
    compare(&w, "implement", "");
    w.stopped_issues.insert(id.clone(), AgentId::new("vimes"));
    compare(&w, "implement", "person");
    let mut w = base.clone();
    w.claims = Some(crate::Claims {
        global: true,
        ..Default::default()
    });
    assert!(w.writes(&crate::Stream::Issue(id.clone())));
    compare(&w, "implement", "claim");
    compare(&w, "review", "claim");
    let mut w = base.clone();
    w.milestone_runs
        .entry((id.project.clone(), crate::ids::MilestoneId::new("m1")))
        .or_default()
        .state = crate::milestone_run::RunState::Paused;
    compare(&w, "implement", "milestone");
    let mut w = base.clone();
    let m = MachineId::new("morpork");
    w.slots.entry(m.clone()).or_default().sessions = Some(0);
    compare(&w, "implement", "slot");
    w.slots.clear();
    w.disk_limits.insert(m.clone(), 1);
    w.disk_free.insert(
        m,
        model::DiskReading {
            free_bytes: 0,
            read_ms: 1,
        },
    );
    compare(&w, "implement", "disk");
    let mut w = base.clone();
    w.groups.clear();
    compare(&w, "implement", "group");
    let mut w = base.clone();
    w.issues.get_mut(&id).unwrap().stage = model::Stage::Done;
    w.readers = Some("/srv/readers".into());
    compare(&w, "plan", "");
    compare(&w, "implement", "");
    let mut command_stage = w.clone();
    command_stage.apply(&crate::flow::tests::saved(
        &id,
        serde_json::json!([
            {"name":"plan"}, {"name":"implement","checkout":"worktree"},
            {"name":"integration","run":"make","on":"morpork"}, {"name":"land","merge":true}
        ]),
        2,
    ));
    compare(&command_stage, "integration", "session stage");
    for stage in ["plan-review", "review", "merge"] {
        compare(&w, stage, "session stage");
    }
    w.held = true;
    compare(&w, "plan", "held");
    w.held = false;
    w.stopped_issues.insert(id.clone(), AgentId::new("vimes"));
    compare(&w, "plan", "person");
    w.stopped_issues.clear();
    w.claims = Some(crate::Claims {
        projects: [id.project.clone()].into(),
        ..Default::default()
    });
    compare(&w, "plan", "");
    w.claims.as_mut().unwrap().paused = Some("paused".into());
    compare(&w, "plan", "claim");
    w.claims.as_mut().unwrap().paused = None;
    w.claims
        .as_mut()
        .unwrap()
        .others
        .insert(crate::Stream::Issue(id.clone()), "clacks".into());
    compare(&w, "implement", "claim");
    w.claims = None;
    w.readers = None;
    compare(&w, "implement", "readers");
    w.readers = Some("/srv/readers".into());
    let machine = MachineId::new(crate::world::LOCAL);
    w.slots.entry(machine.clone()).or_default().sessions = Some(0);
    compare(&w, "implement", "slot");
    w.slots.clear();
    w.disk_limits.insert(machine.clone(), 1);
    w.disk_free.insert(
        machine,
        model::DiskReading {
            free_bytes: 0,
            read_ms: 1,
        },
    );
    compare(&w, "plan", "disk");
    w.disk_limits.clear();
    let stale = named(&w, &id, "plan");
    assert!(w.events(Some(&AgentId::new("vimes")), &stale).is_err());
    assert!(w.events(None, &named(&w, &id, "absent")).is_err());
    w.apply(&w.events(None, &stale).unwrap()[0]);
    compare(&w, "implement", "pending");
    assert!(w.events(None, &stale).is_err());
    let l = w.launch_discussion(&id, 1).unwrap();
    w.apply(&started(&l.agent.0, Role::Refiner, "12"));
    compare(&w, "implement", "live");
    let mut w = base;
    w.apply(&w.events(None, &command).unwrap()[0]);
    compare(&w, "implement", "pending");
    w.apply(&prepared_watch());
    w.apply(&started("carrot", Role::Author, "12"));
    compare(&w, "implement", "live");
}
