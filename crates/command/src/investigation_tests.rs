use super::*;
use crate::command::Command;
use crate::command::Commands as _;
use crate::event::{Event, Verdict};
use crate::model::{AgentState, Plan};
pub(crate) use temet_work_world::fixture::investigation::{
    MINUTE, brief_of, close_by_loop, close_by_person, closed_list, end, investigated,
    investigating, tick, titled,
};
pub use temet_work_world::fixture::investigation::{ankh, group, project, short, sync, watch};

#[test]
fn investigators_start_and_stop_with_their_groups_demand() {
    investigated_or_the_investigators_end_ends_the_investigation();
}

fn investigated_or_the_investigators_end_ends_the_investigation() {
    investigated_ends_the_investigation_and_stops_it();
    an_ended_investigator_ends_the_investigation();
}

fn investigated_ends_the_investigation_and_stops_it() {
    let mut w = short(None);
    tick(&mut w, 0);
    let me = AgentId::new("investigator-1");
    let done = Command::Investigated { group: watch() };
    let events = w.events(Some(&me), &done).expect("accepted");
    assert_eq!(
        events,
        [Event::Investigated {
            group: watch(),
            agent: me.clone(),
        }]
    );
    assert_eq!(
        w.apply(&events[0]),
        [Effect::StopAgent { agent: me.clone() }]
    );
    assert!(!w.waiting_on(&w.agents[&me]), "done, so not reminded");
    assert_eq!(
        w.investigation_events(5, false),
        [Event::InvestigationEnded {
            group: watch(),
            at_ms: 5,
            filed: 0,
        }],
        "it ends even before its session is seen to stop"
    );
    for e in w.investigation_events(5, false) {
        w.apply(&e);
    }
    assert_eq!(w.investigating(&watch()), None);
    assert_eq!(w.investigations[&watch()].ended_ms, Some(5));
    let why = w.events(Some(&me), &done).expect_err("over");
    assert!(why.contains("is over"), "{why}");
    let mut w = short(None);
    tick(&mut w, 0);
    let person = w.events(None, &done).expect_err("a person");
    assert!(person.contains("a person may not run it"), "{person}");
    let other = w
        .events(
            Some(&me),
            &Command::Investigated {
                group: GroupId::new("guild"),
            },
        )
        .expect_err("another group");
    assert!(other.contains("not guild"), "{other}");
}

fn an_ended_investigator_ends_the_investigation() {
    let mut w = short(None);
    tick(&mut w, 0);
    w.apply(&Event::IssueFiled {
        unlabelled: Vec::new(),
        part_of: None,
        group: watch(),
        agent: AgentId::new("investigator-1"),
        issue: IssueId::new("ankh", "7"),
        title: "Wind the clock".into(),
        milestone: Some(MilestoneId::new("First")),
        unlinked: Vec::new(),
    });
    w.apply(&Event::AgentChanged {
        agent: AgentId::new("investigator-1"),
        state: AgentState::Ended,
        lost: false,
    });
    assert_eq!(
        w.investigation_events(7, false),
        [Event::InvestigationEnded {
            group: watch(),
            at_ms: 7,
            filed: 1,
        }]
    );
}

const BODY: &str = "Filed by session watch-12.\n## What it is for\n## What changes\n## Done when\n## Out of scope\nWind it";

#[test]
fn filing_checks_project_format_sender_and_milestone() {
    project_issue_format_applies_to_file_and_issue_write();
    file_takes_the_last_milestone_and_links_only_what_its_investigation_filed_or_waits_for();
    filing_checks_the_sender_project_and_milestone();
}

fn project_issue_format_applies_to_file_and_issue_write() {
    use crate::flow::tests::format_file;
    let me = AgentId::new("investigator-1");
    let mut base = investigating();
    base.agents.get_mut(&me).unwrap().session_id = None;
    let write = |body: &str| Command::Write {
        id: "boots".into(),
        repo: "FAKE:CITY/Ankh".into(),
        guard: Default::default(),
        write: crate::write::Write::Issue {
            title: "fix: the boots leak".into(),
            body: body.into(),
            labels: vec![],
            milestone: None,
            milestone_name: None,
            workflow: None,
            depends_on: vec![],
        },
    };
    for (input, valid) in [
        (serde_json::json!({"depends_on":[0]}), false),
        (serde_json::json!({"workflow":{"until":""}}), false),
        (serde_json::json!({"workflow":{"stages":[]}}), false),
        (
            serde_json::json!({"workflow":{"stages":[{"name":"plan","after":["missing"]}]}}),
            false,
        ),
        (
            serde_json::json!({"depends_on":[],"workflow":{"runs":true}}),
            true,
        ),
    ] {
        let mut command = write(BODY);
        if let Command::Write { write, .. } = &mut command {
            let mut raw = serde_json::to_value(&*write).unwrap();
            raw.as_object_mut()
                .unwrap()
                .extend(input.as_object().unwrap().clone());
            *write = serde_json::from_value(raw).unwrap();
        }
        assert_eq!(base.events(None, &command).is_ok(), valid, "{input}");
        if valid {
            assert!(World::default().events(None, &command).is_err());
            let mut ambiguous = base.clone();
            ambiguous.apply(&project("watch", "city/ankh"));
            assert!(
                ambiguous
                    .events(None, &command)
                    .unwrap_err()
                    .contains("more than one")
            );
        }
    }
    let file_with = |text: &str| {
        let mut command = file("ankh", "Wind the clock", None);
        if let Command::File { body, .. } = &mut command {
            *body = text.into();
        }
        command
    };
    let required = "issue_sections=['Done when']";
    for (settings, body, missing) in [
        (required, "Wind it", Some("## Done when")),
        (required, "~~~\n## Done when\n~~~", Some("## Done when")),
        (required, "### DONE when:", None),
        ("", "Wind it", None),
        ("filed_by=true", "Wind it", Some("Filed by session")),
        (
            "filed_by=true",
            "Filed by session .",
            Some("Filed by session"),
        ),
        (
            "filed_by=true",
            "~~~\nFiled by session x.\n~~~",
            Some("Filed by session"),
        ),
        ("filed_by=true", "Filed by session watch-12.\nWind it", None),
    ] {
        let mut w = base.clone();
        w.apply(&format_file("ankh", settings));
        let filed = crate::command::filing(&w, Some(&me), &file_with(body));
        let asked = w.events(None, &write(body));
        let case = format!("{settings} {body:?}");
        let unsigned =
            missing.is_some_and(|m| m.starts_with("Filed")) && body != "Filed by session .";
        if unsigned {
            assert!(filed.unwrap_err().contains("Filed by session"), "{case}");
            assert!(asked.is_ok(), "a person names no session: {case}");
        } else if let Some(missing) = missing {
            assert!(filed.unwrap_err().contains(missing), "{case}");
            assert!(asked.unwrap_err().contains(missing), "{case}");
        } else {
            assert!(
                matches!(filed,Ok(Effect::File{body:b,..}) if b==body),
                "{case}"
            );
            let events = asked.unwrap();
            assert!(matches!(&events[..], [Event::WriteAsked { .. }]), "{case}");
            w.apply(&events[0]);
            w.apply(&format_file("ankh", "issue_sections=['Why']"));
            assert!(w.events(None, &write(body)).unwrap().is_empty(), "{case}");
            assert!(
                w.events(None, &write("Changed"))
                    .unwrap_err()
                    .contains("another write"),
                "{case}"
            );
        }
    }
    let check_missing = |text: &str, missing: &str| {
        let expected = format!("the issue lacks {missing}");
        assert_eq!(
            crate::command::filing(&base, Some(&me), &file_with(text)).unwrap_err(),
            expected,
            "File {text:?}"
        );
        assert_eq!(
            base.events(None, &write(text)).unwrap_err(),
            expected,
            "Write {text:?}"
        );
    };
    for name in crate::flow::default_facts().issue_sections {
        let heading = format!("## {name}");
        check_missing(&BODY.replace(&heading, "text"), &heading);
    }
    let all = "## What it is for, ## What changes, ## Done when, ## Out of scope";
    check_missing("Wind it", all);
    check_missing(&format!("```\n{BODY}\n```"), all);
    check_missing(
        &BODY.replace("## Done when\n", "~~~\n## Done when\n~~~\n"),
        "## Done when",
    );
    base.apply(&format_file("ankh", "filed_by=true"));
    base.agents.get_mut(&me).unwrap().session_id = Some("watch-12".into());
    let mut cmd = file("ankh", "Wind the clock", None);
    for text in ["Wind it", "Filed by session watch-12.\n\nWind it"] {
        if let Command::File { body, .. } = &mut cmd {
            *body = text.into()
        }
        assert!(
            matches!(crate::command::filing(&base, Some(&me),&cmd),Ok(Effect::File{body,..}) if body=="Filed by session watch-12.\n\nWind it"),
            "{text}"
        );
    }
    assert!(
        base.issue_format(&ankh())
            .issue_body("Filed by session other.", Some("watch-12"))
            .is_err()
    );
}

/// A filing of `title` as a fix, or of a blank title as it is.
fn file(project: &str, title: &str, milestone: Option<&str>) -> Command {
    let kind = if title.trim().is_empty() { "" } else { "fix: " };
    Command::File {
        labels: Vec::new(),
        part_of: None,
        project: ProjectId::new(project),
        title: format!("{kind}{title}"),
        body: BODY.into(),
        milestone: milestone.map(String::from),
        depends_on: vec![IssueId::new("ankh", "1")],
    }
}

fn file_takes_the_last_milestone_and_links_only_what_its_investigation_filed_or_waits_for() {
    file_takes_the_groups_last_milestone_by_default();
    the_investigator_may_link_an_issue_its_running_investigation_filed_and_no_other();
    file_links_each_issue_it_waits_for_once_and_refuses_one_no_tracker_can_name();
}

fn file_takes_the_groups_last_milestone_by_default() {
    let w = investigating();
    let me = AgentId::new("investigator-1");
    assert_eq!(
        crate::command::filing(&w, Some(&me), &file("ankh", "Wind the clock", None)),
        Ok(Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: watch(),
            agent: me.clone(),
            source: ankh(),
            title: "fix: Wind the clock".into(),
            body: BODY.into(),
            milestone: Some(MilestoneId::new("Second")),
            depends_on: vec![IssueId::new("ankh", "1")],
        })
    );
    let named = crate::command::filing(
        &w,
        Some(&me),
        &file("ankh", "Wind the clock", Some("First")),
    )
    .expect("a milestone the group takes");
    assert!(matches!(named, Effect::File { milestone: Some(m), .. } if m.0 == "First"));
    assert_eq!(
        w.events(Some(&me), &file("ankh", "Wind the clock", None)),
        Ok(vec![])
    );
    let mut every = World::replay(&[project("ankh", "city/ankh"), group(&[], None, None)]).0;
    tick(&mut every, 0);
    assert!(matches!(
        crate::command::filing(&every, Some(&me), &file("ankh", "Wind the clock", None)),
        Ok(Effect::File {
            milestone: None,
            ..
        })
    ));
}

fn the_investigator_may_link_an_issue_its_running_investigation_filed_and_no_other() {
    let mut w = investigating();
    let me = AgentId::new("investigator-1");
    let filed = IssueId::new("ankh", "2");
    for e in [
        Event::IssueSynced {
            labels: None,
            issue: filed.clone(),
            title: "Wind the clock".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 2,
            from_outside: false,
            closed: false,
        },
        Event::IssueFiled {
            unlabelled: Vec::new(),
            part_of: None,
            group: watch(),
            agent: me.clone(),
            issue: filed.clone(),
            title: "Wind the clock".into(),
            milestone: None,
            unlinked: vec![(IssueId::new("ankh", "1"), "not found".into())],
        },
    ] {
        w.apply(&e);
    }
    let depend = |issue: &IssueId| Command::Depend {
        issue: issue.clone(),
        on: vec![IssueId::new("ankh", "1")],
    };
    assert_eq!(
        crate::command::depending(&w, Some(&me), &depend(&filed)),
        Ok(vec![Effect::BlockedBy {
            issue: filed.clone(),
            on: IssueId::new("ankh", "1"),
        }])
    );
    let other = IssueId::new("ankh", "1");
    let refused = crate::command::depending(
        &w,
        Some(&me),
        &Command::Depend {
            issue: other,
            on: vec![filed.clone()],
        },
    )
    .expect_err("not filed by it");
    assert!(
        refused.contains("investigator-1 is the investigator of watch"),
        "{refused}"
    );
    end(&mut w, 1);
    assert!(crate::command::depending(&w, Some(&me), &depend(&filed)).is_err());
    w.apply(&Event::DependencyLinked {
        issue: filed.clone(),
        on: IssueId::new("ankh", "1"),
        at_ms: 7,
    });
    assert_eq!(w.issues[&filed].depends_on, [IssueId::new("ankh", "1")]);
    assert_eq!(
        w.links_made.get(&(filed, IssueId::new("ankh", "1"))),
        Some(&7)
    );
}

fn file_links_each_issue_it_waits_for_once_and_refuses_one_no_tracker_can_name() {
    let w = investigating();
    let me = AgentId::new("investigator-1");
    let twice = Command::File {
        labels: Vec::new(),
        part_of: None,
        project: ankh(),
        title: "fix: wind the clock".into(),
        body: BODY.into(),
        milestone: None,
        depends_on: vec![IssueId::new("ankh", "1"), IssueId::new("ankh", "1")],
    };
    assert!(matches!(
        crate::command::filing(&w, Some(&me), &twice),
        Ok(Effect::File { depends_on, .. }) if depends_on == [IssueId::new("ankh", "1")]
    ));
    let elsewhere = Command::File {
        labels: Vec::new(),
        part_of: None,
        project: ankh(),
        title: "fix: wind the clock".into(),
        body: BODY.into(),
        milestone: None,
        depends_on: vec![IssueId::new("pseudopolis", "4")],
    };
    assert_eq!(
        crate::command::filing(&w, Some(&me), &elsewhere),
        Err("pseudopolis#4 is in pseudopolis, which is no configured project or area".into())
    );
}

fn filing_checks_the_sender_project_and_milestone() {
    a_person_can_file_but_another_agent_cannot();
    file_is_refused_for_a_project_the_group_does_not_take();
    file_is_refused_for_a_milestone_the_group_does_not_take();
    file_is_refused_for_an_open_issue_with_the_same_title();
    an_agent_may_not_set_investigate();
}

fn a_person_can_file_but_another_agent_cannot() {
    let w = investigating();
    let command = file("ankh", "Wind the clock", None);
    let mut configured = w.clone();
    configured.apply(&project("watch", "ankh-morpork/watch"));
    configured.apply(&Event::MilestoneSynced {
        project: ProjectId::new("watch"),
        milestone: MilestoneId::new("First"),
        due: None,
        number: None,
        open: true,
    });
    let mut labelled = file("watch", "Wind the clock", Some("First"));
    if let Command::File { labels, .. } = &mut labelled {
        labels.push("boots".into());
    }
    assert!(
        matches!(crate::command::filing(&configured, None, &labelled), Ok(Effect::File { group, labels, milestone: Some(m), .. }) if group.0.is_empty() && labels == ["boots"] && m.0 == "First")
    );
    assert!(matches!(
        crate::command::filing(&w, None, &command),
        Ok(Effect::File {
            milestone: None,
            ..
        })
    ));
    assert!(crate::command::filing(&w, None, &file("klatch", "Wind it", None)).is_ok());
    for bad in [
        file("ankh", " ", None),
        file("ankh", "Wind it", Some("Unknown")),
        file("pseudopolis", "Wind it", None),
    ] {
        assert!(crate::command::filing(&w, None, &bad).is_err(), "{bad:?}");
    }
    if let Command::File { depends_on, .. } = &mut labelled {
        depends_on.push(IssueId::new("pseudopolis", "2"));
    }
    assert!(crate::command::filing(&configured, None, &labelled).is_err());
    let refiner = crate::command::filing(&w, Some(&AgentId::new("refiner-9")), &command)
        .expect_err("a refiner");
    assert!(
        refiner.contains("a refiner files pieces with --part-of"),
        "{refiner}"
    );
    let stranger = crate::command::filing(&w, Some(&AgentId::new("investigator-7")), &command)
        .expect_err("not started");
    assert!(
        stranger.contains("not an agent this daemon started"),
        "{stranger}"
    );
    let mut over = w.clone();
    end(&mut over, 1);
    let ended = crate::command::filing(&over, Some(&AgentId::new("investigator-1")), &command)
        .expect_err("over");
    assert!(ended.contains("is over"), "{ended}");
}

fn file_is_refused_for_a_project_the_group_does_not_take() {
    let w = investigating();
    let why = crate::command::filing(
        &w,
        Some(&AgentId::new("investigator-1")),
        &file("klatch", "Wind the clock", None),
    )
    .expect_err("klatch");
    assert_eq!(why, "watch takes no issues from klatch; it files in: ankh");
}

fn file_is_refused_for_a_milestone_the_group_does_not_take() {
    let mut w = investigating();
    let why = crate::command::filing(
        &w,
        Some(&AgentId::new("investigator-1")),
        &file("ankh", "Wind the clock", Some("Later")),
    )
    .expect_err("Later");
    assert_eq!(
        why,
        "watch does not take milestone Later; it takes: First, Second"
    );

    let parent = IssueId::new("ankh", "1");
    w.apply(&sync("2", Some("First")));
    w.apply(&Event::DependencyLinked {
        issue: IssueId::new("ankh", "2"),
        on: parent.clone(),
        at_ms: 1,
    });
    let refiner = AgentId::new("refiner-9");
    let piece = |milestone| Command::File {
        labels: Vec::new(),
        project: ankh(),
        title: "feat: wind the clock".into(),
        body: BODY.into(),
        milestone,
        depends_on: vec![],
        part_of: Some(parent.clone()),
    };
    for (inherited, reason) in [
        (Some("Later"), "does not take milestone Later"),
        (None, "requires a milestone"),
    ] {
        w.apply(&sync("1", inherited));
        let why = crate::command::filing(&w, Some(&refiner), &piece(None)).unwrap_err();
        assert!(why.contains(reason), "{inherited:?}: {why}");
        let named = crate::command::filing(&w, Some(&refiner), &piece(Some("First".into())));
        assert!(
            matches!(&named, Ok(Effect::File { milestone: Some(m), .. }) if m.0 == "First"),
            "{inherited:?}: {named:?}"
        );
    }
}

fn file_is_refused_for_an_open_issue_with_the_same_title() {
    let w = investigating();
    let me = AgentId::new("investigator-1");
    let why = crate::command::filing(&w, Some(&me), &file("ankh", "  Issue 1 ", None))
        .expect_err("a duplicate");
    assert!(
        why.starts_with("ankh#1 is open with the title \"issue 1\""),
        "{why}"
    );
    let empty =
        crate::command::filing(&w, Some(&me), &file("ankh", " ", None)).expect_err("no title");
    assert_eq!(empty, "an issue needs a title");
    let mut untyped = file("ankh", "Wind the clock", None);
    if let Command::File { title, .. } = &mut untyped {
        *title = "Wind the clock".into();
    }
    let why = crate::command::filing(&w, Some(&me), &untyped).expect_err("no type");
    assert!(
        why.starts_with("the title \"Wind the clock\" needs a type"),
        "{why}"
    );
    let mut w = w;
    w.issues.get_mut(&IssueId::new("ankh", "1")).unwrap().title = "feat(1): issue 1".into();
    assert!(crate::command::filing(&w, Some(&me), &file("ankh", "issue 1", None)).is_err());
    close_by_loop(&mut w, "ankh", "1");
    assert!(crate::command::filing(&w, Some(&me), &file("ankh", "issue 1", None)).is_ok());
}

#[test]
fn investigations_respect_personal_closures_and_project_rules() {
    file_is_refused_for_a_persons_close_in_later_investigations_and_a_merge_close_is_none();
}

fn file_is_refused_for_a_persons_close_in_later_investigations_and_a_merge_close_is_none() {
    file_is_refused_for_an_issue_a_person_closed();
    an_issue_closed_after_its_pull_request_merged_is_not_a_persons_close();
    a_person_closed_issue_stays_refused_in_later_investigations();
}

fn file_is_refused_for_an_issue_a_person_closed() {
    let mut w = investigating();
    let me = AgentId::new("investigator-1");
    close_by_person(&mut w, "ankh", "3", "Wind the clock", 3);
    let why = crate::command::filing(&w, Some(&me), &file("ankh", "  wind the CLOCK ", None))
        .expect_err("a person said no");
    assert_eq!(
        why,
        "ankh#3 was closed by a person with the title \"Wind the clock\"; do not file it again: a \
         person who wants it built reopens it"
    );
    titled(&mut w, "ankh", "4", "Sweep the yard", 4, false);
    close_by_loop(&mut w, "ankh", "4");
    assert!(crate::command::filing(&w, Some(&me), &file("ankh", "Sweep the yard", None)).is_ok());
    close_by_person(&mut w, "klatch", "6", "Roast the beans", 6);
    assert!(crate::command::filing(&w, Some(&me), &file("ankh", "Roast the beans", None)).is_ok());
}

fn an_issue_closed_after_its_pull_request_merged_is_not_a_persons_close() {
    let mut w = short(None);
    tick(&mut w, 0);
    let me = AgentId::new("investigator-1");
    let issue = IssueId::new("ankh", "7");
    let sync = |w: &mut World, closed| {
        titled(w, "ankh", "7", "Mend the bridge", 7, closed);
    };
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Mend the bridge".into(),
        milestone: Some(MilestoneId::new("First")),
        depends_on: vec![],
        order: 7,
        from_outside: false,
        closed: false,
    });
    for e in [
        Event::PlanWritten {
            issue: issue.clone(),
            plan: Plan::default(),
        },
        Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue.clone(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
        Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue.clone(),
            repo: None,
        },
    ] {
        w.apply(&e);
    }
    sync(&mut w, true);
    assert_eq!(w.issues[&issue].stage, Stage::Done);
    assert!(w.issues[&issue].closed_by_loop);

    let brief = brief_of(&w);
    assert_eq!(closed_list(&brief), None, "{brief}");
    assert!(!brief.contains("Mend the bridge"), "{brief}");
    assert!(crate::command::filing(&w, Some(&me), &file("ankh", "Mend the bridge", None)).is_ok());

    sync(&mut w, false);
    sync(&mut w, true);
    let brief = brief_of(&w);
    assert_eq!(closed_list(&brief), None, "{brief}");
}

fn a_person_closed_issue_stays_refused_in_later_investigations() {
    let mut w = short(None);
    close_by_person(&mut w, "ankh", "3", "Wind the clock", 3);
    tick(&mut w, 0);
    investigated(&mut w);
    end(&mut w, 10 * MINUTE);
    let started = tick(&mut w, 130 * MINUTE);
    let [second] = started.as_slice() else {
        panic!("{started:?}");
    };
    assert_eq!(second.agent, AgentId::new("investigator-2"));
    assert_eq!(
        closed_list(&second.brief.task),
        Some(vec!["- ankh#3 Wind the clock"])
    );
    let why = crate::command::filing(
        &w,
        Some(&second.agent),
        &file("ankh", "Wind the clock", None),
    )
    .expect_err("still refused");
    assert!(
        why.starts_with("ankh#3 was closed by a person with the title"),
        "{why}"
    );
}

fn an_agent_may_not_set_investigate() {
    let w = investigating();
    let set = Command::Set {
        guard: crate::version::Guard::FORCE,
        target: crate::settings::Target::parse("ankh#1"),
        role: None,
        key: "investigate".into(),
        value: "The clock tower is the Guild's".into(),
    };
    let why = w
        .events(Some(&AgentId::new("refiner-9")), &set)
        .expect_err("an agent");
    assert_eq!(
        why,
        "only a person sets investigate, because it is text written into every later \
         investigator's brief"
    );
    let person = Command::Set {
        guard: crate::version::Guard::FORCE,
        target: crate::settings::Target::parse("ankh"),
        role: None,
        key: "investigate".into(),
        value: "The clock tower is the Guild's".into(),
    };
    assert!(w.events(None, &person).is_ok());
}
