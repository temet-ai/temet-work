use super::*;
use crate::event::Event;
use crate::ids::{FolderId, MachineId};
use crate::model::Plan;
pub(crate) use temet_work_world::fixture::investigation::{
    ankh, ankh_issue, folder, group, project, sync, watch,
};

#[test]
fn scope_and_dependency_chains_determine_the_ready_queue() {
    issues_out_of_scope_by_project_or_area_leave_the_queue_and_count_again_back_in_scope();
    a_ready_issue_on_a_dependency_out_of_scope_directly_or_through_another_issue_leaves_the_queue();
    done_closed_or_dropped_dependencies_count_a_ready_issue_and_one_no_milestone_takes_is_refined_first();
    a_never_synced_dependency_keeps_its_ready_issues_and_chains_out_of_the_queue_and_is_named();
}

/// A world with no work folder, so ready issues stay ready, whose group watch
/// (queue_low 8, milestone First) refined issues 1 to `first + later`, after which
/// the last `later` of them were synced into Later.
fn refined(first: u64, later: u64) -> World {
    let mut w = World::replay(&[
        project("ankh", "city/ankh"),
        group(&["First"], Some(8), None),
    ])
    .0;
    for key in 1..=first + later {
        w.apply(&sync(&key.to_string(), Some("First")));
        w.apply(&Event::PlanWritten {
            issue: IssueId::new("ankh", key.to_string()),
            plan: Plan::default(),
        });
    }
    for key in first + 1..=first + later {
        w.apply(&sync(&key.to_string(), Some("Later")));
    }
    assert!(w.issues.values().all(|i| i.stage == Stage::Ready));
    w
}

fn queued(w: &World) -> usize {
    w.queue(&w.groups[&watch()])
}

fn issues_out_of_scope_by_project_or_area_leave_the_queue_and_count_again_back_in_scope() {
    out_of_scope_issues_leave_the_queue();
    out_of_scope_by_project_or_area_leaves_the_queue();
    issues_back_in_scope_count_again();
}

fn out_of_scope_issues_leave_the_queue() {
    let w = refined(2, 10);
    assert_eq!(queued(&w), 2, "not 12");
    assert_eq!(
        w.investigation_events(0, true),
        [Event::InvestigationStarted {
            group: watch(),
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        }]
    );
    let enough = refined(8, 10);
    assert_eq!(queued(&enough), 8);
    assert_eq!(enough.investigation_events(0, true), []);
}

fn out_of_scope_by_project_or_area_leaves_the_queue() {
    let takes = |projects: &[&str], areas: &[&str], milestones: &[&str]| Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: projects.iter().map(|p| ProjectId::new(*p)).collect(),
        areas: areas.iter().map(|a| ProjectId::new(*a)).collect(),
        milestones: milestones.iter().map(|m| MilestoneId::new(*m)).collect(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    };
    let mut w = World::replay(&[
        project("ankh", "city/ankh"),
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        takes(&["ankh"], &["guild"], &["First", "Second"]),
    ])
    .0;
    for (source, key) in [("ankh", "1"), ("guild", "2")] {
        let issue = IssueId::new(source, key);
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("issue {key}"),
            milestone: Some(MilestoneId::new("First")),
            depends_on: vec![],
            order: key.parse().unwrap_or(0),
            from_outside: false,
            closed: false,
        });
        w.apply(&Event::PlanWritten {
            issue,
            plan: Plan::default(),
        });
    }
    w.apply(&sync("3", Some("Second")));
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("refiner-3"),
        group: watch(),
        role: Role::Refiner,
        issue: Some(IssueId::new("ankh", "3")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    assert_eq!(queued(&w), 3);

    w.apply(&takes(&["ankh"], &["guild"], &["First"]));
    assert_eq!(
        w.issues[&IssueId::new("ankh", "3")].stage,
        Stage::Refining,
        "its refiner still runs"
    );
    assert_eq!(queued(&w), 2, "its milestone left the list");
    w.apply(&takes(&[], &["guild"], &["First"]));
    assert_eq!(queued(&w), 1, "its project left the list");
    w.apply(&takes(&[], &[], &["First"]));
    assert_eq!(queued(&w), 0, "its area left the list");
}

fn issues_back_in_scope_count_again() {
    let mut w = refined(2, 10);
    let mut wider = w.clone();
    for key in 3..=8 {
        w.apply(&sync(&key.to_string(), Some("First")));
    }
    assert_eq!(queued(&w), 8);
    let status = crate::text::text(&w, &Default::default());
    assert!(status.contains("; 8 in its queue, "), "{status}");
    assert_eq!(w.investigating(&watch()), None);
    assert_eq!(w.investigation_events(0, true), []);

    wider.apply(&group(&["First", "Later"], Some(8), None));
    assert_eq!(queued(&wider), 12);
}

fn sync_on(issue: &IssueId, milestone: Option<&str>, depends_on: &[&IssueId]) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: format!("issue {}", issue.key),
        milestone: milestone.map(MilestoneId::new),
        depends_on: depends_on.iter().map(|d| (*d).clone()).collect(),
        order: issue.key.parse().unwrap_or(0),
        from_outside: false,
        closed: false,
    }
}

/// Syncs an issue of ankh into First and has its refiner write the plan. No issue
/// may be refining already, since watch refines one at a time.
fn make_ready(w: &mut World, key: &str, depends_on: &[&IssueId]) {
    let issue = ankh_issue(key);
    w.apply(&sync_on(&issue, Some("First"), depends_on));
    w.apply(&Event::PlanWritten {
        issue: issue.clone(),
        plan: Plan::default(),
    });
    assert_eq!(w.issues[&issue].stage, Stage::Ready, "{issue}");
}

/// Project ankh with no work folder and its group watch (queue_low 8, milestone
/// First).
fn unstaffed() -> World {
    World::replay(&[
        project("ankh", "city/ankh"),
        group(&["First"], Some(8), None),
    ])
    .0
}

/// The day watch, which refines ankh's Later issues and nothing else: an issue
/// in Later is its own, so watch does not take one when its issues need it.
fn day_watch() -> Event {
    Event::GroupCreated {
        group: GroupId::new("guard"),
        name: "Day watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Later")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: Some(vec![crate::model::Step::Refine]),
        agents: Default::default(),
    }
}

/// [`unstaffed`] with the day watch beside watch.
fn unstaffed_beside_day_watch() -> World {
    let mut w = unstaffed();
    w.apply(&day_watch());
    w
}

/// Every wait of a ready issue that would not start once a work folder is free.
fn start_waits(w: &World) -> Vec<crate::placement::StartWait> {
    w.issues
        .values()
        .filter(|i| i.stage == Stage::Ready)
        .flat_map(|i| w.start_waits(&w.groups[i.group.as_ref().expect("taken")], i))
        .collect()
}

/// Each wait as the waiting issue and the dependency it names; an empty one
/// when the issue is out of scope itself.
fn waits(w: &World) -> Vec<(String, String)> {
    start_waits(w)
        .into_iter()
        .map(|s| {
            let on = match s.why {
                crate::placement::Why::On { on, .. } => on.to_string(),
                crate::placement::Why::OutOfScope(_) => String::new(),
            };
            (s.issue.to_string(), on)
        })
        .collect()
}

fn wait(issue: &str, on: &str) -> (String, String) {
    (issue.into(), on.into())
}

fn status(w: &World) -> String {
    crate::text::text(w, &Default::default())
}

fn a_ready_issue_on_a_dependency_out_of_scope_directly_or_through_another_issue_leaves_the_queue() {
    ready_issues_on_an_out_of_scope_dependency_leave_the_queue();
    a_dependency_no_group_covers_keeps_a_ready_issue_out_of_the_queue();
    a_dependency_on_a_repository_nothing_matches_keeps_a_ready_issue_out_of_the_queue();
    a_dependency_in_a_milestone_another_group_takes_keeps_it_out_too();
    an_out_of_scope_dependency_through_another_issue_leaves_the_queue();
}

fn ready_issues_on_an_out_of_scope_dependency_leave_the_queue() {
    let mut w = unstaffed_beside_day_watch();
    let later = ankh_issue("100");
    w.apply(&sync_on(&later, Some("Later"), &[]));
    for key in 1..=8 {
        make_ready(&mut w, &key.to_string(), &[&later]);
    }
    assert_eq!(queued(&w), 0);
    assert_eq!(
        w.investigation_events(0, true),
        [Event::InvestigationStarted {
            group: watch(),
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        }]
    );
    let status = status(&w);
    assert!(
        status.contains("; 0 in its queue, investigates below 8"),
        "{status}"
    );
    let lines: String = (1..=8)
        .map(|key| {
            format!(
                "  ankh#{key} waiting on ankh#100, out of scope \
                 (Later is not a milestone of watch)\n"
            )
        })
        .collect();
    assert!(
        status.contains(&format!("Waiting\n{lines}Agents\n")),
        "{status}"
    );
}

fn a_dependency_no_group_covers_keeps_a_ready_issue_out_of_the_queue() {
    let klatch = IssueId::new("klatch", "3");
    for (on, milestone) in [(&klatch, None), (&klatch, Some("First"))] {
        let mut w = unstaffed();
        w.apply(&project("klatch", "desert/klatch"));
        w.apply(&sync_on(on, milestone, &[]));
        make_ready(&mut w, "1", &[on]);
        assert_eq!(queued(&w), 0, "{on} {milestone:?}");
        let status = status(&w);
        assert!(
            status.contains(&format!(
                "  ankh#1 waiting on {on}, out of scope (no group covers it)\n"
            )),
            "{status}"
        );
    }
}

fn done_closed_or_dropped_dependencies_count_a_ready_issue_and_one_no_milestone_takes_is_refined_first()
 {
    a_dependency_no_groups_milestones_take_is_refined_first_then_waited_on();
    done_dependencies_keep_a_ready_issue_in_the_queue();
    closing_the_dependency_or_dropping_the_line_counts_the_issue_again();
}

fn a_dependency_no_groups_milestones_take_is_refined_first_then_waited_on() {
    let mut w = unstaffed();
    let (later, one) = (ankh_issue("100"), ankh_issue("1"));
    w.apply(&sync_on(&later, Some("Later"), &[]));
    assert_eq!(w.issues[&later].stage, Stage::New);
    assert!(
        status(&w).contains("  ankh#100 waits: no group refines ankh's Later issues\n"),
        "{}",
        status(&w)
    );

    w.apply(&sync_on(&one, Some("First"), &[&later]));
    assert_eq!(w.issues[&later].stage, Stage::Refining);
    assert_eq!(w.issues[&one].stage, Stage::New);
    for issue in [&later, &one] {
        w.apply(&Event::PlanWritten {
            issue: issue.clone(),
            plan: Plan::default(),
        });
    }
    assert_eq!(w.issues[&one].stage, Stage::Ready);
    assert_eq!(waits(&w), [wait("ankh#1", "ankh#100")]);
    let status_now = status(&w);
    assert!(
        status_now.contains("  ankh#1 waiting on ankh#100, not done (ready)\n"),
        "{status_now}"
    );
    assert!(!status_now.contains("ankh#100 waits:"), "{status_now}");
    assert_eq!(
        queued(&w),
        1,
        "ankh#100, ready to start once a folder is free"
    );

    w.apply(&Event::IssueSynced {
        labels: None,
        issue: one.clone(),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("First")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert!(w.out_of_scope(&w.issues[&later]));
}

fn a_dependency_on_a_repository_nothing_matches_keeps_a_ready_issue_out_of_the_queue() {
    let (short, long) = (ankh_issue("nowhere#5"), ankh_issue("desert/elsewhere#12"));
    let mut w = unstaffed();
    for key in 1..=8 {
        make_ready(&mut w, &key.to_string(), &[&short]);
    }
    make_ready(&mut w, "9", &[&long]);
    make_ready(&mut w, "10", &[&ankh_issue("9")]);
    assert_eq!(queued(&w), 0);
    assert_eq!(w.investigation_events(0, true).len(), 1);
    let status = status(&w);
    for line in [
        "  ankh#1 waiting on nowhere#5, out of scope (no group covers it)\n",
        "  ankh#8 waiting on nowhere#5, out of scope (no group covers it)\n",
        "  ankh#9 waiting on desert/elsewhere#12, out of scope (no group covers it)\n",
        "  ankh#10 waiting on desert/elsewhere#12 through ankh#9, out of scope \
         (no group covers it)\n",
    ] {
        assert!(status.contains(line), "{line}{status}");
    }

    w.apply(&sync_on(&ankh_issue("1"), Some("First"), &[]));
    assert_eq!(queued(&w), 1);
}

fn a_dependency_in_a_milestone_another_group_takes_keeps_it_out_too() {
    let mut w = unstaffed();
    let guard = GroupId::new("guard");
    w.apply(&Event::GroupCreated {
        group: guard.clone(),
        name: "Day watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Later")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    let later = ankh_issue("100");
    w.apply(&sync_on(&later, Some("Later"), &[]));
    assert_eq!(w.issues[&later].group.as_ref(), Some(&guard));
    make_ready(&mut w, "1", &[&later]);
    assert_eq!(queued(&w), 0);
    assert_eq!(w.queue(&w.groups[&guard]), 1, "guard is refining ankh#100");
    assert_eq!(waits(&w), [wait("ankh#1", "ankh#100")]);
}

fn done_dependencies_keep_a_ready_issue_in_the_queue() {
    let mut w = unstaffed_beside_day_watch();
    let (working, done, later) = (ankh_issue("7"), ankh_issue("50"), ankh_issue("100"));
    let unseen = ankh_issue("999");
    w.apply(&sync_on(&later, Some("Later"), &[]));
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: done.clone(),
        title: "issue 50".into(),
        milestone: Some(MilestoneId::new("Later")),
        depends_on: vec![],
        order: 50,
        from_outside: false,
        closed: true,
    });
    make_ready(&mut w, "7", &[]);
    w.apply(&folder("f1", "ankh"));
    make_ready(&mut w, "1", &[&working]);
    make_ready(&mut w, "2", &[&done]);
    make_ready(&mut w, "3", &[&unseen]);
    assert_eq!(w.issues[&working].stage, Stage::Working);
    assert_eq!(
        queued(&w),
        1,
        "2; 1 waits on 7, which is being worked on, and 3 on 999, never synced"
    );
    let waiting = [wait("ankh#1", "ankh#7"), wait("ankh#3", "ankh#999")];
    assert_eq!(waits(&w), waiting);

    w.apply(&sync_on(&ankh_issue("4"), Some("First"), &[&later]));
    w.apply(&sync_on(&ankh_issue("5"), Some("First"), &[&later]));
    assert_eq!(w.issues[&ankh_issue("4")].stage, Stage::Refining);
    assert_eq!(w.issues[&ankh_issue("5")].stage, Stage::New);
    assert_eq!(queued(&w), 3);
    assert_eq!(waits(&w), waiting);
    let status = status(&w);
    assert!(
        status.contains(
            "Waiting\n  \
             ankh#1 waiting on ankh#7, not done (working)\n  \
             ankh#3 waiting on ankh#999, never synced\n\
             Agents\n"
        ),
        "{status}"
    );

    w.apply(&Event::PlanWritten {
        issue: ankh_issue("4"),
        plan: Plan::default(),
    });
    assert_eq!(queued(&w), 2, "4 is ready and cannot start");
    assert_eq!(
        waits(&w),
        [
            wait("ankh#1", "ankh#7"),
            wait("ankh#3", "ankh#999"),
            wait("ankh#4", "ankh#100")
        ]
    );
}

fn closing_the_dependency_or_dropping_the_line_counts_the_issue_again() {
    let mut w = unstaffed_beside_day_watch();
    let later = ankh_issue("100");
    w.apply(&sync_on(&later, Some("Later"), &[]));
    make_ready(&mut w, "1", &[&later]);
    assert_eq!(queued(&w), 0);
    assert_eq!(waits(&w), [wait("ankh#1", "ankh#100")]);

    let mut moved = w.clone();
    moved.apply(&sync_on(&later, Some("First"), &[]));
    assert_eq!(queued(&moved), 1, "ankh#100, now refining");
    assert_eq!(waits(&moved), [wait("ankh#1", "ankh#100")]);
    assert!(
        status(&moved).contains("  ankh#1 waiting on ankh#100, not done (refining)\n"),
        "{}",
        status(&moved)
    );

    let mut closed = w.clone();
    closed.apply(&Event::IssueSynced {
        labels: None,
        issue: later.clone(),
        title: "issue 100".into(),
        milestone: Some(MilestoneId::new("Later")),
        depends_on: vec![],
        order: 100,
        from_outside: false,
        closed: true,
    });
    assert_eq!(queued(&closed), 1);

    let mut dropped = w;
    dropped.apply(&sync_on(&ankh_issue("1"), Some("First"), &[]));
    assert_eq!(queued(&dropped), 1);

    for w in [closed, dropped] {
        assert_eq!(waits(&w), []);
        assert_eq!(named(&status(&w)), BTreeSet::new(), "{}", status(&w));
    }
}

fn an_out_of_scope_dependency_through_another_issue_leaves_the_queue() {
    let mut w = unstaffed_beside_day_watch();
    let (near, far, later) = (ankh_issue("5"), ankh_issue("6"), ankh_issue("100"));
    w.apply(&sync_on(&later, Some("Later"), &[]));
    make_ready(&mut w, "5", &[&later]);
    make_ready(&mut w, "1", &[&near]);
    assert_eq!(queued(&w), 0);
    let chained = status(&w);
    assert!(
        chained.contains(
            "Waiting\n  \
             ankh#1 waiting on ankh#100 through ankh#5, out of scope \
             (Later is not a milestone of watch)\n  \
             ankh#5 waiting on ankh#100, out of scope (Later is not a milestone of watch)\n\
             Agents\n"
        ),
        "{chained}"
    );

    make_ready(&mut w, "6", &[&near]);
    make_ready(&mut w, "2", &[&far]);
    make_ready(&mut w, "3", &[&ankh_issue("2")]);
    w.apply(&sync_on(&near, Some("First"), &[&ankh_issue("1"), &later]));
    assert_eq!(queued(&w), 0);
    let longer = status(&w);
    assert!(
        longer.contains("  ankh#2 waiting on ankh#100 through ankh#6 and ankh#5, out of scope"),
        "{longer}"
    );
    assert!(
        longer.contains(
            "  ankh#3 waiting on ankh#100 through ankh#2, ankh#6 and ankh#5, out of scope"
        ),
        "{longer}"
    );

    w.apply(&sync_on(&near, Some("First"), &[&ankh_issue("1")]));
    assert_eq!(queued(&w), 0);
    assert_eq!(
        waits(&w),
        [
            wait("ankh#1", "ankh#5"),
            wait("ankh#2", "ankh#5"),
            wait("ankh#3", "ankh#5"),
            wait("ankh#5", "ankh#1"),
            wait("ankh#6", "ankh#5"),
        ]
    );
    let cycle = status(&w);
    assert!(
        cycle.contains("  ankh#3 waiting on ankh#5 through ankh#2 and ankh#6, not done (ready)\n"),
        "{cycle}"
    );
}

/// The issues being worked on.
fn working(w: &World) -> Vec<String> {
    w.issues
        .values()
        .filter(|i| i.stage == Stage::Working)
        .map(|i| i.id.to_string())
        .collect()
}

/// The issues the Waiting section of `status` names.
fn named(status: &str) -> BTreeSet<String> {
    status
        .split_once("\nWaiting\n")
        .and_then(|(_, rest)| rest.split_once("\nAgents\n").or(Some((rest, ""))))
        .map(|(section, _)| section)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.contains(" waits: ") && !l.contains(" wait: "))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

fn a_never_synced_dependency_keeps_its_ready_issues_and_chains_out_of_the_queue_and_is_named() {
    a_never_synced_dependency_keeps_a_ready_issue_out_of_the_queue();
    the_status_names_a_never_synced_dependency();
    a_chain_onto_a_never_synced_dependency_leaves_the_queue();
    eight_ready_issues_on_a_never_synced_dependency_start_an_investigator();
}

fn a_never_synced_dependency_keeps_a_ready_issue_out_of_the_queue() {
    let mut w = unstaffed();
    w.apply(&project("klatch", "desert/klatch"));
    let never = [
        IssueId::new("klatch", "5"),
        ankh_issue("999"),
        ankh_issue("129"),
        ankh_issue("nowhere#5"),
    ];
    for (n, on) in never.iter().enumerate() {
        make_ready(&mut w, &(n + 1).to_string(), &[on]);
    }
    assert_eq!(queued(&w), 0);
    assert_eq!(
        waits(&w),
        [
            wait("ankh#1", "klatch#5"),
            wait("ankh#2", "ankh#999"),
            wait("ankh#3", "ankh#129"),
            wait("ankh#4", "ankh#nowhere#5"),
        ]
    );
    w.apply(&folder("f1", "ankh"));
    assert_eq!(working(&w), Vec::<String>::new());
    assert_eq!(w.folders[&FolderId::new("f1")].holder, None);
    assert_eq!(queued(&w), 0);
}

fn the_status_names_a_never_synced_dependency() {
    let mut w = unstaffed();
    w.apply(&project("klatch", "desert/klatch"));
    make_ready(&mut w, "1", &[&IssueId::new("klatch", "5")]);
    make_ready(&mut w, "2", &[&ankh_issue("1")]);
    let status = crate::text::text(&w, &Default::default());
    for line in [
        "  ankh#1 waiting on klatch#5, never synced\n",
        "  ankh#2 waiting on klatch#5 through ankh#1, never synced\n",
    ] {
        assert!(status.contains(line), "{line}{status}");
    }
}

fn a_chain_onto_a_never_synced_dependency_leaves_the_queue() {
    let mut w = unstaffed();
    w.apply(&project("klatch", "desert/klatch"));
    make_ready(&mut w, "1", &[&IssueId::new("klatch", "5")]);
    make_ready(&mut w, "2", &[&ankh_issue("1")]);
    assert_eq!(queued(&w), 0);
    w.apply(&folder("f1", "ankh"));
    assert_eq!(working(&w), Vec::<String>::new());
    assert_eq!(
        waits(&w),
        [wait("ankh#1", "klatch#5"), wait("ankh#2", "klatch#5")]
    );
}

fn eight_ready_issues_on_a_never_synced_dependency_start_an_investigator() {
    let mut w = unstaffed();
    w.apply(&project("klatch", "desert/klatch"));
    let unsynced = IssueId::new("klatch", "5");
    for key in 1..=8 {
        make_ready(&mut w, &key.to_string(), &[&unsynced]);
    }
    assert_eq!(
        w.investigation_events(0, true),
        [Event::InvestigationStarted {
            group: watch(),
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        }]
    );
    let status = status(&w);
    assert!(
        status.contains("; 0 in its queue, investigates below 8"),
        "{status}"
    );
    let lines: String = (1..=8)
        .map(|key| format!("  ankh#{key} waiting on klatch#5, never synced\n"))
        .collect();
    assert!(
        status.contains(&format!("Waiting\n{lines}Agents\n")),
        "{status}"
    );
}

#[test]
fn a_ready_issue_starts_once_a_folder_is_free_or_says_why_it_waits() {
    a_ready_issue_on_an_open_dependency_in_scope_waits();
    a_ready_issue_out_of_scope_says_so_under_waiting();
    every_ready_issue_starts_once_a_folder_is_free_or_says_why();
}

fn a_ready_issue_on_an_open_dependency_in_scope_waits() {
    let mut w = unstaffed();
    make_ready(&mut w, "7", &[]);
    w.apply(&folder("f1", "ankh"));
    make_ready(&mut w, "6", &[]);
    let (seven, three, four) = (ankh_issue("7"), ankh_issue("3"), ankh_issue("4"));
    make_ready(&mut w, "1", &[&seven]);
    make_ready(&mut w, "2", &[&ankh_issue("1")]);
    make_ready(&mut w, "3", &[&four]);
    make_ready(&mut w, "4", &[&three]);
    make_ready(&mut w, "5", &[&ankh_issue("6")]);
    make_ready(&mut w, "10", &[&ankh_issue("10")]);
    make_ready(&mut w, "8", &[&ankh_issue("80")]);
    make_ready(&mut w, "9", &[&ankh_issue("90")]);
    w.apply(&sync_on(&ankh_issue("80"), Some("First"), &[]));
    w.apply(&sync_on(&ankh_issue("90"), Some("First"), &[]));
    assert_eq!(w.issues[&seven].stage, Stage::Working);
    assert_eq!(w.issues[&ankh_issue("80")].stage, Stage::Refining);
    assert_eq!(w.issues[&ankh_issue("90")].stage, Stage::New);
    assert_eq!(queued(&w), 3, "6, ready; 80, refining; 90, new");
    let status = status(&w);
    for line in [
        "  ankh#1 waiting on ankh#7, not done (working)\n",
        "  ankh#2 waiting on ankh#7 through ankh#1, not done (working)\n",
        "  ankh#3 waiting on ankh#4, not done (ready)\n",
        "  ankh#4 waiting on ankh#3, not done (ready)\n",
        "  ankh#5 waiting on ankh#6, not done (ready)\n",
        "  ankh#8 waiting on ankh#80, not done (refining)\n",
        "  ankh#9 waiting on ankh#90, not done (new)\n",
        "  ankh#10 waiting on ankh#10, not done (ready)\n",
    ] {
        assert!(status.contains(line), "{line}{status}");
    }
    assert_eq!(waits(&w).len(), 8, "{status}");
}

fn a_ready_issue_out_of_scope_says_so_under_waiting() {
    let mut w = unstaffed();
    make_ready(&mut w, "3", &[]);
    assert_eq!(queued(&w), 1);
    w.apply(&sync_on(&ankh_issue("3"), Some("Later"), &[]));
    assert_eq!(queued(&w), 0);
    let later = status(&w);
    assert!(
        later.contains("  ankh#3  implement, round 1, waiting to start, out of scope  issue 3"),
        "{later}"
    );
    assert!(
        later.contains(
            "Waiting\n  ankh#3 waiting, out of scope (Later is not a milestone of watch)\nAgents\n"
        ),
        "{later}"
    );

    w.apply(&sync_on(&ankh_issue("3"), None, &[]));
    let none = status(&w);
    assert!(
        none.contains("  ankh#3 waiting, out of scope (it has no milestone)\n"),
        "{none}"
    );
    w.apply(&project("klatch", "desert/klatch"));
    w.apply(&Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: Some(8),
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    let moved = status(&w);
    assert!(
        moved.contains("  ankh#3 waiting, out of scope (ankh is not a project of watch)\n"),
        "{moved}"
    );

    w.apply(&Event::GroupCreated {
        group: GroupId::new("guard"),
        name: "Day watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    assert_eq!(
        w.issues[&ankh_issue("3")].group,
        Some(GroupId::new("guard"))
    );
    assert!(!status(&w).contains("Waiting"), "{}", status(&w));
}

fn every_ready_issue_starts_once_a_folder_is_free_or_says_why() {
    let (mut w, _) = World::replay(&[
        project("ankh", "city/ankh"),
        project("lancre", "ramtops/lancre"),
        project("klatch", "desert/klatch"),
        folder("l1", "lancre"),
        Event::GroupCreated {
            group: watch(),
            name: "Night watch".into(),
            projects: vec![ankh(), ProjectId::new("lancre")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("First")],
            refining_at_once: 1,
            model: None,
            queue_low: Some(8),
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        day_watch(),
    ]);
    let lancre = IssueId::new("lancre", "71");
    w.apply(&sync_on(&lancre, Some("First"), &[]));
    w.apply(&Event::PlanWritten {
        issue: lancre.clone(),
        plan: Plan::default(),
    });
    assert_eq!(w.issues[&lancre].stage, Stage::Working);
    w.apply(&sync_on(&ankh_issue("100"), Some("Later"), &[]));
    w.apply(&sync_on(&IssueId::new("klatch", "3"), None, &[]));
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: ankh_issue("50"),
        title: "issue 50".into(),
        milestone: Some(MilestoneId::new("First")),
        depends_on: vec![],
        order: 50,
        from_outside: false,
        closed: true,
    });
    let shapes: [(&str, Option<IssueId>); 11] = [
        ("1", None),
        ("2", Some(ankh_issue("50"))),
        ("3", Some(ankh_issue("73"))),
        ("4", Some(ankh_issue("72"))),
        ("5", Some(ankh_issue("1"))),
        ("6", Some(lancre.clone())),
        ("7", Some(IssueId::new("klatch", "3"))),
        ("8", Some(ankh_issue("100"))),
        ("9", Some(ankh_issue("nowhere#5"))),
        ("10", Some(IssueId::new("klatch", "5"))),
        ("11", Some(ankh_issue("999"))),
    ];
    for (key, on) in &shapes {
        make_ready(&mut w, key, &on.iter().collect::<Vec<_>>());
    }
    for (key, _) in &shapes {
        make_ready(&mut w, &format!("2{key}"), &[&ankh_issue(key)]);
    }
    make_ready(&mut w, "40", &[&ankh_issue("41")]);
    make_ready(&mut w, "41", &[&ankh_issue("40")]);
    make_ready(&mut w, "42", &[]);
    w.apply(&sync_on(&ankh_issue("42"), Some("Later"), &[]));
    make_ready(&mut w, "43", &[&ankh_issue("42")]);
    make_ready(&mut w, "44", &[]);
    w.apply(&sync_on(&ankh_issue("44"), Some("Someday"), &[]));
    w.apply(&sync_on(&ankh_issue("72"), Some("First"), &[]));
    w.apply(&sync_on(&ankh_issue("73"), Some("First"), &[]));
    assert_eq!(w.issues[&ankh_issue("72")].stage, Stage::Refining);
    assert_eq!(w.issues[&ankh_issue("73")].stage, Stage::New);

    let ready: BTreeSet<String> = w
        .issues
        .values()
        .filter(|i| i.stage == Stage::Ready)
        .map(|i| i.id.to_string())
        .collect();
    assert_eq!(ready.len(), 2 * shapes.len() + 5);
    assert!(
        status(&w)
            .contains("  ankh#44 waiting, out of scope (Someday is not a milestone of watch)\n"),
        "{}",
        status(&w)
    );
    assert!(!w.folders.values().any(|f| f.project == ankh()));
    let shown = status(&w);
    let mut before = named(&shown);
    before.extend(
        shown
            .lines()
            .filter(|l| l.contains(" waits: no group authors "))
            .filter_map(|l| l.split_whitespace().next())
            .map(str::to_string),
    );
    let counted = queued(&w);

    for n in 0..ready.len() {
        w.apply(&folder(&format!("f{n}"), "ankh"));
    }
    let still: BTreeSet<String> = w
        .issues
        .values()
        .filter(|i| i.stage == Stage::Ready)
        .map(|i| i.id.to_string())
        .collect();
    let started: BTreeSet<String> = ready.difference(&still).cloned().collect();
    assert_eq!(
        started,
        BTreeSet::from(["ankh#1".to_string(), "ankh#2".to_string()]),
        "the one with no dependency and the one whose dependency is done"
    );
    assert_eq!(before, still, "{}", status(&w));
    assert_eq!(
        counted,
        started.len() + 2,
        "and ankh#72, refining, and ankh#73, new"
    );
}
