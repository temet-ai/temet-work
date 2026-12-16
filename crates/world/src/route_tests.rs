use super::*;
use crate::Event;
use crate::fixture::flow::{ankh, saved, six, start_seat, two_seats};
use crate::machine::Limits;
use crate::model::{AgentSpec, AgentState, Escalation};
use crate::settings::Value;

const SEATS: &str = "reviewers = ['plan-architect', 'plan-specialist']\nprogram = 'octavo'\nmodel = 'octavo-9'\nreviewer_models = { plan-specialist = 'octavo-8' }";

fn group() -> GroupId {
    GroupId::new("watch")
}

fn agent(id: &str) -> AgentSpec {
    let (runtime, model, effort) = match id {
        "deep" => ("hex", "opus", Some("high")),
        "quick" => ("hex", "haiku", Some("low")),
        _ => ("octavo", "octavo-1", None),
    };
    AgentSpec {
        id: id.into(),
        runtime: runtime.into(),
        model: model.into(),
        effort: effort.map(Into::into),
        escalate_to: (id == "quick").then(|| Box::new(agent("deep"))),
    }
}

fn route(id: &str, agents: &[&str]) -> Route {
    Route {
        id: id.into(),
        agents: agents.iter().map(|a| agent(a)).collect(),
        ..Route::default()
    }
}

fn list(w: &mut World, machine: &str, routes: Vec<Route>, runtimes: Option<&[&str]>) {
    let limits = Limits {
        runtimes: runtimes.map(|rs| rs.iter().map(|r| (*r).to_string()).collect()),
        ..Limits::default()
    };
    let own = w.listings.get(&MachineId::new(machine)).cloned();
    w.apply(&Event::MachineListed {
        machine: MachineId::new(machine),
        listing: Box::new(Listing {
            routes,
            limits: [(MachineId::new(machine), limits)].into(),
            ..own.unwrap_or_default()
        }),
    });
}

fn set(w: &mut World, role: Option<Role>, key: &str, value: &str, by: &str) {
    w.apply(&Event::SettingSet {
        scope: Scope::Task(six()),
        role,
        key: key.into(),
        value: Value::Text(value.into()),
        by: by.into(),
    });
}

fn runs(s: &Selection) -> String {
    [&s.runtime, &s.model, &s.effort]
        .into_iter()
        .flatten()
        .map(|(v, _)| v.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn review(w: &World, seat: &str) -> Selection {
    let seat = Some(seat);
    w.selection_on(
        &group(),
        Role::Reviewer,
        Some(&six()),
        Some("plan-review"),
        seat,
        None,
    )
}

#[test]
fn a_route_replaces_the_stage_and_group_choice_whole_and_the_highest_match_wins() {
    let plain = two_seats(SEATS);
    assert_eq!(runs(&review(&plain, "plan-architect")), "octavo octavo-9");
    let reviewers = Route {
        roles: vec![Who::Role(Role::Reviewer)],
        ..route("reviews", &["deep", "second"])
    };
    let seat = Route {
        priority: 5,
        reviewers: vec!["plan-specialist".into()],
        stages: vec!["plan-review".into()],
        projects: vec![ankh()],
        ..route("specialist", &["quick"])
    };
    let post = Route {
        priority: 9,
        projects: vec![ProjectId::new("post")],
        ..route("post", &["second"])
    };
    let away = Route {
        priority: 9,
        machines: vec![MachineId::new("quirm")],
        ..route("away", &["second"])
    };
    let mut w = plain.clone();
    list(&mut w, "local", vec![reviewers, seat, post, away], None);
    for (name, runs_as, by) in [
        ("plan-architect", "hex opus high", "reviews"),
        ("plan-specialist", "hex haiku low", "specialist"),
    ] {
        let s = review(&w, name);
        assert_eq!(runs(&s), runs_as, "{name}");
        assert_eq!(s.routed.as_ref().unwrap().route, by);
        assert!(s.refused.is_none());
        for (_, pick) in [&s.runtime, &s.model, &s.effort].into_iter().flatten() {
            assert!(matches!(pick, crate::stages::Pick::Route(r) if r == by));
        }
    }
    let author = w.selection(&group(), Role::Author, Some(&six()));
    assert_eq!(runs(&author), "hex sonnet low", "no route is for authors");
    assert!(author.routed.is_none());
    let l = w.launch(&group(), Role::Reviewer, &six(), None).unwrap();
    assert_eq!(
        (l.brief.runtime.as_deref(), l.brief.model.as_deref()),
        (Some("hex"), Some("opus"))
    );
    assert!(w.launch_wait(&l, "hex", 0).is_none());
    assert!(
        w.launch_wait(&l, "octavo", 0).is_none(),
        "the route lists second, which runs octavo"
    );
    let mut reloaded = World::from_loaded(w.objects(), Default::default());
    reloaded.catalog.clone_from(&w.catalog);
    assert_eq!(
        runs(&review(&reloaded, "plan-specialist")),
        "hex haiku low",
        "the stored list keeps the routes"
    );
    let mut edited = w.clone();
    assert!(edited.still_wanted(&l, "hex"));
    list(&mut edited, "local", vec![route("all", &["quick"])], None);
    assert!(
        !edited.still_wanted(&l, "hex"),
        "a start made before the save is made again"
    );
    let kinds: Vec<String> = w
        .route_preview(&six())
        .iter()
        .map(|p| {
            let who = p.seat.as_deref().unwrap_or(p.role.name());
            format!("{} {who}: {}", p.stage, runs(&p.selection))
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "plan refiner: hex sonnet low",
            "plan-review plan-architect: hex opus high",
            "plan-review plan-specialist: hex haiku low",
            "implement author: hex sonnet low",
        ]
    );
    let misspelt = Route {
        stages: vec!["plan-reveiw".into()],
        ..route("misspelt", &["second"])
    };
    list(&mut w, "local", vec![misspelt], None);
    assert!(w.route_preview(&six()).iter().all(|p| p.unmatched));
    assert_eq!(runs(&review(&w, "plan-architect")), "octavo octavo-9");
    list(
        &mut w,
        "local",
        vec![route("a", &["deep"]), route("b", &["second"])],
        None,
    );
    let tied = review(&w, "plan-architect").refused.unwrap();
    assert!(tied.contains("routes a and b both match"), "{tied}");
}

#[test]
fn the_machine_that_runs_it_decides_the_route_and_the_eligible_agent() {
    let mut w = two_seats(SEATS);
    let any = || vec![route("any", &["deep", "second"])];
    list(&mut w, "local", any(), Some(&["octavo"]));
    let s = review(&w, "plan-architect");
    assert_eq!(runs(&s), "octavo octavo-1");
    let passed = &s.routed.unwrap().passed;
    assert!(
        passed[0].starts_with("deep: local may not start hex"),
        "{passed:?}"
    );
    list(&mut w, "local", any(), Some(&[]));
    let due = Effect::StartReview {
        issue: six(),
        round: 1,
    };
    let wait = w.start_wait(&due, 0).unwrap().reason;
    assert_eq!(wait, "route any has no agent local may start");
    let l = w.launch(&group(), Role::Reviewer, &six(), None).unwrap();
    assert_eq!(w.launch_wait(&l, "hex", 0).unwrap().reason, wait);

    list(&mut w, "local", Vec::new(), Some(&["octavo"]));
    let s = w.selection(&group(), Role::Author, Some(&six()));
    assert_eq!(runs(&s), "hex sonnet low");
    assert!(
        s.refused.unwrap().contains("local may not start hex"),
        "runtimes hold work no route matches too"
    );

    let mut ankh_file = two_seats(SEATS);
    ankh_file.here = Some(MachineId::new("ankh"));
    list(&mut ankh_file, "ankh", vec![route("own", &["deep"])], None);
    list(
        &mut ankh_file,
        "quirm",
        vec![route("own", &["second"])],
        None,
    );
    let mut quirm_file = ankh_file.clone();
    quirm_file.here = Some(MachineId::new("quirm"));
    for (machine, expected) in [("ankh", "hex opus high"), ("quirm", "octavo octavo-1")] {
        set(
            &mut ankh_file,
            Some(Role::Reviewer),
            "machine",
            machine,
            "person",
        );
        set(
            &mut quirm_file,
            Some(Role::Reviewer),
            "machine",
            machine,
            "person",
        );
        for w in [&ankh_file, &quirm_file] {
            let s = review(w, "plan-architect");
            assert_eq!(runs(&s), expected, "{machine} as {} sees it", w.here());
        }
    }
    let plan = ankh_file.project_flow(&ankh()).stages[0].clone();
    for (machine, expected) in [("ankh", "opus"), ("quirm", "octavo-1")] {
        let on = MachineId::new(machine);
        let warm = ankh_file.warm_choice(&group(), Role::Refiner, &ankh(), &plan, &on);
        assert_eq!(warm.unwrap().model.as_deref(), Some(expected), "{machine}");
    }
    let folder = crate::ids::FolderId::new("f1");
    let quirm = MachineId::new("quirm");
    ankh_file.folders.get_mut(&folder).unwrap().machine = quirm;
    ankh_file.issues.get_mut(&six()).unwrap().folder = Some(folder.clone());
    let author = ankh_file.selection(&group(), Role::Author, Some(&six()));
    assert_eq!(runs(&author), "octavo octavo-1", "its folder is on quirm");
    let l = ankh_file
        .launch(&group(), Role::Author, &six(), Some(&folder))
        .unwrap();
    assert_eq!(l.brief.runtime.as_deref(), Some("octavo"));

    let start = Effect::StartAgent {
        group: group(),
        role: Role::Author,
        issue: six(),
        folder: Some(folder.clone()),
    };
    list(
        &mut ankh_file,
        "quirm",
        vec![route("own", &["deep"])],
        Some(&["octavo"]),
    );
    for (pin, why) in [
        (None, "route own has no agent quirm may start"),
        (Some("hex"), "quirm may not start hex"),
    ] {
        if let Some(pin) = pin {
            set(&mut ankh_file, None, "runtime", pin, "person");
        }
        let w = &ankh_file;
        let l = w
            .launch(&group(), Role::Author, &six(), Some(&folder))
            .unwrap();
        let shown = w.route_preview(&six());
        let shown = shown.iter().find(|p| p.role == Role::Author).unwrap();
        assert_eq!(w.start_machine(&start).as_ref(), Some(&l.machine));
        assert_eq!(shown.machine, l.machine);
        for said in [
            shown.selection.refused.clone(),
            w.start_wait(&start, 0).map(|wait| wait.reason),
            w.launch_wait(&l, "hex", 0).map(|wait| wait.reason),
        ] {
            assert!(said.as_ref().is_some_and(|s| s.contains(why)), "{said:?}");
        }
    }
    let genua = MachineId::new("genua");
    ankh_file.folders.get_mut(&folder).unwrap().machine = genua;
    let l = ankh_file
        .launch(&group(), Role::Author, &six(), Some(&folder))
        .unwrap();
    for wait in [
        ankh_file.launch_wait(&l, "hex", 0),
        ankh_file.start_wait(&start, 0),
    ] {
        let why = wait.unwrap().reason;
        assert!(why.contains("looks after genua"), "{why}");
    }
}

#[test]
fn only_a_persons_runtime_leaves_the_route_and_every_other_value_is_kept_or_named() {
    let base = || {
        let mut w = two_seats(SEATS);
        list(&mut w, "local", vec![route("hexes", &["deep"])], None);
        w
    };
    let check = |w: &World, expected: &str, passed: &[&str]| {
        let s = review(w, "plan-architect");
        assert_eq!(runs(&s), expected);
        let said = s.routed.unwrap().passed;
        assert_eq!(said.len(), passed.len(), "{said:?}");
        for (said, word) in said.iter().zip(passed) {
            assert!(said.contains(word), "{said}");
        }
        assert!(s.refused.is_none(), "{:?}", s.refused);
    };

    let mut w = base();
    set(&mut w, None, "runtime", "octavo", "person");
    check(&w, "octavo octavo-9", &["a person set runtime octavo"]);
    let mut l = w.launch(&group(), Role::Reviewer, &six(), None).unwrap();
    assert!(w.launch_wait(&l, "octavo", 0).is_none());

    let mut w = base();
    let wait = w.launch_wait(&l, "octavo", 0).unwrap().reason;
    assert_eq!(wait, "route hexes lists no agent that runs octavo");
    set(&mut w, None, "model.octavo", "octavo-7", "person");
    set(&mut w, None, "effort", "low", "person");
    check(&w, "hex opus low", &["model.octavo octavo-7"]);
    set(&mut w, None, "model.hex", "haiku", "person");
    set(&mut w, None, "effort", "dreadful", "person");
    check(
        &w,
        "hex haiku high",
        &[
            "model.octavo octavo-7",
            "effort dreadful: hex does not take it",
        ],
    );

    let workflow = |program: &str, model: &str| {
        serde_json::json!([
            {"name": "plan"},
            {"name": "plan-review", "reviewers": ["plan-architect", "plan-specialist"],
             "program": program, "model": model},
            {"name": "implement", "checkout": "worktree"},
        ])
    };
    let mut w = base();
    w.apply(&saved(&six(), workflow("octavo", "octavo-9"), 1));
    check(
        &w,
        "hex opus high",
        &["the issue's workflow: it names octavo"],
    );
    w.apply(&saved(&six(), workflow("hex", "octavo-9"), 2));
    check(&w, "hex opus high", &[]);
    w.apply(&saved(&six(), workflow("hex", "haiku"), 3));
    check(&w, "hex haiku high", &[]);
    let both = || vec![route("both", &["second", "deep"])];
    list(&mut w, "local", both(), None);
    check(&w, "hex haiku high", &[]);
    set(&mut w, None, "runtime", "octavo", "person");
    check(&w, "octavo octavo-1", &[]);

    let mut w = base();
    l.brief.model = Some("octavo-1".into());
    start_seat(&mut w, l, Some("s1".into()));
    let old = w.agents.keys().next().unwrap().clone();
    w.apply(&Event::AgentChanged {
        agent: old.clone(),
        state: AgentState::Ended,
        lost: false,
    });
    let barred = "route hexes lists no agent that runs octavo";
    assert_eq!(w.route_bars(&w.agents[&old]).unwrap(), barred);
    let mut again = w.launch(&group(), Role::Reviewer, &six(), None).unwrap();
    assert_eq!(again.brief.runtime.as_deref(), Some("hex"));
    again.brief.runtime = Some("octavo".into());
    again.resume = Some(crate::launch::Resume {
        from: old.clone(),
        session_id: "s1".into(),
        message: String::new(),
        messages: Vec::new(),
        by_person: true,
    });
    assert_eq!(w.launch_wait(&again, "octavo", 0).unwrap().reason, barred);
    set(&mut w, None, "runtime", "octavo", "person");
    assert!(w.route_bars(&w.agents[&old]).is_none(), "a person's pin");
    list(&mut w, "local", Vec::new(), Some(&["octavo"]));
    w.agents.get_mut(&old).unwrap().runtime = None;
    let why = w.route_bars(&w.agents[&old]).unwrap();
    assert!(
        why.contains("local may not start hex"),
        "an agent with no recorded runtime ran the default: {why}"
    );
}

#[test]
fn a_summary_route_names_the_writer_unless_the_setting_does() {
    let mut w = two_seats(SEATS);
    w.small_models = ["hex", "octavo"]
        .map(|r| (r.to_string(), "haiku".to_string()))
        .into();
    let writes = |w: &World| w.summary_model(&six()).map(|(r, m)| format!("{r} {m}"));
    let notes = |id: &str| Route {
        roles: vec![Who::Summary],
        projects: vec![ankh()],
        ..route("notes", &[id])
    };
    assert_eq!(writes(&w).as_deref(), Ok("hex haiku"));
    list(&mut w, "local", vec![route("any", &["second"])], None);
    assert_eq!(
        writes(&w).as_deref(),
        Ok("hex haiku"),
        "it names no summary"
    );
    list(&mut w, "local", vec![notes("second")], None);
    assert_eq!(writes(&w).as_deref(), Ok("octavo octavo-1"));
    list(&mut w, "local", vec![notes("second")], Some(&["hex"]));
    let why = writes(&w).unwrap_err();
    assert!(why.contains("local may not start octavo"), "{why}");
    let mut none = notes("second");
    none.agents[0].runtime = "omnian".into();
    list(&mut w, "local", vec![none], None);
    let why = writes(&w).unwrap_err();
    assert_eq!(why, "route notes: omnian writes no summaries");
    w.apply(&Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "summary_model".into(),
        value: Value::Text("hex:sonnet".into()),
        by: "person".into(),
    });
    assert_eq!(writes(&w).as_deref(), Ok("hex sonnet"), "a person set it");
    list(&mut w, "local", vec![notes("second")], Some(&["octavo"]));
    let why = writes(&w).unwrap_err();
    assert!(why.contains("local may not start hex"), "{why}");
}

#[test]
fn an_escalated_author_stays_on_the_routes_ladders() {
    let mut w = two_seats(SEATS);
    list(&mut w, "local", vec![route("authors", &["quick"])], None);
    let step = |w: &mut World, agent: Option<AgentSpec>, effort: &str| {
        w.issues.get_mut(&six()).unwrap().escalations = vec![Escalation {
            round: 2,
            at: 1,
            reason: "review block".into(),
            effort: Some(effort.into()),
            agent,
        }];
        w.selection(&group(), Role::Author, Some(&six()))
    };
    let s = step(&mut w, None, "medium");
    assert_eq!(runs(&s), "hex haiku medium");
    assert_eq!(s.agent.unwrap().id, "quick");
    let edited = route("authors", &["deep"]);
    list(&mut w, "local", vec![edited], None);
    let s = step(&mut w, None, "medium");
    assert_eq!(runs(&s), "hex opus high", "deep starts above the old step");
    set(&mut w, Some(Role::Author), "effort", "low", "refiner-1");
    let s = step(&mut w, None, "medium");
    assert_eq!(
        runs(&s),
        "hex opus medium",
        "a step up from a plan's effort"
    );
    list(&mut w, "local", vec![route("authors", &["quick"])], None);
    let s = step(&mut w, Some(agent("deep")), "high");
    assert_eq!(runs(&s), "hex opus high");
    assert!(s.routed.unwrap().passed.is_empty());
    let s = step(&mut w, Some(agent("second")), "max");
    assert_eq!(
        runs(&s),
        "hex haiku low",
        "second is on no ladder, and its effort goes with it"
    );
    let passed = s.routed.unwrap().passed;
    assert!(passed[0].starts_with("escalation to second"), "{passed:?}");
}
