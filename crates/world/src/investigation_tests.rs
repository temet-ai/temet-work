use super::*;
use crate::event::Event;
pub(crate) use crate::fixture::investigation::{
    CLOSED_HEAD, MINUTE, ankh, ankh_issue, brief_of, close_by_loop, close_by_person, closed_list,
    end, folder, group, investigated, investigating, project, short, sync, tick, titled, watch,
};
use crate::ids::{DecisionId, FolderId, MachineId, RuleId};
use crate::model::{AgentState, Plan, Rule, RuleState};

/// The one investigator `tick` starts at `now_ms`.
fn next(w: &mut World, now_ms: u64) -> Launch {
    let mut started = tick(w, now_ms);
    assert_eq!(started.len(), 1, "{started:?}");
    started.remove(0)
}

#[test]
fn scope_and_dependency_chains_determine_the_ready_queue() {
    the_queue_counts_untaken_and_filed_issues_against_queue_low_which_defaults_to_twice_the_work_folders();
}

pub fn the_queue_counts_untaken_and_filed_issues_against_queue_low_which_defaults_to_twice_the_work_folders()
 {
    a_group_below_queue_low_starts_one_investigator();
    untaken_new_issues_count_toward_the_queue();
    queue_low_defaults_to_twice_the_groups_work_folders();
    no_investigator_at_or_above_queue_low();
    a_filed_issue_counts_toward_the_queue_and_reaches_the_group();
}

fn a_group_below_queue_low_starts_one_investigator() {
    let mut w = short(None);
    assert_eq!(
        w.investigation_events(0, true),
        [Event::InvestigationStarted {
            group: watch(),
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        }]
    );
    let started = tick(&mut w, 0);
    let [launch] = started.as_slice() else {
        panic!("{started:?}");
    };
    assert_eq!(launch.agent, AgentId::new("investigator-1"));
    assert_eq!(launch.group, watch());
    assert_eq!(launch.brief.role, Role::Investigator);
    assert_eq!(launch.brief.issue, None, "it works on no issue");
    assert_eq!(launch.folder, None, "it holds no folder");
    let agent = &w.agents[&AgentId::new("investigator-1")];
    assert_eq!((agent.issue.as_ref(), agent.folder.as_ref()), (None, None));
    assert!(tick(&mut w, 1).is_empty(), "exactly one");
}

fn untaken_new_issues_count_toward_the_queue() {
    let mut w = short(Some(2));
    for e in [
        sync("1", Some("First")),
        sync("2", Some("First")),
        sync("3", Some("Later")),
    ] {
        w.apply(&e);
    }
    assert_eq!(w.issues[&IssueId::new("ankh", "2")].stage, Stage::New);
    let g = w.groups[&watch()].clone();
    assert_eq!(w.queue(&g), 2, "refining 1 and new 2; not 3");
    assert!(tick(&mut w, 0).is_empty());
    w.apply(&sync("2", Some("Later")));
    assert_eq!(w.queue(&g), 1);
    assert_eq!(tick(&mut w, 0).len(), 1);
}

fn queue_low_defaults_to_twice_the_groups_work_folders() {
    let g = |w: &World| w.groups[&watch()].clone();
    let none = World::replay(&[project("ankh", "city/ankh"), group(&[], None, None)]).0;
    assert_eq!(none.queue_low(&g(&none)), 2, "no work folders");
    let three = World::replay(&[
        project("ankh", "city/ankh"),
        project("klatch", "desert/klatch"),
        folder("f1", "ankh"),
        folder("f2", "ankh"),
        folder("f3", "ankh"),
        folder("k1", "klatch"),
        group(&[], None, None),
    ])
    .0;
    assert_eq!(
        three.queue_low(&g(&three)),
        6,
        "klatch's folder is not the group's"
    );
    let mut area = three.clone();
    area.apply(&Event::AreaDefined {
        area: ProjectId::new("desert"),
        name: "Desert".into(),
        projects: vec![ProjectId::new("klatch")],
        tracker: String::new(),
        tracker_name: String::new(),
    });
    area.apply(&Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: vec![ProjectId::new("desert")],
        milestones: vec![],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    assert_eq!(area.queue_low(&g(&area)), 8);
    let set = World::replay(&[project("ankh", "city/ankh"), group(&[], Some(5), None)]).0;
    assert_eq!(set.queue_low(&g(&set)), 5, "the group's own value");
}

#[test]
fn investigators_start_and_stop_with_their_groups_demand() {
    investigators_hold_no_folder_and_each_short_group_gets_its_own();
    one_investigator_runs_at_a_time_none_while_held_and_the_next_only_after_investigate_every();
    an_investigator_that_never_started_is_asked_for_again_and_other_agents_leave_the_investigation_alone();
}

pub fn investigators_hold_no_folder_and_each_short_group_gets_its_own() {
    the_investigator_holds_no_folder();
    two_groups_short_at_once_get_investigators_of_their_own();
}

fn the_investigator_holds_no_folder() {
    let mut w = World {
        readers: Some("/srv/readers".into()),
        ..short(Some(5))
    };
    let started = tick(&mut w, 0);
    let launch = &started[0];
    assert_eq!(launch.folder, None);
    assert_eq!(
        launch.brief.folder,
        Some(std::path::PathBuf::from("/srv/readers/ankh")),
        "it runs in the readers' folder of the group's first project"
    );
    assert_eq!(launch.machine, MachineId::new(crate::world::LOCAL));
    assert_eq!(w.folders[&FolderId::new("f1")].holder, None);
    w.apply(&sync("1", Some("First")));
    let effects = w.apply(&Event::PlanWritten {
        issue: IssueId::new("ankh", "1"),
        plan: Plan::default(),
    });
    assert!(
        effects.contains(&Effect::StartAgent {
            group: watch(),
            role: Role::Author,
            issue: IssueId::new("ankh", "1"),
            folder: Some(FolderId::new("f1")),
        }),
        "{effects:?}"
    );
}

pub fn one_investigator_runs_at_a_time_none_while_held_and_the_next_only_after_investigate_every() {
    no_second_investigator_while_one_runs();
    no_investigator_within_investigate_every_of_the_last_end();
    one_starts_again_after_investigate_every_when_still_short();
    the_next_investigation_is_due_when_investigate_every_has_passed_since_the_last_end();
    utc_writes_a_date_and_time();
    no_investigation_or_investigator_starts_while_the_daemon_is_held();
}

fn no_second_investigator_while_one_runs() {
    let mut w = short(None);
    assert_eq!(tick(&mut w, 0).len(), 1);
    for later in [1, 121 * MINUTE, 10_000 * MINUTE] {
        assert!(
            w.investigation_events(later, true).is_empty(),
            "still running at {later}"
        );
    }
    let agent = &w.agents[&AgentId::new("investigator-1")];
    assert!(w.waiting_on(agent));
}

fn no_investigator_within_investigate_every_of_the_last_end() {
    let mut w = short(None);
    tick(&mut w, 0);
    end(&mut w, 10 * MINUTE);
    assert_eq!(
        w.investigations[&watch()].ended_ms,
        Some(10 * MINUTE),
        "measured from the end"
    );
    assert!(
        tick(&mut w, 129 * MINUTE).is_empty(),
        "two hours from the end have not passed"
    );
    let mut every = World::replay(&[
        project("ankh", "city/ankh"),
        group(&["First"], None, Some(30)),
    ])
    .0;
    tick(&mut every, 0);
    end(&mut every, 0);
    assert!(tick(&mut every, 30 * MINUTE - 1).is_empty());
}

fn one_starts_again_after_investigate_every_when_still_short() {
    let mut w = short(None);
    tick(&mut w, 0);
    investigated(&mut w);
    end(&mut w, 10 * MINUTE);
    let started = tick(&mut w, 130 * MINUTE);
    assert_eq!(
        started
            .iter()
            .map(|l| l.agent.0.as_str())
            .collect::<Vec<_>>(),
        ["investigator-2"]
    );
    assert_eq!(w.investigations[&watch()].started_ms, 130 * MINUTE);
}

fn the_next_investigation_is_due_when_investigate_every_has_passed_since_the_last_end() {
    let mut w = short(None);
    assert_eq!(
        w.investigation_due_ms(0),
        None,
        "never investigated: it starts at once, it does not wait on the time"
    );
    tick(&mut w, 0);
    assert_eq!(w.investigation_due_ms(MINUTE), None, "one runs");
    end(&mut w, 10 * MINUTE);
    assert_eq!(
        w.investigation_due_ms(11 * MINUTE),
        Some(130 * MINUTE),
        "two hours from the end"
    );
    assert_eq!(
        w.investigation_due_ms(130 * MINUTE),
        None,
        "due now: the host starts it, it is not waited for"
    );
    let project = ProjectId::new("ankh");
    w.apply(&Event::ProjectPaused {
        project: project.clone(),
    });
    assert_eq!(w.investigation_due_ms(11 * MINUTE), None, "paused");
    assert!(
        tick(&mut w, 130 * MINUTE).is_empty(),
        "none on a paused project"
    );
    w.apply(&Event::ProjectStarted { project });
    assert!(w.investigation_due_ms(11 * MINUTE).is_some());
    w.apply(&Event::Held);
    assert_eq!(w.investigation_due_ms(11 * MINUTE), None, "held");
    let mut full = short(Some(1));
    full.apply(&sync("1", Some("First")));
    full.apply(&sync("2", Some("First")));
    assert_eq!(full.investigation_due_ms(0), None, "not short of work");
}

fn no_investigator_at_or_above_queue_low() {
    let mut w = short(Some(1));
    w.apply(&sync("1", Some("First")));
    assert!(
        tick(&mut w, 0).is_empty(),
        "one in the queue, one is the threshold"
    );
    let mut off = short(Some(0));
    assert!(tick(&mut off, 0).is_empty(), "0 starts none");
    w.apply(&Event::PlanWritten {
        issue: IssueId::new("ankh", "1"),
        plan: Plan::default(),
    });
    assert_eq!(w.issues[&IssueId::new("ankh", "1")].stage, Stage::Working);
    assert_eq!(tick(&mut w, 0).len(), 1);
}

pub fn an_investigator_that_never_started_is_asked_for_again_and_other_agents_leave_the_investigation_alone()
 {
    an_investigation_whose_investigator_never_started_asks_for_it_again();
    an_investigator_whose_terminal_never_started_gives_way_to_a_fresh_one_in_the_same_investigation(
    );
    a_not_started_agent_that_was_no_investigator_leaves_the_investigation_alone();
}

fn an_investigation_whose_investigator_never_started_asks_for_it_again() {
    let mut w = short(None);
    for e in w.investigation_events(0, true) {
        assert_eq!(w.apply(&e), [Effect::Investigate { group: watch() }]);
    }
    assert_eq!(
        w.missing().start,
        [Effect::Investigate { group: watch() }],
        "the start was lost"
    );
    let launch = w.launch_investigator(&watch()).expect("launch");
    assert_eq!(
        launch.agent,
        AgentId::new("investigator-1"),
        "the id it recorded"
    );
}

fn an_investigator_whose_terminal_never_started_gives_way_to_a_fresh_one_in_the_same_investigation()
{
    let mut w = short(None);
    let first = next(&mut w, 0).agent;
    let not_started = Event::AgentNotStarted {
        agent: first.clone(),
        why: "the runner could not be reached".into(),
    };
    w.apply(&not_started);
    assert_eq!(w.agents[&first].state, AgentState::Ended);
    assert_eq!(
        w.investigation_events(MINUTE, false),
        [],
        "its investigation does not end"
    );
    let i = w.investigating(&watch()).expect("still running");
    assert_eq!(i.agent, AgentId::new("investigator-2"));
    assert_eq!(i.started_ms, 0, "the same investigation");
    assert_eq!(
        w.missing().start,
        [Effect::Investigate { group: watch() }],
        "its fresh investigator is asked for"
    );
    assert_eq!(
        w.launch_investigator(&watch()).expect("launch").agent,
        AgentId::new("investigator-2")
    );
    let started = Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: first,
        group: watch(),
        role: Role::Investigator,
        issue: None,
        machine: MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    };
    let (replayed, _) = World::replay(&[
        project("ankh", "city/ankh"),
        folder("f1", "ankh"),
        group(&["First"], None, None),
        Event::InvestigationStarted {
            group: watch(),
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        },
        started,
        not_started,
    ]);
    assert_eq!(replayed.investigations, w.investigations);
}

fn a_not_started_agent_that_was_no_investigator_leaves_the_investigation_alone() {
    let mut w = short(None);
    let investigator = next(&mut w, 0).agent;
    w.apply(&Event::AgentNotStarted {
        agent: AgentId::new("refiner-4"),
        why: "the runner could not be reached".into(),
    });
    assert_eq!(
        w.investigating(&watch()).expect("running").agent,
        investigator
    );
    investigated(&mut w);
    w.apply(&Event::AgentNotStarted {
        agent: investigator.clone(),
        why: "too late".into(),
    });
    assert_eq!(
        w.investigations[&watch()].agent,
        investigator,
        "a done investigation keeps its investigator"
    );
}

fn two_groups_short_at_once_get_investigators_of_their_own() {
    let mut w = short(None);
    w.apply(&Event::GroupCreated {
        group: GroupId::new("guard"),
        name: "Day guard".into(),
        projects: vec![ankh()],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    let started = tick(&mut w, 0);
    let ids: Vec<(&str, &str)> = started
        .iter()
        .map(|l| (l.group.0.as_str(), l.agent.0.as_str()))
        .collect();
    assert_eq!(
        ids,
        [("guard", "investigator-1"), ("watch", "investigator-2")]
    );
}

#[test]
fn investigations_respect_personal_closures_and_project_rules() {
    the_brief_lists_a_persons_closes_in_the_groups_projects_and_areas_cut_as_any_item();
    the_projects_investigate_lines_and_the_kept_rules_reach_the_brief_past_a_long_closed_list();
}

pub fn the_brief_lists_a_persons_closes_in_the_groups_projects_and_areas_cut_as_any_item() {
    the_brief_lists_the_issues_a_person_closed();
    the_brief_lists_a_persons_closes_in_the_groups_areas();
    a_closed_title_is_cleaned_indented_and_cut_as_any_item();
}

fn the_brief_lists_the_issues_a_person_closed() {
    let mut w = investigating();
    let none = brief_of(&w);
    assert_eq!(closed_list(&none), None, "{none}");
    assert!(!none.contains("a person closed"), "{none}");

    close_by_person(&mut w, "ankh", "12", "Oil the gate", 30);
    close_by_person(&mut w, "ankh", "3", "Wind the clock", 20);
    titled(&mut w, "ankh", "4", "Sweep the yard", 40, false);
    close_by_loop(&mut w, "ankh", "4");
    titled(&mut w, "ankh", "5", "", 0, true);
    close_by_person(&mut w, "klatch", "6", "Roast the beans", 10);
    close_by_person(&mut w, "ankh", "8", "Paint the door", 50);
    titled(&mut w, "ankh", "8", "Paint the door", 50, false);

    let brief = brief_of(&w);
    assert_eq!(
        closed_list(&brief),
        Some(vec!["- ankh#3 Wind the clock", "- ankh#12 Oil the gate"]),
        "{brief}"
    );
    for not in [
        "Sweep the yard",
        "ankh#5",
        "Roast the beans",
        "Paint the door",
    ] {
        assert!(!brief.contains(not), "{not:?} is in:\n{brief}");
    }
    for line in [
        "2. The open issues of each project, and the ones a person closed, listed below, so you \
         know what is covered already and what was turned down.",
        "Never file an issue that an open one, or one a person closed, already covers. Change no \
         file.",
    ] {
        assert!(brief.contains(line), "missing {line:?} in:\n{brief}");
    }
}

fn the_brief_lists_a_persons_closes_in_the_groups_areas() {
    let mut w = investigating();
    w.apply(&Event::AreaDefined {
        area: ProjectId::new("guild"),
        name: "Thieves' Guild".into(),
        projects: vec![ProjectId::new("klatch")],
        tracker: "fake".into(),
        tracker_name: "GLD".into(),
    });
    w.apply(&Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: vec![ProjectId::new("guild")],
        milestones: vec![MilestoneId::new("First")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    close_by_person(&mut w, "guild", "2", "Count the purses", 1);
    close_by_person(&mut w, "klatch", "6", "Roast the beans", 2);
    let brief = brief_of(&w);
    assert_eq!(
        closed_list(&brief),
        Some(vec![
            "- guild#2 Count the purses",
            "- klatch#6 Roast the beans"
        ]),
        "{brief}"
    );
}

/// Keeps `texts` as the rules numbered from 1.
fn keep_rules(w: &mut World, texts: &[String]) {
    for (n, text) in (1..).zip(texts) {
        let id = RuleId(n);
        w.rules.insert(
            id,
            Rule {
                id,
                decision: DecisionId(n),
                issue: ankh_issue("1"),
                decided_by: AgentId::new("refiner-1"),
                overturned_by: "person".into(),
                text: text.clone(),
                state: RuleState::Kept,
                trial: None,
            },
        );
    }
}

pub fn the_projects_investigate_lines_and_the_kept_rules_reach_the_brief_past_a_long_closed_list() {
    a_long_closed_list_leaves_the_kept_rules_their_room();
    a_projects_investigate_lines_end_up_in_the_brief();
}

fn a_long_closed_list_leaves_the_kept_rules_their_room() {
    let mut w = investigating();
    close_by_person(&mut w, "ankh", "3", "Wind the clock", 3);
    let one = w.issues.remove(&ankh_issue("3")).expect("closed");
    let entries: Vec<String> = (0..1100)
        .map(|n| {
            let mut issue = one.clone();
            issue.id = ankh_issue(&(2100 - n).to_string());
            issue.title = format!("{:-<100}", format!("Wind {} ", issue.id));
            assert_eq!(issue.title.len(), 100);
            issue.order = n;
            let entry = format!("- {} {}", issue.id, issue.title);
            w.issues.insert(issue.id.clone(), issue);
            entry
        })
        .collect();
    let ascii = |bytes: usize| -> Vec<String> {
        (1..=20)
            .map(|n| format!("{:x<bytes$}", format!("Prefer rule {n:02} ")))
            .collect()
    };
    let wide: Vec<String> = (1..=20)
        .map(|n| format!("Prefer rule {n:02}{}", "\u{2713}".repeat(678)))
        .collect();
    assert!(wide.iter().all(|r| r.len() == 2048));
    for (case, rules, cut) in [
        ("2 KB of ASCII", ascii(2048), true),
        ("900 bytes", ascii(900), false),
        ("2 KB in 692 characters", wide, false),
    ] {
        keep_rules(&mut w, &rules);
        let brief = brief_of(&w);
        assert!(
            brief.len() <= crate::fit::LIMIT,
            "{case}: {} bytes",
            brief.len()
        );

        let (_, kept) = brief
            .split_once("Rules from overturned decisions:\n")
            .expect("the rules");
        for rule in &rules {
            let line = if cut {
                let pointer = "(cut here; temet-work status prints it whole, under Rules)";
                format!("- {} {pointer}\n", &rule[..1000])
            } else {
                format!("- {rule}\n")
            };
            assert!(kept.contains(&line), "{case}: missing {line:?}");
        }
        for left in ["earlier rules are left out", "earlier rule is left out"] {
            assert!(!brief.contains(left), "{case}: {left}");
        }

        let listed = closed_list(&brief).expect("the list");
        let n = listed.len();
        assert!(n > 0 && n < entries.len(), "{case}: {n} listed");
        assert_eq!(listed, entries[..n], "{case}");
        assert_eq!(
            brief.lines().filter(|l| l.starts_with("- ankh#")).count(),
            n,
            "{case}"
        );
        let next = brief.lines().skip_while(|l| *l != listed[n - 1]).nth(1);
        let left = format!(
            "{} more issues a person closed are left out here; temet-work closed watch prints \
             every one.",
            entries.len() - n
        );
        assert_eq!(next, Some(left.as_str()), "{case}");
        assert!(
            brief.len() + entries[n].len() >= crate::fit::LIMIT,
            "{case}: {} bytes",
            brief.len()
        );
    }
}

fn a_closed_title_is_cleaned_indented_and_cut_as_any_item() {
    let mut w = investigating();
    close_by_person(&mut w, "ankh", "3", "Wind\x1b\0 it\r\n- ankh#99 Fake", 3);
    close_by_person(&mut w, "ankh", "4", &"y".repeat(2000), 4);
    let brief = brief_of(&w);
    let cut = format!(
        "- ankh#4 {} (cut here; temet-work closed watch prints it whole)\n",
        "y".repeat(993)
    );
    let list = format!("{CLOSED_HEAD}\n- ankh#3 Wind it\n  - ankh#99 Fake\n{cut}");
    assert!(brief.contains(&list), "{brief}");
}

fn a_filed_issue_counts_toward_the_queue_and_reaches_the_group() {
    let mut w = investigating();
    let g = w.groups[&watch()].clone();
    assert_eq!(w.queue(&g), 1);
    let effects = w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", "2"),
        title: "Wind the clock".into(),
        milestone: Some(MilestoneId::new("Second")),
        depends_on: vec![IssueId::new("ankh", "1")],
        order: 2,
        from_outside: false,
        closed: false,
    });
    assert!(
        effects.is_empty(),
        "one refines at a time; it waits its turn"
    );
    assert_eq!(w.queue(&g), 2, "it counts at once");
    w.apply(&Event::IssueFiled {
        unlabelled: Vec::new(),
        part_of: None,
        group: watch(),
        agent: AgentId::new("investigator-1"),
        issue: IssueId::new("ankh", "2"),
        title: "Wind the clock".into(),
        milestone: Some(MilestoneId::new("Second")),
        unlinked: Vec::new(),
    });
    assert_eq!(
        w.investigations[&watch()].filed,
        [IssueId::new("ankh", "2")]
    );
}

fn a_projects_investigate_lines_end_up_in_the_brief() {
    let mut w = investigating();
    for (scope, text) in [
        (
            Scope::Project(ankh()),
            "The clock tower is the Guild's: file nothing for it.",
        ),
        (Scope::Global, "Ask before filing for Unseen University."),
    ] {
        w.apply(&Event::SettingSet {
            scope,
            role: None,
            key: "investigate".into(),
            value: crate::settings::Value::Text(text.into()),
            by: "person".into(),
        });
    }
    let task = w.launch_investigator(&watch()).expect("launch").brief.task;
    assert!(
        task.contains(
            "What the projects add:\nFor ankh:\nThe clock tower is the Guild's: file nothing for it.\n"
        ),
        "the project's value, under its name: {task}"
    );
    assert!(
        !task.contains("Unseen"),
        "the project's value is nearer than global: {task}"
    );
}

fn utc_writes_a_date_and_time() {
    assert_eq!(utc(0), "1970-01-01 00:00 UTC");
    assert_eq!(utc(1_795_784_700_000), "2026-11-27 13:05 UTC");
    assert_eq!(utc(951_825_600_000), "2000-02-29 12:00 UTC");
}

fn no_investigation_or_investigator_starts_while_the_daemon_is_held() {
    let mut w = short(None);
    w.apply(&Event::Held);
    assert_eq!(w.investigation_events(0, true), [], "none starts");
    assert!(tick(&mut w, 0).is_empty());

    w.apply(&Event::Resumed);
    let launch = next(&mut w, 0);
    w.apply(&Event::Held);
    assert!(!w.waiting_on(&w.agents[&launch.agent]));
    investigated(&mut w);
    assert!(
        matches!(
            w.investigation_events(1, true).as_slice(),
            [Event::InvestigationEnded { filed: 0, .. }]
        ),
        "it ends"
    );

    let mut w = short(None);
    for event in w.investigation_events(0, true) {
        w.apply(&event);
    }
    w.apply(&Event::Held);
    let investigate = Effect::Investigate { group: watch() };
    assert!(!w.missing().start.contains(&investigate));
    w.apply(&Event::Resumed);
    assert!(w.missing().start.contains(&investigate));
}
