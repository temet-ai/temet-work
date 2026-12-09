//! Corpus variants: the pieces a variant names, the brief passages it
//! changes, the setting that names it per role, a resume that starts fresh when
//! the variant changed, and the record of what an agent ran under.

use super::*;
use crate::event::Event;
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{Plan, Role};
use crate::settings::Value;

const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

fn rota12() -> IssueId {
    IssueId::new("rota", "12")
}

fn piece(place: Place, path: &str, action: Do, text: Option<&str>) -> Piece {
    Piece {
        place,
        path: path.into(),
        action,
        text: text.map(String::from),
    }
}

fn variant(id: &str, pieces: Vec<Piece>) -> Variant {
    Variant {
        id: id.into(),
        pieces,
    }
}

/// A world where rota#12 has a plan and a work folder, with `declared` as the
/// variants the machine file declares.
fn planned(declared: &[Variant]) -> World {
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
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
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

fn set_variant(w: &mut World, scope: Scope, role: Option<Role>, name: &str) {
    w.apply_at(
        0,
        &Event::SettingSet {
            scope,
            role,
            key: VARIANT.into(),
            value: Value::Text(name.into()),
            by: "person".into(),
        },
    );
}

fn author_launch(w: &World) -> crate::launch::Launch {
    w.launch(
        &GroupId::new("watch"),
        Role::Author,
        &rota12(),
        Some(&FolderId::new("w1")),
    )
    .expect("a launch")
}

fn reviewer_launch(w: &World) -> crate::launch::Launch {
    w.launch(&GroupId::new("watch"), Role::Reviewer, &rota12(), None)
        .expect("a launch")
}

/// The author's brief with and without a variant that changes `pieces`.
fn author_task(pieces: Vec<Piece>) -> (String, String) {
    let plain = planned(&[]);
    let mut w = planned(&[variant("lamp", pieces)]);
    set_variant(&mut w, Scope::Global, None, "lamp");
    (
        author_launch(&plain).brief.task,
        author_launch(&w).brief.task,
    )
}

#[test]
fn a_variant_withholds_choices_replaces_a_projects_text_and_adds_one_before_stop() {
    let (plain, without) = author_task(vec![piece(Place::Brief, "choices", Do::Withhold, None)]);
    assert!(plain.contains("temet-work choose rota#12"), "{plain}");
    assert!(!without.contains("temet-work choose"), "{without}");
    assert!(without.contains("temet-work ready rota#12"), "{without}");
    assert!(without.contains("The plan's checks"), "{without}");
    assert!(without.contains("If a person types"), "{without}");

    let notes = vec![(ProjectId::new("rota"), "Sam Vimes' rules".to_string())];
    let place = |passages: Passages| crate::brief::Workplace {
        notes: notes.clone(),
        passages,
        ..Default::default()
    };
    let issue = planned(&[]).issues[&rota12()].clone();
    let task = |passages: Passages| {
        crate::brief::write(Role::Refiner, &issue, None, &[], place(passages), &[], &[]).task
    };
    let own = task(Passages::default());
    assert!(own.contains("Sam Vimes' rules"), "{own}");
    let replaced = variant(
        "lamp",
        vec![piece(
            Place::Brief,
            "project:rota",
            Do::Replace,
            Some("Carrot's rules for {issue}"),
        )],
    );
    let replaced = task(replaced.passages());
    assert!(!replaced.contains("Sam Vimes' rules"), "{replaced}");
    assert!(
        replaced.contains("Carrot's rules for rota#12"),
        "{replaced}"
    );

    let added = variant(
        "lamp",
        vec![piece(
            Place::Brief,
            "end",
            Do::Add,
            Some("Mind the dragons."),
        )],
    );
    let added = task(added.passages());
    let at = added
        .find("Mind the dragons.")
        .expect("the added paragraph");
    let stop = added.find("If a person types").expect("STOP");
    assert!(at < stop, "{added}");
    assert!(added.ends_with("outside any agent's terminal."), "{added}");
}

#[test]
fn a_briefs_spans_cut_it_into_its_passages_and_shape_it_as_the_launch_does() {
    let issue = planned(&[]).issues[&rota12()].clone();
    let rules = vec!["Never run a test twice.".to_string()];
    let written = |role: Role, pieces: Vec<Piece>| {
        let place = crate::brief::Workplace {
            notes: vec![(ProjectId::new("rota"), "Sam Vimes' rules".to_string())],
            passages: Passages::of(&pieces),
            ..Default::default()
        };
        let (brief, spans) = crate::brief::written(role, &issue, None, &[], place, &[], &rules);
        (brief.task, spans)
    };
    for (role, names) in [
        (
            Role::Author,
            &["choices", "notes", "heard", "project:rota", "end", "rules"][..],
        ),
        (
            Role::Reviewer,
            &["review", "notes", "project:rota", "rules"][..],
        ),
    ] {
        let (text, spans) = written(role, Vec::new());
        assert_eq!(spans_refused(&text, &spans), Ok(()));
        let marked: Vec<&str> = spans.iter().map(|s| s.passage.as_str()).collect();
        for name in names {
            assert!(marked.contains(name), "{role:?} {name}: {marked:?}");
        }
        for s in &spans {
            let changes = if s.passage == "end" {
                vec![piece(
                    Place::Brief,
                    &s.passage,
                    Do::Add,
                    Some("Mind the dragons."),
                )]
            } else {
                vec![
                    piece(Place::Brief, &s.passage, Do::Withhold, None),
                    piece(Place::Brief, &s.passage, Do::Replace, Some("Ask Carrot.")),
                ]
            };
            for change in changes {
                let one = vec![change];
                if one[0].action == Do::Withhold {
                    assert_eq!(
                        written(role, one.clone()).0,
                        format!("{}{}", &text[..s.start], &text[s.end..]),
                        "{role:?} withholds {}",
                        s.passage
                    );
                }
                let (shaped, moved) =
                    shaped(&text, &spans, &Passages::of(&one), None).expect("shaped");
                let (launched, launched_spans) = written(role, one.clone());
                assert_eq!(shaped, launched, "{role:?} {:?}", one[0]);
                assert_eq!(moved, launched_spans, "{role:?} {:?}", one[0]);
            }
        }
    }
    let (text, spans) = written(Role::Author, Vec::new());
    let unmarked: Vec<Span> = spans.into_iter().filter(|s| s.passage != "rules").collect();
    let why = shaped(
        &text,
        &unmarked,
        &Passages::of(&[piece(Place::Brief, "rules", Do::Withhold, None)]),
        None,
    )
    .unwrap_err();
    assert!(why.contains("marks no passage rules"), "{why}");
    let past = Span {
        passage: "notes".into(),
        start: 0,
        end: text.len() + 1,
    };
    assert!(spans_refused(&text, &[past]).is_err());
}

#[test]
fn a_variant_replaces_the_reviewers_reading_and_adds_to_the_notes_passages() {
    let (plain, changed) = {
        let plain = planned(&[]);
        let mut w = planned(&[variant(
            "lamp",
            vec![
                piece(Place::Brief, "review", Do::Replace, Some("Read it twice.")),
                piece(Place::Brief, "notes", Do::Add, Some("Write short notes.")),
            ],
        )]);
        set_variant(&mut w, Scope::Global, None, "lamp");
        (
            reviewer_launch(&plain).brief.task,
            reviewer_launch(&w).brief.task,
        )
    };
    assert!(
        plain.contains("prints each open pull request whole"),
        "{plain}"
    );
    assert!(
        !changed.contains("prints each open pull request whole"),
        "{changed}"
    );
    assert!(changed.contains("Read it twice."), "{changed}");
    assert!(changed.contains("Write short notes."), "{changed}");
    assert!(changed.contains("temet-work note rota#12"), "{changed}");
}

#[test]
fn a_piece_naming_stop_or_a_command_is_refused() {
    for name in [
        "stop", "STOP", "issue", "checks", "points", "fixes", "command", "ready",
    ] {
        let v = variant("lamp", vec![piece(Place::Brief, name, Do::Withhold, None)]);
        let why = v.check().expect_err(name);
        assert!(why.contains("variant lamp"), "{why}");
        assert!(why.contains("passages are"), "{why}");
    }
    let unknown = variant("lamp", vec![piece(Place::Brief, "tea", Do::Withhold, None)]);
    assert!(unknown.check().unwrap_err().contains("not a passage"));
    let end = variant("lamp", vec![piece(Place::Brief, "end", Do::Withhold, None)]);
    assert!(end.check().unwrap_err().contains("can only be added to"));
    for name in PASSAGES {
        let name = name.replace("ID", "rota");
        let text = Some("a paragraph");
        let v = variant("lamp", vec![piece(Place::Brief, &name, Do::Add, text)]);
        assert_eq!(v.check(), Ok(()), "{name}");
    }
}

#[test]
fn a_piece_that_cannot_be_run_is_refused_naming_the_variant_and_the_piece() {
    let check = |p: Piece| variant("lamp", vec![p]).check().unwrap_err();
    let why = check(piece(
        Place::Config,
        "projects/k/memory/MEMORY.md",
        Do::Add,
        Some("x"),
    ));
    assert!(why.contains("variant lamp, piece 1"), "{why}");
    assert!(why.contains("session folder"), "{why}");
    assert!(check(piece(Place::Config, "sessions/x", Do::Withhold, None)).contains("sessions"));
    assert_eq!(
        variant(
            "lamp",
            vec![piece(Place::Work, "projects/x", Do::Add, Some("x"))]
        )
        .check(),
        Ok(())
    );
    assert!(
        check(piece(
            Place::Config,
            ".credentials.json",
            Do::Withhold,
            None
        ))
        .contains("sign-in")
    );
    assert!(check(piece(Place::Config, "auth.json", Do::Add, Some("x"))).contains("sign-in"));
    assert!(check(piece(Place::Config, "../rules/x.md", Do::Add, Some("x"))).contains(".."));
    assert!(check(piece(Place::Work, "/etc/passwd", Do::Add, Some("x"))).contains("not relative"));
    assert!(check(piece(Place::Config, "rules/x.md", Do::Add, None)).contains("takes text"));
    assert!(check(piece(Place::Config, "rules/x.md", Do::Withhold, Some("x"))).contains("no text"));
    let big = "x".repeat(TEXT_LIMIT + 1);
    assert!(
        check(piece(Place::Config, "rules/x.md", Do::Add, Some(&big))).contains("variant lamp")
    );
}

#[test]
fn the_variant_setting_is_read_per_role_nearest_first() {
    let lamp = variant("lamp", vec![piece(Place::Brief, "end", Do::Add, Some("a"))]);
    let torch = variant(
        "torch",
        vec![piece(Place::Brief, "end", Do::Add, Some("b"))],
    );
    let mut w = planned(&[lamp.clone(), torch.clone()]);
    let task = Scope::Task(rota12());
    assert_eq!(w.variant_for(&task, Role::Author), None);

    set_variant(&mut w, Scope::Global, None, "lamp");
    assert_eq!(w.variant_for(&task, Role::Author).as_deref(), Some("lamp"));
    assert_eq!(w.variant_of(&task, Role::Author), Some(lamp.clone()));

    set_variant(
        &mut w,
        Scope::Project(ProjectId::new("rota")),
        None,
        "torch",
    );
    assert_eq!(w.variant_for(&task, Role::Author).as_deref(), Some("torch"));
    set_variant(
        &mut w,
        Scope::Project(ProjectId::new("rota")),
        Some(Role::Reviewer),
        "lamp",
    );
    assert_eq!(
        w.variant_for(&task, Role::Reviewer).as_deref(),
        Some("lamp")
    );
    assert_eq!(w.variant_for(&task, Role::Author).as_deref(), Some("torch"));

    assert_eq!(author_launch(&w).variant, Some(torch));
    assert_eq!(reviewer_launch(&w).variant, Some(lamp));
}

#[test]
fn an_undeclared_variant_is_refused() {
    let w = planned(&[variant("lamp", Vec::new())]);
    assert_eq!(w.check_variants(VARIANT, "lamp"), Ok(()));
    let why = w.check_variants(VARIANT, "rincewind").unwrap_err();
    assert!(
        why.contains("does not declare") && why.contains("lamp"),
        "{why}"
    );
    assert_eq!(w.check_variants("model", "rincewind"), Ok(()));
    assert!(
        w.check_choice(VARIANT, &Value::Text("rincewind".into()))
            .is_err()
    );
}

#[test]
fn a_launch_names_a_folder_for_a_variant_with_config_or_work_pieces_only() {
    let folders = Some(std::path::PathBuf::from("/srv/state/variants"));
    let mut w = planned(&[
        variant(
            "files",
            vec![piece(Place::Config, "rules/x.md", Do::Add, Some("x"))],
        ),
        variant(
            "words",
            vec![piece(Place::Brief, "end", Do::Add, Some("x"))],
        ),
    ]);
    w.variant_folders = folders;
    set_variant(&mut w, Scope::Global, None, "files");
    let launch = author_launch(&w);
    assert_eq!(
        launch.variant_folder,
        Some(std::path::PathBuf::from(format!(
            "/srv/state/variants/{}",
            launch.agent.0
        )))
    );
    set_variant(&mut w, Scope::Global, None, "words");
    assert_eq!(author_launch(&w).variant_folder, None);
}

#[test]
fn a_resume_starts_fresh_when_the_variant_changed() {
    let start = |id: &str| Event::AgentStarted {
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(rota12()),
        machine: MachineId::new("pseudopolis"),
        folder: Some(FolderId::new("w1")),
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: None,
        session_id: Some(SESSION.into()),
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    };
    let lost = Event::AgentChanged {
        agent: AgentId::new("author-1"),
        state: crate::model::AgentState::Ended,
        lost: true,
    };
    let lamp = variant(
        "lamp",
        vec![piece(Place::Config, "rules/x.md", Do::Add, Some("one"))],
    );
    let changed = variant(
        "lamp",
        vec![piece(Place::Config, "rules/x.md", Do::Add, Some("two"))],
    );
    let run = |declared: &Variant, ran: Option<&Variant>| {
        let mut w = planned(std::slice::from_ref(declared));
        set_variant(&mut w, Scope::Global, None, "lamp");
        w.apply_at(0, &start("author-1"));
        if let Some(ran) = ran {
            w.apply_at(
                0,
                &Event::AgentVariant {
                    agent: AgentId::new("author-1"),
                    variant: VariantUsed::of(ran),
                },
            );
        }
        w.apply_at(60_000, &lost);
        author_launch(&w).resume.is_some()
    };
    assert!(run(&lamp, Some(&lamp)), "the same variant carries on");
    assert!(!run(&changed, Some(&lamp)), "a piece's text changed");
    assert!(!run(&lamp, None), "the lost agent ran none");
    let renamed = Variant {
        id: "torch".into(),
        ..lamp.clone()
    };
    assert!(!run(&lamp, Some(&renamed)), "its id changed");

    let mut w = planned(std::slice::from_ref(&lamp));
    w.apply_at(0, &start("author-1"));
    w.apply_at(
        0,
        &Event::AgentVariant {
            agent: AgentId::new("author-1"),
            variant: VariantUsed::of(&lamp),
        },
    );
    w.apply_at(60_000, &lost);
    assert!(author_launch(&w).resume.is_none());
}

#[test]
fn agent_variant_records_digests_and_no_text() {
    let secret = "Sam Vimes' rules, which the record never holds";
    let v = variant(
        "lamp",
        vec![
            piece(Place::Config, "rules/x.md", Do::Replace, Some(secret)),
            piece(Place::Work, "AGENTS.md", Do::Withhold, None),
        ],
    );
    let used = VariantUsed::of(&v);
    assert_eq!(used.id, "lamp");
    assert_eq!(
        used.pieces[0].digest.as_deref(),
        Some(digest(secret).as_str())
    );
    assert_eq!(used.pieces[0].digest.as_ref().map(String::len), Some(64));
    assert_eq!(used.pieces[1].digest, None);
    let json = serde_json::to_string(&used).expect("json");
    assert!(!json.contains("Vimes"), "{json}");
    assert!(json.contains("\"in\":\"config\"") && json.contains("\"do\":\"replace\""));

    let mut w = planned(&[v]);
    w.apply_at(
        0,
        &Event::AgentStarted {
            agent: AgentId::new("author-1"),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(rota12()),
            machine: MachineId::new("pseudopolis"),
            folder: Some(FolderId::new("w1")),
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        },
    );
    w.apply_at(
        0,
        &Event::AgentVariant {
            agent: AgentId::new("author-1"),
            variant: used.clone(),
        },
    );
    assert_eq!(w.agents[&AgentId::new("author-1")].variant, Some(used));
}

#[test]
fn variants_round_trip_through_objects_and_replay() {
    use crate::objects::{Object, ObjectKey};
    let lamp = variant("lamp", vec![piece(Place::Brief, "end", Do::Add, Some("a"))]);
    let w = planned(std::slice::from_ref(&lamp));
    assert_eq!(w.variants.get("lamp"), Some(&lamp));
    let objects = w.objects();
    assert_eq!(
        objects.objects.get(&ObjectKey::Variant("lamp".into())),
        Some(&Object::Variant(lamp.clone()))
    );
    let mut w = w;
    w.apply_at(0, &Event::VariantRemoved { id: "lamp".into() });
    assert!(w.variants.is_empty());
}

#[test]
fn the_digest_is_sha_256() {
    assert_eq!(
        digest(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        digest("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let long = "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        digest(long),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn pieces_cannot_silently_overwrite_another_change_to_the_same_path() {
    for place in [Place::Config, Place::Work, Place::Brief] {
        let path = if place == Place::Brief {
            "end"
        } else {
            "AGENTS.md"
        };
        let alias = if place == Place::Brief {
            path.to_string()
        } else {
            format!("./{path}")
        };
        let v = variant(
            "watch",
            vec![
                piece(place, path, Do::Add, Some("Mind the dragons.")),
                piece(place, &alias, Do::Add, Some("Check the lamps.")),
            ],
        );
        assert!(
            v.check()
                .expect_err("ambiguous edits")
                .contains("one change per path")
        );
    }
}
