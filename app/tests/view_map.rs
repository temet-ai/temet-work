//! The daemon's view mapped onto the Project page, from the core's checked-in view fixtures (the
//! current one, the one from before decisions had costs, and the one from before the plan and
//! reviews had states), and the page with no daemon. No window and no socket.

use std::path::Path;

use temet_work_app::components::Intent;
use temet_work_app::components::labels::stage_square::SquareLook;
use temet_work_app::components::labels::stage_tag::Stage;
use temet_work_app::components::labels::status_tag::Status;
use temet_work_app::components::lists::run_row::RunLine;
use temet_work_app::components::lists::stage_row::RowEnd;
use temet_work_app::components::nav::agent_row::{ContextFill, Minute, Used};
use temet_work_app::composites::daemon::problem_list::{Scope, Target};
use temet_work_app::composites::decisions::decision_row::UndoCost;
use temet_work_app::composites::issues::issue_actions::IssueActionsAgent;
use temet_work_app::composites::issues::issue_pane::IssueDecision;
use temet_work_app::composites::navigation::group_list::GroupListAgent;
use temet_work_app::composites::navigation::side_nav::{SideNavPlace, move_project};
use temet_work_app::daemon::{Problem, Recovery};
use temet_work_app::list_state::IssueStatus;
use temet_work_app::pages::project::{FactValue, Grouping, Project, ProjectView};
use temet_work_app::sample;
use temet_work_app::theme::values::Rgba;
use temet_work_app::view_map::{self, ago, due, notice, project_view, show, show_with};
use temet_work_view::View;
use temet_work_view::follow::{Followed, Following, Snapshot};
use temet_work_view::ids::{IssueId, ProjectId};

const CURRENT: &str = include_str!("../../crates/view/tests/fixtures/view.json");
const BEFORE_COSTS: &str = include_str!("../../crates/view/tests/fixtures/view-156.json");
const BEFORE_STATES: &str = include_str!("../../crates/view/tests/fixtures/view-before-161.json");

/// Five minutes after the fixtures' latest change.
const NOW: u64 = 1_795_001_200_000;

fn parse(text: &str) -> View {
    serde_json::from_str(text).expect("the fixture parses")
}

fn watch(view: &View) -> ProjectView {
    project_view(view, Some(&ProjectId::new("watch")), NOW).expect("a project")
}

#[test]
fn the_first_project_is_shown_unless_another_is_named() {
    let view = parse(CURRENT);
    let first = project_view(&view, None, NOW).expect("a project");
    assert_eq!(first.project.as_ref(), "unseen");
    let missing = project_view(&view, Some(&ProjectId::new("nowhere")), NOW).expect("a project");
    assert_eq!(missing.project.as_ref(), "unseen");
    assert_eq!(watch(&view).project.as_ref(), "watch");
}

#[test]
fn a_project_in_no_area_is_listed_at_the_top_level_with_its_open_decisions() {
    let page = watch(&parse(CURRENT));
    let areas: Vec<_> = page
        .areas
        .iter()
        .map(|a| {
            (
                a.name.to_string(),
                a.projects
                    .iter()
                    .map(|p| (p.name.to_string(), p.waiting))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        areas,
        [("Ankh-Morpork".to_string(), vec![("watch".to_string(), 0)])],
        "watch is on screen: its issues count their decisions, not a badge"
    );
    let loose: Vec<_> = page
        .projects
        .iter()
        .map(|p| (p.name.to_string(), p.icon, p.waiting))
        .collect();
    assert_eq!(
        loose,
        [("unseen".to_string(), None, 0)],
        "unseen is in no area: at the top level, not under a No area row"
    );
    let unseen = project_view(&parse(CURRENT), None, NOW).expect("a project");
    assert_eq!(unseen.areas[0].projects[0].waiting, 1);
    assert_eq!(unseen.projects[0].waiting, 0, "unseen is on screen");
}

#[test]
fn the_title_and_facts_come_from_the_project() {
    let view = parse(CURRENT);
    let page = watch(&view);
    assert_eq!(page.title.as_ref(), "watch");
    let facts: Vec<_> = page
        .facts
        .iter()
        .map(|f| (f.label.to_string(), f.value.to_string()))
        .collect();
    assert_eq!(
        facts,
        [
            (
                "Issues".into(),
                "tracker.example.com ankh-morpork/watch".into()
            ),
            ("Code".into(), "git.example.com/ankh-morpork/watch".into()),
            ("Done".into(), "2 issues".into()),
        ]
    );
    let unseen = project_view(&view, None, NOW).expect("a project");
    let labels: Vec<&str> = unseen.facts.iter().map(|f| f.label.as_ref()).collect();
    assert_eq!(labels, ["Done"], "no address, so no Issues or Code fact");
    let mut github = view.clone();
    github.projects[1].issues_url = Some("https://github.com/ankh-morpork/watch/issues".into());
    assert_eq!(
        watch(&github).facts[0].value.as_ref(),
        "GitHub ankh-morpork/watch"
    );
}

/// The shown project's row in the left column, with its groups.
fn nav_row(
    page: &ProjectView,
) -> &temet_work_app::composites::navigation::side_nav::SideNavProject {
    page.areas
        .iter()
        .flat_map(|a| &a.projects)
        .chain(&page.projects)
        .find(|p| p.id == page.project)
        .expect("the shown project is in the left column")
}

#[test]
fn a_projects_groups_list_their_running_agents_by_id_and_issue() {
    let page = watch(&parse(CURRENT));
    let groups = &nav_row(&page).groups;
    assert_eq!(groups.len(), 1);
    let group = &groups[0];
    assert_eq!(group.name.as_ref(), "Night Watch");
    assert_eq!(group.note.as_deref(), Some("The Clacks"));
    let agents: Vec<_> = group
        .agents
        .iter()
        .map(|a| {
            (
                a.name.to_string(),
                a.on.clone().map(|w| w.to_string()),
                a.detail.clone().map(|d| d.to_string()),
                a.status,
            )
        })
        .collect();
    assert_eq!(
        agents,
        [
            (
                "author-2".into(),
                Some("watch#3".into()),
                Some("working: winding the clock \u{b7} pseudopolis \u{b7} anthill".into()),
                Status::Running
            ),
            (
                "author-4".into(),
                Some("watch#5".into()),
                Some("error: usage limit reached \u{b7} pseudopolis \u{b7} anthill".into()),
                Status::Failed
            ),
            (
                "author-6".into(),
                Some("watch#12".into()),
                Some("working: checking the shutters \u{b7} pseudopolis \u{b7} anthill".into()),
                Status::Running
            ),
            (
                "refiner-1".into(),
                Some("watch#2".into()),
                Some("idle \u{b7} pseudopolis".into()),
                Status::Idle
            ),
            (
                "reviewer-3".into(),
                Some("watch#4".into()),
                Some("blocked: permission \u{b7} pseudopolis \u{b7} anthill".into()),
                Status::Blocked
            ),
        ],
        "the ended author-5 is not listed"
    );
    let mut view = parse(CURRENT);
    for agent in &mut view.agents {
        agent.state = temet_work_view::view::StateWord::Ended;
    }
    let page = watch(&view);
    let left: Vec<_> = nav_row(&page).groups[0]
        .agents
        .iter()
        .map(|a| (a.name.to_string(), a.stopped))
        .collect();
    assert!(left.iter().all(|(_, stopped)| *stopped), "{left:?}");
}

#[test]
fn the_stage_counts_have_every_stage_with_done_from_the_view() {
    let page = watch(&parse(CURRENT));
    let counts: Vec<_> = page.stages.iter().map(|(s, n)| (s.name(), *n)).collect();
    assert_eq!(
        counts,
        [
            ("new", 1),
            ("refining", 1),
            ("ready", 0),
            ("working", 1),
            ("in review", 1),
            ("fixing", 2),
            ("with arbiter", 0),
            ("merging", 0),
            ("done", 2),
        ],
        "all 9 stages in the daemon's order; unseen#1 is another project's"
    );
}

#[test]
fn milestones_with_open_issues_carry_their_counts_due_dates_and_issues() {
    let page = watch(&parse(CURRENT));
    let ms: Vec<_> = page
        .milestones
        .iter()
        .map(|m| {
            (
                m.name.to_string(),
                m.done,
                m.total,
                m.due.clone().map(|d| d.to_string()),
                m.issues.len(),
                m.taken,
            )
        })
        .collect();
    assert_eq!(
        ms,
        [
            (
                "The Clacks".to_string(),
                2,
                7,
                Some("12 Dec".to_string()),
                5,
                true
            ),
            ("No milestone".to_string(), 0, 1, None, 1, true),
        ],
        "Snuff has nothing open, so it is not listed; watch#5 names no milestone"
    );
    let clacks = &page.milestones[0];
    let first = &clacks.issues[0];
    assert_eq!(
        first.key.as_ref(),
        "watch#1",
        "the whole id, as commands take it"
    );
    assert_eq!(first.stage, Stage::New);
    assert_eq!(first.group, None);
    assert_eq!(first.milestone.as_deref(), Some("The Clacks"));
    assert!(first.agents.is_empty());
    assert_eq!(first.updated.as_ref(), "12 min ago");
    let ringing = clacks
        .issues
        .iter()
        .find(|i| i.key.as_ref() == "watch#4")
        .unwrap();
    assert_eq!(ringing.key.as_ref(), "watch#4");
    assert_eq!(ringing.stage, Stage::InReview);
    assert_eq!(ringing.group.as_deref(), Some("Night Watch"));
    assert_eq!(
        ringing
            .agents
            .iter()
            .map(|a| (a.label.as_ref(), a.status, a.stopped))
            .collect::<Vec<_>>(),
        [("reviewer-3", Status::Blocked, false)],
        "the row names the agent on it with its state, as its card does"
    );
    assert_eq!(ringing.updated.as_ref(), "9 min ago");
}

/// The fixture with The Clacks' watch#1 and watch#4 moved to Snuff, which Night Watch does not
/// take; watch#4 is held by Night Watch.
fn with_snuff() -> View {
    let mut view = parse(CURRENT);
    for issue in &mut view.issues {
        if issue.id == "watch#1" || issue.id == "watch#4" {
            issue.milestone = Some(temet_work_view::ids::MilestoneId::new("Snuff"));
        }
    }
    view
}

#[test]
fn a_milestone_no_group_takes_says_so_and_how_many_a_group_holds_out_of_scope() {
    let page = watch(&with_snuff());
    let notes: Vec<_> = page
        .milestones
        .iter()
        .map(|m| (m.name.to_string(), m.note.clone().map(|n| n.to_string())))
        .collect();
    assert_eq!(
        notes,
        [
            (
                "Snuff".to_string(),
                Some("no group takes it \u{b7} 1 held by Night Watch, out of scope".to_string())
            ),
            ("The Clacks".to_string(), None),
            ("No milestone".to_string(), None),
        ]
    );
    let mut view = with_snuff();
    for issue in &mut view.issues {
        if issue.id == "watch#4" {
            issue.group = None;
        }
    }
    assert_eq!(
        watch(&view).milestones[0].note.as_deref(),
        Some("no group takes it")
    );
}

#[test]
fn the_board_has_a_lane_per_milestone_closed_when_no_group_takes_it() {
    let mut view = with_snuff();
    let project = view
        .projects
        .iter_mut()
        .find(|p| p.id.0 == "watch")
        .unwrap();
    project.stages[2].color = Some("#286".into());
    let issue = view.issues.iter_mut().find(|i| i.id == "watch#12").unwrap();
    issue.stages[2].color = Some("#228866".into());
    let page = watch(&view);
    let columns = page.columns.as_ref().expect("flow columns");
    assert_eq!(
        columns.iter().map(|c| c.name.as_ref()).collect::<Vec<_>>(),
        ["plan", "plan-review", "implement", "review", "merge"]
    );
    let color = Some(Rgba(0x228866ff));
    assert_eq!(columns[2].color, color);
    let card = page
        .lanes
        .iter()
        .flat_map(|lane| &lane.issues)
        .find(|i| i.key.as_ref() == "watch#12")
        .unwrap();
    assert_eq!(card.column.as_ref(), "implement");
    assert_eq!(card.agents[0].flow_stage, Some(("implement".into(), color)));
    let new = page
        .lanes
        .iter()
        .flat_map(|lane| &lane.issues)
        .find(|i| i.key.as_ref() == "watch#1")
        .unwrap();
    assert_eq!(new.column.as_ref(), "plan");
    let detail = &page.details["watch#12"];
    let stages = temet_work_app::stages::card(&detail.card, None, None, NOW);
    let implement = &stages.stages[2].row;
    assert_eq!(implement.name.as_ref(), "implement");
    assert_eq!(implement.look, SquareLook::AtWork { idle: false });
    assert_eq!(implement.color, color);
    assert_eq!(
        implement.round,
        Some((2, "round 2 · sent back from review".into()))
    );
    assert_eq!(implement.runtime.as_deref(), Some("hex"));
    assert_eq!(implement.detail.as_deref(), Some("author-6 · anthill"));

    let mut history = temet_work_app::sample::stages_runs();
    let review = history
        .iter_mut()
        .find(|stage| matches!(stage.stage, temet_work_view::model::Stage::InReview { .. }))
        .unwrap();
    review.name = Some("review".into());
    let mut plan_review = review.clone();
    plan_review.name = Some("plan-review".into());
    plan_review.runs.truncate(1);
    history.push(plan_review);
    let stages = temet_work_app::stages::card(
        &detail.card,
        Some(&temet_work_app::stages::Read::Loop(history.clone())),
        None,
        NOW,
    );
    assert_eq!(stages.stages[1].runs.len(), 1, "plan review");
    assert_eq!(stages.stages[3].runs.len(), 2, "code review");
    assert_eq!(
        stages.stages[1].row.detail.as_deref(),
        Some("round 1 · REVISE from angua")
    );
    assert_eq!(
        stages.stages[2].row.detail.as_deref(),
        Some("run 2 · carrot · pseudopolis · 09:56–10:10")
    );
    assert_eq!(
        stages.stages[3].row.detail.as_deref(),
        Some("PASS from angua")
    );

    let implement = history
        .iter_mut()
        .find(|stage| matches!(stage.stage, temet_work_view::model::Stage::Fixing { .. }))
        .unwrap();
    let run = &mut implement.runs[0];
    run.agent = detail.card.stages[2].agent.clone();
    let now = temet_work_app::sample::NOW_MS;
    run.started_ms = now - 4 * 60_000;
    run.ended_ms = None;
    run.end = temet_work_view::runs::RunEnd::Running;
    let stages = temet_work_app::stages::card(
        &detail.card,
        Some(&temet_work_app::stages::Read::Loop(history)),
        None,
        now,
    );
    assert_eq!(
        stages.stages[2].row.detail.as_deref(),
        Some("author-6 · started 4 min ago")
    );

    for detail_loaded in [true, false] {
        if !detail_loaded {
            view.issues
                .iter_mut()
                .find(|i| i.id == "watch#12")
                .unwrap()
                .stages
                .clear();
        }
        let page = watch(&view);
        let issue = page
            .milestones
            .iter()
            .flat_map(|m| &m.issues)
            .find(|i| i.key.as_ref() == "watch#12")
            .unwrap();
        assert_eq!(issue.status, IssueStatus::Busy);
        assert_eq!(issue.squares[2].name.as_ref(), "implement");
        assert_eq!(issue.squares[2].color, color);
        assert_eq!(issue.squares[2].look, SquareLook::AtWork { idle: false });
    }

    let mut own = view.clone();
    let issue = own.issues.iter_mut().find(|i| i.id == "watch#12").unwrap();
    issue.column = Some("window".into());
    issue.status = temet_work_view::view::StatusWord::Waiting;
    own.agents.clear();
    let drawn = |view: &View| {
        let page = watch(view);
        let columns: Vec<_> = (page.columns.iter().flatten())
            .map(|c| (c.name.to_string(), c.in_flow))
            .collect();
        assert_eq!(columns.len(), 6, "a column for the stage only watch#12 has");
        assert_eq!(columns[5], ("window".to_string(), false));
        let cards = page.lanes.iter().flat_map(|l| &l.issues);
        assert_eq!(cards.clone().count(), 6, "every open issue has a card");
        assert!(
            cards
                .clone()
                .any(|c| c.key == "watch#12" && c.column == "window")
        );
        let mut rows = page.milestones.iter().flat_map(|m| &m.issues);
        let row = rows.find(|i| i.key == "watch#12").unwrap();
        (row.squares.clone(), row.failed.clone())
    };
    assert_eq!(drawn(&own), (vec![], None), "its stages are not known yet");
    let issue = own.issues.iter_mut().find(|i| i.id == "watch#12").unwrap();
    issue.stages = with_snuff()
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .unwrap()
        .stages
        .clone();
    issue.stages.truncate(3);
    issue.stages[2].stage = "window".into();
    issue.stages[2].look = temet_work_view::view::StageLook::Next;
    own.problems = [
        (
            "run command step 7 of watch#12",
            "cannot run window of watch#12: failed the shutter is stuck",
        ),
        (
            "run command step 8 of watch#1",
            "cannot run plan of watch#1: no lamp",
        ),
    ]
    .map(|(key, text)| (key.to_string(), text.to_string()))
    .into();
    let (squares, failed) = drawn(&own);
    let marks: Vec<_> = squares.iter().map(|q| (q.name.as_ref(), q.look)).collect();
    let needs = SquareLook::Needs { sent_back: false };
    assert_eq!(marks[2], ("window", needs), "{marks:?}");
    assert_eq!(
        failed.as_deref(),
        Some("window failed and will be tried again: the shutter is stuck")
    );
    let mut runs = temet_work_app::sample::stages_runs();
    let last = runs.iter_mut().find(|r| !r.runs.is_empty()).unwrap();
    last.name = Some("window".into());
    last.runs.truncate(1);
    last.runs[0].end = temet_work_view::runs::RunEnd::Running;
    let read = temet_work_app::stages::Read::Loop(vec![last.clone()]);
    let card = |view: &View| {
        let detail = &watch(view).details["watch#12"];
        temet_work_app::stages::card(&detail.card, Some(&read), None, NOW)
    };
    let window = card(&own).stages[2].clone();
    assert_eq!(window.row.look, needs);
    assert_eq!(
        window.row.end,
        RowEnd::Problem("failed, will be tried again".into())
    );
    assert_eq!(window.row.detail.as_deref(), Some("the shutter is stuck"));
    let said = RunLine::Point("the shutter is stuck".into());
    assert_eq!(
        window.runs[0].lines.last(),
        Some(&said),
        "with the stage open"
    );
    own.problems = [(
        "run stage window of watch#12".to_string(),
        "window run at 462416e6\nExit: 2\nwinding\nno oil left\n".to_string(),
    )]
    .into();
    let window = card(&own).stages[2].clone();
    assert_eq!(window.row.end, RowEnd::Problem("failed".into()));
    assert_eq!(window.row.detail.as_deref(), Some("exit 2, no oil left"));
    let lanes: Vec<_> = page
        .lanes
        .iter()
        .map(|l| {
            (
                l.title.to_string(),
                l.default_open,
                l.note.clone().map(|n| n.to_string()),
                l.issues
                    .iter()
                    .map(|i| i.key.to_string())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        lanes,
        [
            (
                "Snuff".to_string(),
                false,
                Some("no group takes it \u{b7} 1 held by Night Watch, out of scope".to_string()),
                vec!["watch#1".to_string(), "watch#4".to_string()]
            ),
            (
                "The Clacks".to_string(),
                true,
                None,
                vec![
                    "watch#12".to_string(),
                    "watch#2".to_string(),
                    "watch#3".to_string()
                ]
            ),
            (
                "No milestone".to_string(),
                true,
                None,
                vec!["watch#5".to_string()]
            ),
        ]
    );
}

#[test]
fn each_card_has_its_open_decisions_and_its_live_agents() {
    let page = watch(&parse(CURRENT));
    let cards: Vec<_> = page
        .lanes
        .iter()
        .flat_map(|l| &l.issues)
        .map(|c| {
            (
                c.key.to_string(),
                c.stage,
                c.decisions,
                c.agents
                    .iter()
                    .map(|a| (a.label.to_string(), a.status, a.stopped))
                    .collect::<Vec<_>>(),
                c.updated.clone().map(|u| u.to_string()),
            )
        })
        .collect();
    assert_eq!(
        cards,
        [
            (
                "watch#1".to_string(),
                Stage::New,
                0,
                vec![],
                Some("12 min ago".to_string())
            ),
            (
                "watch#12".to_string(),
                Stage::Fixing,
                0,
                vec![("author-6".to_string(), Status::Running, false)],
                Some("just now".to_string())
            ),
            (
                "watch#2".to_string(),
                Stage::Refining,
                0,
                vec![("refiner-1".to_string(), Status::Idle, true)],
                Some("11 min ago".to_string())
            ),
            (
                "watch#3".to_string(),
                Stage::Working,
                1,
                vec![("author-2".to_string(), Status::Running, false)],
                Some("10 min ago".to_string())
            ),
            (
                "watch#4".to_string(),
                Stage::InReview,
                1,
                vec![("reviewer-3".to_string(), Status::Blocked, false)],
                Some("9 min ago".to_string())
            ),
            (
                "watch#5".to_string(),
                Stage::Fixing,
                0,
                vec![("author-4".to_string(), Status::Failed, false)],
                Some("8 min ago".to_string())
            ),
        ],
        "a card counts every decision a person can still overturn, whatever its cost: watch#3's \
         one, low to undo; watch#4's decision 2 is overturned, so one of its two is open. It \
         names each live agent on its issue with the agent's state, so the board shows which \
         issues are being worked on, and refiner-1 as stopped, as the left column does"
    );
}

#[test]
fn only_open_decisions_high_to_undo_wait_on_a_person() {
    let view = parse(CURRENT);
    let ids: Vec<_> = view_map::waiting(&view)
        .iter()
        .map(|d| d.id.to_string())
        .collect();
    assert_eq!(
        ids,
        ["3"],
        "1 is low to undo, 2 is overturned and 4 is on an issue that is past its merge"
    );
    assert_eq!(nav_row(&watch(&view)).waiting, 0);
    let unseen = project_view(&view, None, NOW).expect("a project");
    let row = unseen
        .areas
        .iter()
        .flat_map(|a| &a.projects)
        .chain(&unseen.projects)
        .find(|p| p.id.as_ref() == "watch")
        .expect("watch is in the left column");
    assert_eq!(row.waiting, 1);

    use temet_work_view::attention::AttentionKind;
    let listed = |view: &View| {
        let page = watch(view);
        let rows = page.milestones.iter().flat_map(|m| &m.issues);
        let mut rows: Vec<_> = rows
            .filter(|i| i.status == IssueStatus::NeedsYou)
            .map(|i| i.key.to_string())
            .collect();
        let decided = page.all.decisions.iter();
        let mut home: Vec<_> = decided
            .filter_map(|d| d.decision.issue.as_ref().map(|i| i.to_string()))
            .chain(
                page.all
                    .attention
                    .iter()
                    .filter(|(_, a)| a.kind != AttentionKind::Next)
                    .map(|(_, a)| a.issue.clone()),
            )
            .filter(|i| i.starts_with("watch#"))
            .collect();
        home.sort();
        home.dedup();
        rows.sort();
        assert_eq!(
            rows, home,
            "the list's filter and All projects name the same"
        );
        rows
    };
    let mut view = view;
    let before = listed(&view);
    assert!(!before.contains(&"watch#1".to_string()), "{before:?}");
    let watch = view
        .projects
        .iter_mut()
        .find(|p| p.id.0 == "watch")
        .unwrap();
    let mut paused = watch.attention[0].clone();
    paused.kind = AttentionKind::Waits;
    paused.issue = "watch#1".into();
    watch.attention.push(paused);
    assert!(
        listed(&view).contains(&"watch#1".to_string()),
        "a new issue that is paused"
    );
}

#[test]
fn a_decision_with_no_cost_does_not_wait_on_a_person() {
    for text in [BEFORE_COSTS, BEFORE_STATES] {
        let view = parse(text);
        let ids: Vec<_> = view_map::waiting(&view)
            .iter()
            .map(|d| d.id.to_string())
            .collect();
        assert_eq!(
            ids,
            ["3"],
            "1 has no cost; 2 is overturned; 4 is on a closed issue"
        );
    }
}

#[test]
fn each_decision_in_the_pane_has_its_question_and_the_other_options_numbered_from_1() {
    let page = watch(&parse(CURRENT));
    let decisions = page.details["watch#4"]
        .decisions
        .as_ref()
        .expect("decisions");
    let ids: Vec<_> = decisions.iter().map(|d| d.id.to_string()).collect();
    assert_eq!(ids, ["3", "2"], "the costliest to undo first");
    let merge = &decisions[0].decision;
    assert_eq!(
        merge.question.as_deref(),
        Some("Does watch#4 merge after 3 review rounds?")
    );
    assert_eq!(merge.took.as_ref(), "merge");
    assert_eq!(merge.by.as_ref(), "arbiter-6");
    assert_eq!(merge.cost, Some(UndoCost::High));
    assert_eq!(merge.overturn_before.as_deref(), Some("merge"));
    let others: Vec<_> = merge
        .options
        .iter()
        .map(|o| (o.id.to_string(), o.label.to_string()))
        .collect();
    assert_eq!(others, [("2".to_string(), "fix first".to_string())]);
    assert_eq!(merge.overturned, None);

    let bells = &decisions[1].decision;
    assert_eq!(bells.took.as_ref(), "two", "option 2 of 3 was chosen");
    assert_eq!(bells.why.as_deref(), Some("it is easier to undo"));
    let others: Vec<_> = bells
        .options
        .iter()
        .map(|o| (o.id.to_string(), o.label.to_string()))
        .collect();
    assert_eq!(
        others,
        [
            ("1".to_string(), "one bell".to_string()),
            ("3".to_string(), "all of them".to_string())
        ],
        "numbered as the daemon counts them, the chosen one left out"
    );
    assert_eq!(bells.overturned.as_deref(), Some("Overturned"));
    assert_eq!(bells.overturned_to.as_deref(), Some("all of them"));
    assert_eq!(
        bells.overturn_reason.as_deref(),
        Some("the guild pays by the bell")
    );
}

#[test]
fn the_panes_facts_are_group_waits_for_pull_request_and_tracker() {
    let populated = temet_work_app::sample::pane_project_view();
    let detail = &populated.details["ankh-morpork/watch#12"];
    assert_eq!(detail.notes.len(), 1);
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.used[0].tokens, 24_300);
    assert_eq!(detail.plan.as_ref().unwrap().checks.len(), 2);
    assert!(!detail.decisions.as_ref().unwrap().is_empty());
    assert!(detail.pull.is_some());
    let page = project_view(&parse(CURRENT), None, NOW).expect("a project");
    let facts = |page: &ProjectView, key: &str| -> Vec<(String, FactValue)> {
        page.details[key]
            .facts
            .iter()
            .map(|f| (f.label.to_string(), f.value.clone()))
            .collect()
    };
    let text = |t: &str| FactValue::Text(t.to_string().into());
    assert_eq!(
        facts(&page, "unseen#1"),
        [
            ("Group".to_string(), text("Night Watch")),
            (
                "Waits for".to_string(),
                FactValue::Keys(vec!["watch#3".into()])
            ),
            (
                "Tracker".to_string(),
                FactValue::Link {
                    text: "unseen/university#1".into(),
                    url: None
                }
            ),
        ],
        "the milestone, agents and last change each have their own place on the screen"
    );
    let page = watch(&parse(CURRENT));
    assert_eq!(
        facts(&page, "watch#4"),
        [
            ("Group".to_string(), text("Night Watch")),
            (
                "Pull request".to_string(),
                FactValue::Pull {
                    number: 41,
                    checks: Some(false)
                }
            ),
            (
                "Tracker".to_string(),
                FactValue::Link {
                    text: "ankh-morpork/watch#4".into(),
                    url: Some("https://tracker.example.com/ankh-morpork/watch/issues/4".into())
                }
            ),
        ]
    );
    assert_eq!(
        page.details["watch#1"].facts[0].value,
        text("None yet"),
        "an issue no group has taken"
    );
}

#[test]
fn the_pane_offers_the_stage_that_failed_after_the_merge() {
    use temet_work_view::view::{StageLook, StageRowState, StatusWord, Wait, WaitKind};
    let mut world = parse(CURRENT);
    let id = "watch#12";
    let issue = world.issues.iter_mut().find(|i| i.id == id).unwrap();
    issue.stopped = None;
    issue.status = StatusWord::Waiting;
    issue.waits = vec![Wait {
        kind: WaitKind::StageFailed,
        words: "evidence failed after the merge; start it again once the cause is gone".into(),
    }];
    for row in &mut issue.stages {
        row.can_start = false;
    }
    let row = issue.stages.last_mut().unwrap();
    row.stage = "evidence".into();
    row.state = StageRowState::Errored;
    row.look = StageLook::NeedsPerson;
    row.can_start = true;
    row.start_refusal = None;
    assert_eq!(
        watch(&world).details[id].start,
        Some(("evidence".into(), None))
    );
}

#[test]
fn an_issues_checks_keep_their_states() {
    let page = watch(&parse(CURRENT));
    let plan = page.details["watch#5"].plan.as_ref().expect("a plan");
    let states: Vec<_> = plan.checks.iter().map(|c| c.status).collect();
    assert_eq!(
        states,
        [
            Some(Status::Passed),
            Some(Status::Running),
            Some(Status::Waiting),
            Some(Status::Failed)
        ]
    );
    assert_eq!(plan.checks[0].done_when.as_ref(), "the cobbles are clear");
    assert_eq!(
        plan.checks[0].proven_by.as_ref(),
        "walking the yard at dawn"
    );
    assert_eq!(plan.merge, None, "the view holds no merge rule");
    assert!(page.details["watch#2"].plan.is_none());
}

#[test]
fn a_check_with_no_state_draws_no_status() {
    let page = watch(&parse(BEFORE_STATES));
    let plan = page.details["watch#4"].plan.as_ref().expect("a plan");
    assert_eq!(plan.checks[0].status, None);
}

#[test]
fn an_issues_review_rounds_keep_their_points_and_replies() {
    use temet_work_view::model::PointState;
    use temet_work_view::view::VerdictWord;
    let page = watch(&parse(CURRENT));
    let detail = &page.details["watch#4"];
    assert_eq!(detail.round, 3);
    let rounds = &detail.card.reviews;
    assert_eq!(rounds.len(), 2);
    assert_eq!(rounds[0].round, 1);
    assert_eq!(
        rounds[0].reviewer.as_ref().map(|r| r.0.as_str()),
        Some("reviewer-3")
    );
    assert_eq!(rounds[0].verdict, VerdictWord::Block);
    let points: Vec<_> = rounds[0]
        .points
        .iter()
        .map(|p| {
            (
                p.text.clone(),
                p.reply.clone(),
                p.state == Some(PointState::Resolved),
            )
        })
        .collect();
    assert_eq!(
        points,
        [
            (
                "the bell is cracked".into(),
                Some("recast the bell".into()),
                true
            ),
            (
                "the rope is frayed".into(),
                Some("the rope stays: it was checked".into()),
                false
            ),
        ]
    );
    assert!(page.details["watch#1"].card.reviews.is_empty());
}

#[test]
fn an_older_review_with_bare_points_maps_with_open_points_and_an_approval() {
    use temet_work_view::view::VerdictWord;
    let page = watch(&parse(BEFORE_STATES));
    let rounds = &page.details["watch#4"].card.reviews;
    assert_eq!(
        rounds[0].points[0].reply.as_deref(),
        Some("recast the bell")
    );
    assert!(rounds[0].points.iter().all(|p| p.state.is_none()));
    assert_eq!(rounds[1].verdict, VerdictWord::Approve);
    assert!(rounds[1].points.is_empty());
}

#[test]
fn an_issues_pull_request_comes_from_the_view() {
    let page = watch(&parse(CURRENT));
    let detail = &page.details["watch#4"];
    let pull = detail.pull.as_ref().expect("a pull request");
    assert_eq!(pull.number, 41);
    assert_eq!(pull.merged, Some(false));
    assert_eq!(pull.ci, Some(Status::Failed));
    assert!(pull.branch.is_none() && pull.lines.is_none() && pull.files.is_none());
    assert!(page.details["watch#1"].decisions.is_none());
    assert!(page.details["watch#1"].pull.is_none());
}

#[test]
fn the_daemons_problems_are_listed() {
    let page = watch(&parse(CURRENT));
    let problems: Vec<_> = page
        .problems
        .iter()
        .map(|p| (p.name.to_string(), p.text.to_string()))
        .collect();
    assert_eq!(
        problems,
        [("tracker".to_string(), "the clacks are down".to_string())]
    );
}

#[test]
fn a_problem_belongs_to_what_its_key_names_in_the_daemons_own_forms() {
    use temet_work_app::problem_key::{Subject, subject};
    use temet_work_view::effect::Effect;
    use temet_work_view::files::File;
    use temet_work_view::ids::{AgentId, FolderId, GroupId};
    use temet_work_view::{flow, health, work_health};
    const WATCH: &str = "ankh-morpork/watch";
    const GUILD: &str = "ankh-morpork/guild";
    let mut world = sample::world();
    world.projects[2].code_url = Some("https://git.example.com/witches/broom".into());
    world.agents[0].issue = Some("ankh-morpork/guild#3".into());
    let author = world.agents[0].id.clone();
    world.agents[1].issue = None;
    let idle = world.agents[1].id.clone();
    let (flow, config, work) = (flow::FILE, File::Project.path(), work_health::KEY);
    let client = health::CLIENT_KEY;
    let issue = IssueId::new(WATCH, "12");
    let project = ProjectId::new(GUILD);
    let stranger = IssueId::new("zz-unknown/nope", "1");
    let on = |id: &str| Scope::Project(id.to_string().into());
    let (unplaced, machine) = (Scope::Unplaced, Scope::Machine);

    let mut cases: Vec<(String, Scope)> = [
        (
            Effect::Merge {
                issue: issue.clone(),
            },
            on(WATCH),
        ),
        (Effect::Merge { issue: stranger }, Scope::Unplaced),
        (
            Effect::Brief {
                agent: author.clone(),
                issue: issue.clone(),
            },
            on(WATCH),
        ),
        (
            Effect::Tell {
                agent: author.clone(),
                issue: issue.clone(),
                message: 3,
            },
            on(WATCH),
        ),
        (
            Effect::ReadIssueBranches {
                issue: issue.clone(),
                project: project.clone(),
            },
            on(WATCH),
        ),
        (
            Effect::PrepareReview {
                issue: issue.clone(),
                repo: project.clone(),
                sequence: 1,
            },
            on(WATCH),
        ),
        (
            Effect::Prepare {
                issue: issue.clone(),
                folder: FolderId::new(GUILD),
            },
            on(WATCH),
        ),
        (
            Effect::BlockedBy {
                issue,
                on: IssueId::new(GUILD, "3"),
            },
            on(WATCH),
        ),
        (
            Effect::RunAfterMerge {
                project: project.clone(),
            },
            on(GUILD),
        ),
        (
            Effect::Tidy {
                project: Some(project),
                dry_run: true,
            },
            on(GUILD),
        ),
        (
            Effect::Tidy {
                project: None,
                dry_run: false,
            },
            Scope::Machine,
        ),
        (
            Effect::StopAgent {
                agent: author.clone(),
            },
            on(GUILD),
        ),
        (
            Effect::StopAgent {
                agent: idle.clone(),
            },
            Scope::Unplaced,
        ),
        (
            Effect::StopAgent {
                agent: AgentId::new("author-404"),
            },
            Scope::Unplaced,
        ),
        (
            Effect::Investigate {
                group: GroupId::new(WATCH),
            },
            Scope::Unplaced,
        ),
        (
            Effect::ReleaseFolder {
                folder: FolderId::new(WATCH),
            },
            Scope::Unplaced,
        ),
    ]
    .map(|(effect, scope)| (effect.describe(), scope))
    .into();
    for (scope, keys) in [
        (
            on(WATCH),
            vec![
                format!("summary {WATCH}#12"),
                format!("summary {WATCH}#nowhere#5"),
                format!("start a reviewer on {WATCH}#12"),
                format!("gave up: {WATCH}#12: 3 authors ended before it moved on"),
                format!("launch {WATCH}#12 reviewer (code/first)"),
                format!("after merge of {WATCH} (2)"),
                format!("{WATCH}'s {config} at 5eed, a key no longer read"),
                format!("schedules of {WATCH}, nightly, waiting"),
                format!("schedules of {WATCH}'s {flow} at 5eed, entry 1"),
                format!("session {WATCH}#12 {flow} stage sweep runtime hex"),
                format!("{work}{WATCH}#12 worktree ankh guild-2"),
                format!("health: record writes view/{GUILD} of lamps of {WATCH}"),
                format!("health: lease lapsed drive/mac of {WATCH}"),
            ],
        ),
        (
            on(GUILD),
            vec![
                format!("errored: {author}"),
                format!("file \"Lamps in {WATCH}, as \"{WATCH}#1\" in spring\" in {GUILD}"),
                format!("run schedule nightly for {GUILD}"),
                format!("{work}{GUILD} review_rounds"),
                format!("session {GUILD} {flow} stage sweep"),
                format!("{client}{GUILD} lamps in {WATCH}"),
            ],
        ),
        (on("ankh-morpork"), vec!["summary ankh-morpork#4".into()]),
        (
            on("lancre/coven"),
            vec!["unheld pull git.example.com witches/broom#7".into()],
        ),
        (
            unplaced,
            vec![
                format!("unheld pull git.example.com {WATCH}-old#7"),
                format!("errored: {idle}"),
                "blocked: investigator-9".into(),
                format!("{work}zz-unknown/nope rounds"),
                format!("{work}zz-unknown/nope#4 reviews code"),
                "health: lease takes drive/mac of zz-unknown/nope".into(),
                "schedules of zz-unknown/nope, nightly, waiting".into(),
                format!("zz-unknown/nope's {flow} at 5eed"),
                format!("{client}zz-unknown/nope lamps in {WATCH}"),
                "file \"Lamps\" in zz-unknown/nope".to_string(),
                format!("launch {WATCH} analyst"),
                "unheld worktree lamps-2 on ankh".into(),
                format!("remove the worktree /src/{WATCH}"),
                format!("analyst of {WATCH} not started"),
            ],
        ),
        (
            machine,
            vec![
                format!("disk full in {WATCH}"),
                format!("disk on {WATCH}"),
                format!("failing account {author} on ankh"),
                format!("quota claude account {WATCH}"),
                format!("no lamp oil for {WATCH}#12"),
                format!("tell of {WATCH}#12"),
                format!("clacks of {author}"),
                "health: loop busy".into(),
                "health: change requests merge".into(),
                "tracker".into(),
                "runner: work".into(),
                "issue summaries".into(),
            ],
        ),
    ] {
        cases.extend(keys.into_iter().map(|key| (key, scope.clone())));
    }
    for (key, scope) in cases {
        assert_eq!(view_map::problem_scope(&world, &key), scope, "{key}");
    }
    let project = |id: &str| Some(Target::Project(id.to_string().into()));
    let issue = |of: &str, key: &str| {
        Some(Target::Issue {
            project: of.to_string().into(),
            id: format!("{of}#{key}").into(),
        })
    };
    for (key, target) in [
        (format!("summary {WATCH}#12"), issue(WATCH, "12")),
        (format!("summary {GUILD}#12"), issue(GUILD, "12")),
        (format!("errored: {author}"), issue(GUILD, "3")),
        (format!("{GUILD}'s {flow} at 5eed"), project(GUILD)),
        (
            "unheld pull git.example.com witches/broom#7".into(),
            project("lancre/coven"),
        ),
        (format!("errored: {idle}"), None),
        ("summary ankh-morpork#4".into(), None),
        ("summary zz-unknown/nope#12".into(), None),
        (format!("quota claude account {WATCH}"), None),
        (format!("unheld worktree /src/{WATCH}"), None),
        ("runner: work".into(), None),
    ] {
        assert_eq!(view_map::problem_target(&world, &key), target, "{key}");
    }
    world.projects[0].code_url = world.projects[2].code_url.clone();
    let shared = "unheld pull git.example.com witches/broom#7";
    assert_eq!(view_map::problem_scope(&world, shared), Scope::Unplaced);
    assert_eq!(
        subject("summary zz-unknown/nope#4"),
        Subject::Issue("zz-unknown/nope#4")
    );
}

#[test]
fn a_reading_says_the_same_with_other_numbers_and_a_failure_only_word_for_word() {
    use temet_work_app::problem_key::same_report;
    let disk = "disk on ankh";
    let work = "health: work ankh-morpork/watch#12 worktree ankh guild-2";
    for (key, was, now, same) in [
        (disk, "9.8 GB free", "12.1 GB free", true),
        (disk, "9 GB free", "9 GB free, read 6 minutes ago", true),
        (
            disk,
            "9 GB, read 9 minutes ago",
            "8 GB, read 10 minutes ago",
            true,
        ),
        (
            disk,
            "9 GB, below its disk_free_min; waiting: watch#3, watch#4",
            "8 GB, below its disk_free_min; waiting: guild#7 and 2 more, read 6 minutes ago",
            true,
        ),
        (
            disk,
            "9 GB, below its disk_free_min; waiting: watch#3",
            "8 GB, below its disk_free_min, read 6 minutes ago",
            true,
        ),
        (
            disk,
            "9 GB, below its disk_free_min; waiting: watch#3",
            "9 GB, below its disk_free_stop; waiting: watch#3",
            false,
        ),
        (
            work,
            "uses 99 bytes",
            "uses 100 bytes (last read 7 minutes ago)",
            true,
        ),
        (work, "uses 99 bytes", "size unavailable", false),
        ("tracker", "answered 502", "answered 502", true),
        ("tracker", "answered 502", "answered 404", false),
        ("tracker", "no oil", "no oil, read 6 minutes ago", false),
    ] {
        assert_eq!(same_report(key, was, now), same, "{key}: {was} / {now}");
    }
}

#[test]
fn a_machine_says_which_disk_limit_holds_it_and_which_issues_wait() {
    let mut view = parse(CURRENT);
    sample::status(&mut view, NOW, false);
    let [ankh, morpork] = &mut view.machines[..] else {
        panic!("two machines");
    };
    let rows = |m: &temet_work_view::view::MachineLine| {
        view_map::machine_disk(m)
            .into_iter()
            .map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
    };
    assert!(rows(ankh).is_empty());
    assert_eq!(
        rows(morpork),
        [
            "Below: disk_free_min, 50 GB",
            "Starts: issues with a worktree there",
            "Waiting: ankh-morpork/watch#15, ankh-morpork/watch#16",
        ]
    );
    morpork.disk_hold = Some(temet_work_view::disk::Hold::Everything);
    morpork.disk_waiting.clear();
    assert_eq!(
        rows(morpork),
        ["Below: disk_free_stop, 20 GB", "Starts: low_disk commands"]
    );
}

#[test]
fn a_project_with_no_milestones_maps_with_its_issues_under_none() {
    let mut view = parse(CURRENT);
    view.milestones.clear();
    for issue in &mut view.issues {
        issue.milestone = None;
    }
    let page = watch(&view);
    assert_eq!(page.milestones.len(), 1);
    assert_eq!(page.milestones[0].name.as_ref(), "No milestone");
    assert_eq!(page.milestones[0].issues.len(), 6);
    assert_eq!(page.lanes.len(), 1);

    view.issues.clear();
    view.decisions.clear();
    let empty = watch(&view);
    assert!(empty.milestones.is_empty());
    assert!(empty.lanes.is_empty());
    assert!(empty.details.is_empty());
}

#[test]
fn a_view_with_no_projects_maps_to_nothing() {
    let mut view = parse(CURRENT);
    view.projects.clear();
    assert!(project_view(&view, None, NOW).is_none());
}

#[test]
fn times_and_dates_read_as_the_window_writes_them() {
    let now = 10_000_000_000;
    assert_eq!(ago(now, now).as_ref(), "just now");
    assert_eq!(ago(now, now + 5_000).as_ref(), "just now");
    assert_eq!(ago(now, now - 60_000).as_ref(), "1 min ago");
    assert_eq!(ago(now, now - 3_600_000).as_ref(), "1 h ago");
    assert_eq!(ago(now, now - 2 * 86_400_000).as_ref(), "2 d ago");
    assert_eq!(due("2026-12-12").as_ref(), "12 Dec");
    assert_eq!(due("2027-01-05").as_ref(), "5 Jan");
    assert_eq!(due("next week").as_ref(), "next week");
}

/// Every issue of `view`, by its id, with the stage the page shows for it and the stage word the
/// view gives it.
fn stages_shown(view: &View) -> Vec<(String, Stage, String)> {
    let mut out = Vec::new();
    for project in &view.projects {
        let page = project_view(view, Some(&project.id), NOW).expect("a project");
        for issue in page.milestones.iter().flat_map(|m| &m.issues) {
            let id = issue.key.to_string();
            let word = view
                .issues
                .iter()
                .find(|i| i.id == id)
                .map(|i| serde_json::to_value(i.loop_word()).expect("a word"))
                .and_then(|w| w.as_str().map(str::to_string))
                .expect("the issue is in the view");
            out.push((id, issue.stage, word));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn each_issue_of_the_fixtures_shows_its_own_stage() {
    for (name, fixture) in [
        ("current", CURRENT),
        ("before costs", BEFORE_COSTS),
        ("before states", BEFORE_STATES),
    ] {
        let shown: Vec<_> = stages_shown(&parse(fixture))
            .into_iter()
            .map(|(id, stage, word)| (id, stage.name(), word))
            .collect();
        let mut expected = vec![
            ("unseen#1".to_string(), "ready", "ready".to_string()),
            ("watch#1".to_string(), "new", "new".to_string()),
            ("watch#2".to_string(), "refining", "refining".to_string()),
            ("watch#3".to_string(), "working", "working".to_string()),
            ("watch#4".to_string(), "in review", "in_review".to_string()),
            ("watch#5".to_string(), "fixing", "fixing".to_string()),
        ];
        if name == "current" {
            expected.insert(2, ("watch#12".into(), "fixing", "fixing".into()));
        }
        assert_eq!(shown, expected, "{name}");
    }
}

#[test]
fn each_stage_word_of_the_view_has_its_own_stage() {
    use temet_work_view::view::StageWord;
    let words = [
        ("new", "new"),
        ("refining", "refining"),
        ("ready", "ready"),
        ("working", "working"),
        ("in_review", "in review"),
        ("fixing", "fixing"),
        ("arbitration", "with arbiter"),
        ("merging", "merging"),
        ("done", "done"),
    ];
    let mut stages = Vec::new();
    for (word, name) in words {
        let parsed: StageWord =
            serde_json::from_value(serde_json::Value::String(word.into())).expect("a stage word");
        assert_ne!(parsed, StageWord::Unknown, "{word} is a word of the view");
        let stage = view_map::stage(parsed);
        assert_eq!(stage.name(), name, "{word}");
        stages.push(stage);
    }
    assert_eq!(
        stages,
        Stage::ALL,
        "every stage, once each, in the daemon's order"
    );
    assert_eq!(
        view_map::stage(StageWord::Unknown),
        Stage::New,
        "a word this build lacks reads as the first stage"
    );
}

#[test]
fn every_state_word_of_the_view_has_a_status() {
    use temet_work_view::view::StateWord;
    assert_eq!(view_map::agent_status(StateWord::Ended), None);
    assert_eq!(
        view_map::agent_status(StateWord::Unknown),
        Some(Status::Unknown)
    );
}

#[test]
fn with_no_daemon_the_page_is_blank_and_says_why_with_the_socket() {
    let path = Path::new("/run/user/1000/temet-work.sock");
    let mut page = Project::blank(None);
    show(&mut page, None, None, path, NOW);
    let waiting = page.notice().expect("a notice");
    assert_eq!(waiting.title.as_ref(), "Waiting for the daemon");
    assert!(page.is_blank());

    let problems = [
        Problem::NoSocket {
            path: path.to_path_buf(),
        },
        Problem::Refused {
            why: "not you".into(),
        },
        Problem::Unreadable { why: "eof".into() },
        Problem::NoAnswer {
            within: std::time::Duration::from_secs(5),
        },
    ];
    for problem in problems {
        show(&mut page, None, Some(&problem), path, NOW);
        assert!(page.is_blank(), "{problem}");
        assert!(page.view().milestones.is_empty() && page.view().areas.is_empty());
        let notice = page.notice().expect("a notice");
        assert_eq!(notice.intent, Intent::Danger);
        for (label, value) in [
            ("Socket", "/run/user/1000/temet-work.sock".to_string()),
            ("Problem", problem.to_string()),
        ] {
            let detail = (label.into(), value.into());
            assert!(notice.details.contains(&detail), "{problem}: {label}");
        }
    }
}

#[test]
fn a_stale_view_keeps_the_choices_and_only_a_missing_view_has_a_failure_notice() {
    let path = Path::new("/run/user/1000/temet-work.sock");
    let view = parse(CURRENT);
    let mut page = Project::blank(None);
    show(&mut page, Some(&view), None, path, NOW);
    assert!(!page.is_blank());
    assert!(page.notice().is_none());
    page.select(&"unseen#1".into());
    page.set_grouping(Grouping::Stage);

    let problem = Problem::NoAnswer {
        within: std::time::Duration::from_secs(5),
    };
    show(&mut page, Some(&view), Some(&problem), path, NOW);
    assert!(!page.is_blank());
    assert_eq!(page.view().project.as_ref(), "unseen");
    assert!(page.notice().is_none());
    assert!(notice(Some(&view), Some(&problem), path, &Recovery::default()).is_none());
    assert_eq!(
        notice(None, Some(&problem), path, &Recovery::default())
            .unwrap()
            .title
            .as_ref(),
        "The daemon does not answer"
    );
    assert_eq!(page.selected().map(|k| k.as_ref()), Some("unseen#1"));
    assert_eq!(page.grouping(), Grouping::Stage);

    let mut newer = view.clone();
    newer.issues.pop();
    show(&mut page, Some(&newer), None, path, NOW);
    assert!(page.notice().is_none());
    assert_eq!(page.selected().map(|k| k.as_ref()), Some("unseen#1"));
    assert_eq!(page.grouping(), Grouping::Stage);
}

#[test]
fn a_daemon_with_no_projects_shows_its_own_state_and_offers_to_add_one() {
    use temet_work_app::daemon::{Action, Limits};
    let mut empty = parse(CURRENT);
    empty.projects.clear();
    let held = View {
        held: true,
        held_since: Some(NOW - 5 * 60_000),
        ..empty.clone()
    };
    let path = Path::new("/x.sock");
    let partial = Recovery {
        limits: Limits {
            left_out: ["semaphore".to_string()].into(),
            ..Limits::default()
        },
        ..Recovery::default()
    };
    let whole = Recovery::default();
    let silent = Problem::NoAnswer {
        within: std::time::Duration::from_secs(60),
    };
    let newer = "The daemon is newer than this app";
    for (name, view, problem, recovery, answering, title, offered) in [
        ("running", Some(&empty), None, &whole, true, None, true),
        ("held", Some(&held), None, &whole, true, None, true),
        (
            "partial",
            Some(&held),
            None,
            &partial,
            true,
            Some(newer),
            true,
        ),
        (
            "lost",
            Some(&held),
            Some(&silent),
            &whole,
            false,
            Some("The daemon does not answer"),
            false,
        ),
        (
            "unreadable",
            Some(&empty),
            Some(&Problem::DaemonTooOld),
            &partial,
            false,
            Some("The daemon is too old for this app"),
            false,
        ),
        (
            "first connection",
            None,
            None,
            &whole,
            false,
            Some("Waiting for the daemon"),
            false,
        ),
    ] {
        let mut page = Project::blank(None);
        show(&mut page, Some(&parse(CURRENT)), None, path, NOW);
        show_with(&mut page, view, None, problem, path, NOW, recovery);
        assert!(page.is_blank(), "{name}");
        let daemon = &page.view().daemon;
        assert_eq!(daemon.answering, answering, "{name}");
        assert_eq!(
            daemon.held_for.as_deref(),
            view.filter(|v| v.held).map(|_| "5 min"),
            "{name}"
        );
        let failed = daemon.status.watch.failed_ms.is_some();
        assert_eq!(failed, view.is_some() && problem.is_some(), "{name}");
        let shown = page.notice().map(|n| n.title.as_ref());
        assert_eq!(shown, title, "{name}");
        let actions = page.no_projects().map(|n| n.actions[0].action.clone());
        assert_eq!(actions, offered.then_some(Action::AddProject), "{name}");
    }
    let mut page = Project::blank(None);
    show(&mut page, Some(&empty), None, path, NOW);
    show(&mut page, Some(&parse(CURRENT)), None, path, NOW);
    assert!(page.no_projects().is_none() && !page.is_blank(), "added");
}

#[test]
fn the_first_view_opens_its_first_issue_and_the_persons_choices_stay_through_refreshes() {
    use temet_work_app::pages::project::ViewMode;
    let path = Path::new("/run/user/1000/temet-work.sock");
    let view = parse(CURRENT);
    let mut page = Project::blank(None);
    show(&mut page, None, None, path, NOW);
    assert_eq!(page.selected(), None);
    show(&mut page, Some(&view), None, path, NOW);
    assert_eq!(
        page.selected().map(|k| k.as_ref()),
        Some("unseen#1"),
        "the first issue listed"
    );
    assert_eq!(page.mode(), ViewMode::List, "the window opens on List");

    page.set_mode(ViewMode::Board);
    page.close();
    for _ in 0..3 {
        show(&mut page, Some(&view), None, path, NOW);
    }
    assert_eq!(page.selected(), None, "a closed pane stays closed");
    assert_eq!(page.mode(), ViewMode::Board);
}

/// The current fixture with what a daemon that assigns sends: watch#4 in review with reviewers a
/// person may assign, its own assigned reviewer, an investigator, an unassigned reviewer still
/// being stopped, and an ended author.
fn with_assignments() -> View {
    let mut view: serde_json::Value = serde_json::from_str(CURRENT).expect("json");
    let agents = view["agents"].as_array_mut().expect("agents");
    let reviewer = agents
        .iter()
        .find(|a| a["id"] == "reviewer-3")
        .expect("reviewer-3")
        .clone();
    let agent = |id: &str, role: &str, issue: Option<&str>, started: u64| {
        let mut a = reviewer.clone();
        a["id"] = id.into();
        a["role"] = role.into();
        a["issue"] = issue.into();
        a["state"] = "working".into();
        a["started"] = started.into();
        a
    };
    for a in agents.iter_mut().filter(|a| a["id"] == "reviewer-3") {
        a["assigned"] = true.into();
    }
    agents.push(agent("reviewer-6", "reviewer", Some("watch#5"), 6));
    agents.push(agent("reviewer-7", "reviewer", None, 7));
    agents.push(agent("investigator-8", "investigator", Some("watch#4"), 8));
    let mut gone = agent("reviewer-9", "reviewer", Some("watch#4"), 9);
    gone["unassigned"] = true.into();
    agents.push(gone);
    let mut ended = agent("author-10", "author", Some("watch#4"), 10);
    ended["state"] = "ended".into();
    agents.push(ended);
    for issue in view["issues"].as_array_mut().expect("issues") {
        if issue["id"] == "watch#4" {
            issue["assignable"] = serde_json::json!(["reviewer-6", "reviewer-7"]);
        }
    }
    serde_json::from_value(view).expect("a view")
}

/// An issue's Assign or Unassign list as (agent, detail) pairs.
fn listed(agents: &[IssueActionsAgent]) -> Vec<(String, String)> {
    agents
        .iter()
        .map(|a| {
            assert_eq!(a.label, a.id, "the list names an agent by its id");
            (
                a.id.to_string(),
                a.detail
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            )
        })
        .collect()
}

#[test]
fn assign_lists_the_assignable_agents_with_the_issue_each_is_on() {
    let page = watch(&with_assignments());
    let detail = &page.details["watch#4"];
    assert_eq!(detail.id, IssueId::parse("watch#4"));
    assert_eq!(
        listed(&detail.assignable),
        [
            ("reviewer-6".to_string(), "watch#5".to_string()),
            ("reviewer-7".to_string(), "free".to_string()),
        ]
    );
}

#[test]
fn unassign_lists_the_agents_on_the_issue_but_not_one_taken_off_ended_or_an_investigator() {
    let page = watch(&with_assignments());
    assert_eq!(
        listed(&page.details["watch#4"].assigned),
        [(
            "reviewer-3".to_string(),
            "pseudopolis \u{b7} anthill".to_string()
        )]
    );
    assert!(page.details["watch#1"].assigned.is_empty());
}

#[test]
fn a_view_without_assignments_lists_no_agent_to_assign() {
    for text in [CURRENT, BEFORE_COSTS, BEFORE_STATES] {
        let page = watch(&parse(text));
        assert!(page.details.values().all(|d| d.assignable.is_empty()));
    }
    let page = watch(&parse(CURRENT));
    assert_eq!(
        listed(&page.details["watch#3"].assigned),
        [(
            "author-2".to_string(),
            "pseudopolis \u{b7} anthill".to_string()
        )]
    );
}

/// The agent `id` of the view.
fn agent_mut<'a>(view: &'a mut View, id: &str) -> &'a mut temet_work_view::view::Agent {
    view.agents
        .iter_mut()
        .find(|a| a.id.0 == id)
        .unwrap_or_else(|| panic!("{id} is in the fixture"))
}

/// The rows of the Agents view of watch at `now`, by agent id.
fn rows(view: &View, now: u64) -> Vec<GroupListAgent> {
    view_map::agent_groups(view, &ProjectId::new("watch"), now)
        .into_iter()
        .flat_map(|g| g.agents)
        .collect()
}

fn row<'a>(rows: &'a [GroupListAgent], id: &str) -> &'a GroupListAgent {
    rows.iter()
        .find(|a| a.id.as_ref() == id)
        .unwrap_or_else(|| panic!("{id} has a row"))
}

#[test]
fn an_agents_time_in_state_is_how_long_since_its_state_last_changed() {
    let mut view = parse(CURRENT);
    agent_mut(&mut view, "author-2").state_since_ms = None;
    let now = 1_795_001_260_000 + 14 * 60_000;
    let groups = view_map::nav_groups(&view, &ProjectId::new("watch"), now);
    let since = |id: &str| {
        groups
            .iter()
            .flat_map(|g| &g.agents)
            .find(|a| a.id.as_ref() == id)
            .unwrap_or_else(|| panic!("{id} is listed"))
            .since
            .clone()
    };
    assert_eq!(since("reviewer-3").as_deref(), Some("14m"));
    assert_eq!(since("author-2"), None, "no time, no since");
    assert_eq!(
        row(&rows(&view, now), "reviewer-3").since.as_deref(),
        Some("14m")
    );
    let at = |minutes: u64| view_map::in_state(minutes * 60_000 + 59_000, 0).to_string();
    assert_eq!(at(0), "0m");
    assert_eq!(at(59), "59m");
    assert_eq!(at(61), "1h");
    assert_eq!(at(25 * 60), "1d");
    assert_eq!(
        view_map::in_state(0, 60_000).as_ref(),
        "0m",
        "ahead of the clock"
    );
}

#[test]
fn between_views_each_series_moves_on_by_the_clock_and_ends_in_the_state_now() {
    use temet_work_view::view::StateWord;
    let mut view = parse(CURRENT);
    let as_of = view.as_of_ms.expect("the fixture has a time");
    let author = agent_mut(&mut view, "author-2");
    author.state = StateWord::Blocked;
    let then = author.recent.clone();
    assert_eq!(then.len(), 30);
    let moved = view_map::move_series(&then, StateWord::Blocked, Some(as_of), as_of + 3 * 60_000);
    assert_eq!(moved.len(), 30);
    assert_eq!(moved[..27], then[3..], "moved 3 places");
    assert_eq!(moved[27..], [Some(StateWord::Blocked); 3]);
    let drawn = row(&rows(&view, as_of + 3 * 60_000), "author-2")
        .series
        .clone();
    assert_eq!(drawn.len(), 30);
    assert_eq!(drawn[27..], [Some(Minute::Blocked); 3]);
    assert_eq!(drawn[26], Some(Minute::Working));
    let minute_start = as_of - as_of % 60_000;
    for now in [as_of - 60_000, as_of, minute_start + 59_999] {
        assert_eq!(
            view_map::move_series(&then, StateWord::Blocked, Some(as_of), now),
            then
        );
    }
    assert_eq!(
        view_map::move_series(&then, StateWord::Blocked, None, as_of + 600_000),
        then
    );
    assert!(
        view_map::move_series(&[], StateWord::Blocked, Some(as_of), as_of + 600_000).is_empty()
    );
    assert_eq!(
        view_map::move_series(&then, StateWord::Idle, Some(as_of), as_of + 40 * 60_000),
        vec![Some(StateWord::Idle); 30]
    );
}

#[test]
fn the_agents_view_has_a_row_per_live_agent_of_the_project_with_what_it_read() {
    let view = parse(CURRENT);
    let rows = rows(&view, NOW);
    let ids: Vec<&str> = rows.iter().map(|a| a.id.as_ref()).collect();
    assert_eq!(
        ids,
        [
            "author-2",
            "author-4",
            "author-6",
            "refiner-1",
            "reviewer-3"
        ],
        "author-5 has ended"
    );
    let mut crowded = view.clone();
    let gone = agent_mut(&mut crowded, "author-2").clone();
    crowded
        .agents
        .extend((20..26).map(|n| temet_work_view::view::Agent {
            id: temet_work_view::ids::AgentId::new(format!("author-{n}")),
            state: temet_work_view::view::StateWord::Ended,
            state_since_ms: Some(NOW + n),
            ..gone.clone()
        }));
    let group = &view_map::agent_groups(&crowded, &ProjectId::new("watch"), NOW)[0];
    let ended: Vec<_> = group
        .agents
        .iter()
        .filter(|a| a.ended)
        .map(|a| a.id.as_ref())
        .collect();
    let last = [
        "author-25",
        "author-24",
        "author-23",
        "author-22",
        "author-21",
    ];
    assert_eq!(ended, last, "the last to end, the latest first");
    assert_eq!(group.more.as_deref(), Some("1 more ended"));
    crowded.agents.iter_mut().for_each(|a| a.issue = None);
    let group = &view_map::agent_groups(&crowded, &ProjectId::new("watch"), NOW)[0];
    assert!(
        !group.agents.iter().any(|a| a.ended),
        "one on no issue is of no project"
    );
    let author = row(&rows, "author-2");
    assert_eq!(author.on.as_deref(), Some("watch#3"));
    assert_eq!(author.model.as_deref(), Some("anthill"));
    assert_eq!(author.status, Status::Running);
    assert_eq!(author.activity.as_deref(), Some("winding the clock"));
    assert_eq!(
        author.context,
        Some(ContextFill {
            tokens: 84_000,
            window: Some(200_000)
        })
    );
    assert_eq!(
        author.usage,
        Some(Used {
            tokens: 1_250_000,
            cost_cents: None
        })
    );
    assert_eq!(author.series.len(), 30);
    assert_eq!(author.series[12], None, "before it started");
    assert_eq!(author.series[13], Some(Minute::Idle));
    assert_eq!(author.series[29], Some(Minute::Working));
    let failed = row(&rows, "author-4");
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.activity.as_deref(), Some("usage limit reached"));
    assert_eq!(failed.usage.and_then(|u| u.cost_cents), Some(1234));
    let blocked = row(&rows, "reviewer-3");
    assert_eq!(blocked.status, Status::Blocked);
    assert_eq!(blocked.activity.as_deref(), Some("permission"));
    assert_eq!(
        blocked.context,
        Some(ContextFill {
            tokens: 20_500,
            window: None
        }),
        "a window not known"
    );
    let stopped = row(&rows, "refiner-1");
    assert!(stopped.stopped);
    assert_eq!(
        (stopped.activity.clone(), stopped.context, stopped.usage),
        (None, None, None),
        "no reading: empty cells"
    );
}

#[test]
fn two_live_agents_in_one_folder_share_it_and_an_ended_one_changes_neither() {
    let view = parse(CURRENT);
    let shared = |rows: &[GroupListAgent], id: &str| {
        row(rows, id)
            .shared
            .as_ref()
            .map(|s| (s.folder.to_string(), s.agents))
    };
    let all = rows(&view, NOW);
    let yard = Some(("yard-1".to_string(), 2));
    assert_eq!(shared(&all, "author-2"), yard);
    assert_eq!(shared(&all, "author-4"), yard);
    assert_eq!(shared(&all, "reviewer-3"), None, "no folder");
    assert_eq!(shared(&all, "refiner-1"), None, "no folder");
    let mut without = view.clone();
    without.agents.retain(|a| a.id.0 != "author-5");
    assert_eq!(rows(&without, NOW), all);
    let mut alone = view.clone();
    agent_mut(&mut alone, "author-4").state = temet_work_view::view::StateWord::Ended;
    assert_eq!(shared(&rows(&alone, NOW), "author-2"), None);
}

#[test]
fn an_older_view_maps_its_agents_with_empty_cells() {
    for text in [BEFORE_COSTS, BEFORE_STATES] {
        let view = parse(text);
        let rows = rows(&view, NOW);
        assert_eq!(rows.iter().filter(|a| !a.ended).count(), 4);
        for a in &rows {
            assert_eq!(
                (&a.since, &a.activity, a.context, a.usage, a.series.len()),
                (&None, &None, None, None, 0),
                "{}",
                a.id
            );
        }
    }
}

#[test]
fn creations_join_their_milestone_until_the_issue_arrives() {
    use temet_work_view::ids::MilestoneId;
    use temet_work_view::view::{WriteLine, WriteState};
    let mut v = parse(CURRENT);
    let row = |id: &str, state| WriteLine {
        id: id.into(),
        kind: "issue".into(),
        project: ProjectId::new("watch"),
        title: id.into(),
        milestone: Some(MilestoneId::new("The Clacks")),
        state,
    };
    v.writes = vec![
        row("oil", WriteState::Pending),
        row(
            "boots",
            WriteState::Failed {
                why: "denied".into(),
            },
        ),
        row("lamp", WriteState::Done { made: 81 }),
        row("already", WriteState::Done { made: 4 }),
    ];
    let mapped = watch(&v);
    assert_eq!(mapped.open_milestones, ["Snuff", "The Clacks"]);
    assert!(matches!(&mapped.writes[1].state,WriteState::Failed{why} if why=="denied"));
    let cards = view_map::with_creations(mapped.milestones, mapped.writes.iter());
    let clacks = cards.iter().find(|m| m.name == "The Clacks").unwrap();
    for key in ["write:oil", "write:boots", "watch#81"] {
        assert_eq!(
            clacks
                .issues
                .iter()
                .filter(|i| i.key.as_ref() == key)
                .count(),
            1,
            "{key}"
        );
    }
    assert_eq!(
        cards
            .iter()
            .flat_map(|m| &m.issues)
            .filter(|i| i.key == "watch#4")
            .count(),
        1
    );
    assert!(
        !cards
            .iter()
            .flat_map(|m| &m.issues)
            .any(|i| i.title == "already")
    );
}

/// The sample's world as a window that follows nothing holds it: the daemon's summary alone.
fn summarised(world: &View) -> View {
    let whole = temet_work_view::follow::Snapshot::of(world, 1);
    whole.heard_by(&Default::default()).view()
}

/// The decisions Needs you lists for `view`, each with its issue, and how many wait on guild: in
/// SideNav while another project is on screen, and on its card.
fn waits_of(view: &View) -> (Vec<(String, String)>, usize, usize) {
    let watch = ProjectId::new("ankh-morpork/watch");
    let page = project_view(view, Some(&watch), sample::NOW_MS).expect("a project");
    let row = |d: &IssueDecision| {
        let issue = d.decision.issue.as_ref().expect("its issue");
        (d.id.to_string(), issue.to_string())
    };
    let guild = "ankh-morpork/guild";
    let mut nav = page.areas.iter().flat_map(|a| &a.projects);
    let nav = nav.find(|p| p.id == guild).expect("in SideNav");
    let mut cards = page.all.cards.iter();
    let card = cards.find(|c| c.id == guild).expect("a card");
    let rows = page.all.decisions.iter().map(row).collect();
    (rows, nav.waiting, card.waiting)
}

#[test]
fn all_projects_counts_and_squares_come_from_the_summary() {
    let mut world = sample::world();
    world
        .issues
        .iter_mut()
        .find(|i| i.id == "ankh-morpork/watch#18")
        .expect("in the world")
        .stopped = Some(temet_work_view::ids::AgentId::new("author-12"));
    let mut hooks = world
        .decisions
        .iter()
        .find(|d| d.id == 4)
        .expect("in the world")
        .clone();
    hooks.id = 6;
    hooks.issue = "ankh-morpork/guild#6".into();
    world.decisions.push(hooks.clone());
    let mut closed = hooks.clone();
    closed.id = 7;
    closed.issue = "ankh-morpork/guild#99".into();
    let mut overturned = hooks.clone();
    overturned.id = 8;
    overturned.overturned_to = Some(2);
    world.decisions.extend([closed, overturned]);
    let view = summarised(&world);
    assert!(
        view.issues.iter().all(|i| i.id != "ankh-morpork/guild#6"),
        "the summary names only the issues at work"
    );
    let mut twice = world.clone();
    hooks.id = 9;
    twice.decisions.push(hooks);
    let whole = Snapshot::of(&twice, 1);
    let mut following = Following::default();
    following.follow(&Followed::Project(ProjectId::new("ankh-morpork/guild")));
    following.follow(&Followed::Issue(IssueId::new("ankh-morpork/guild", "6")));
    for (what, view) in [
        ("the summary alone", summarised(&twice)),
        (
            "with guild and its issue",
            whole.heard_by(&following).view(),
        ),
        ("the whole view", whole.view()),
    ] {
        let (rows, nav, card) = waits_of(&view);
        let rows: Vec<_> = rows.iter().map(|(d, i)| (d.as_str(), i.as_str())).collect();
        assert_eq!(
            rows,
            [
                ("4", "ankh-morpork/watch#14"),
                ("6", "ankh-morpork/guild#6"),
                ("9", "ankh-morpork/guild#6"),
            ],
            "{what}: each open one once, and none closed or overturned"
        );
        assert_eq!((nav, card), (2, 2), "{what}: the counts are of those rows");
    }
    let all = project_view(&view, None, sample::NOW_MS)
        .expect("a project")
        .all;
    let counts: Vec<_> = all
        .cards
        .iter()
        .map(|c| {
            (
                c.id.as_ref(),
                c.area.as_deref(),
                c.at_work,
                c.waiting,
                c.done,
            )
        })
        .collect();
    let area = Some("ankh-morpork");
    assert_eq!(
        counts,
        [
            ("ankh-morpork/guild", area, 2, 1, 23),
            ("ankh-morpork/watch", area, 4, 1, 57),
            ("lancre/coven", None, 1, 0, 12),
        ]
    );
    let lines: Vec<_> = all.cards[1]
        .milestones
        .iter()
        .map(|m| {
            let squares: Vec<_> = m
                .issues
                .iter()
                .map(|i| (i.tip(), i.stage.to_string(), i.look))
                .collect();
            (m.name.as_ref(), m.figures, squares)
        })
        .collect();
    let square = |tip: &str, stage: &str, look| (tip.to_string(), stage.to_string(), look);
    let needs = SquareLook::Needs { sent_back: false };
    let works = SquareLook::AtWork { idle: false };
    assert_eq!(
        lines,
        [
            (
                "Hogswatch",
                Some((4, 9)),
                vec![
                    square(
                        "#12 Ring the bell when a clacks message arrives",
                        "implement",
                        works
                    ),
                    square(
                        "#14 Read the night watch rota from the clacks",
                        "review",
                        needs
                    ),
                    square("#18 Replace the night watch boots", "plan", needs),
                ]
            ),
            (
                "The Clacks",
                Some((2, 5)),
                vec![square(
                    "#15 Light the lamps on Treacle Mine Road before dusk",
                    "plan",
                    needs
                )]
            ),
            (
                "No milestone",
                None,
                vec![square(
                    "#16 Feed the swamp dragons at the change of shift",
                    "implement",
                    works
                )]
            ),
        ],
        "the open milestones, #14 waiting on a decision, #15's agent blocked, #18 stopped"
    );
    assert_eq!(
        all.cards[0].milestones[0].issues[0].look,
        SquareLook::AtWork { idle: true }
    );
    assert_eq!(
        (
            all.line.work_words(),
            all.line.waiting_words(),
            all.line.agent_words()
        ),
        (
            "7 at work".into(),
            Some("2 decisions pending".into()),
            "8 agents on 2 machines".into()
        )
    );
    let mut line = all.line;
    for (waiting, words) in [(0, None), (1, Some("1 decision pending"))] {
        line.waiting = waiting;
        assert_eq!(line.waiting_words().as_deref(), words);
    }

    let page = project_view(&view, None, sample::NOW_MS).expect("a project");
    let (mut areas, mut loose) = (page.areas, page.projects);
    let to = SideNavPlace {
        area: Some("ankh-morpork".into()),
        before: Some("ankh-morpork/guild".into()),
    };
    move_project(&mut areas, &mut loose, &"lancre/coven".into(), &to);
    let moved = view_map::place_cards(&all.cards, &areas, &loose);
    assert_eq!(
        moved
            .iter()
            .map(|c| (c.id.as_ref(), c.area.as_deref(), c.colour.number()))
            .collect::<Vec<_>>(),
        [
            ("lancre/coven", area, 1),
            ("ankh-morpork/guild", area, 2),
            ("ankh-morpork/watch", area, 3),
        ],
        "a project dragged in SideNav takes its card with it"
    );
}

#[test]
fn the_agents_page_orders_by_machine_then_urgency() {
    let mut view = sample::world();
    view.machines.reverse();
    let ended = view
        .agents
        .iter()
        .find(|a| a.id.0 == "refiner-3")
        .expect("in the world")
        .clone();
    for n in 1..=6u64 {
        let mut more = ended.clone();
        more.id = temet_work_view::ids::AgentId::new(format!("ended-{n}"));
        more.state_since_ms = Some(sample::NOW_MS - n * 60_000);
        view.agents.insert(0, more);
    }
    let mut lost = ended.clone();
    lost.id = temet_work_view::ids::AgentId::new("author-1");
    lost.machine = temet_work_view::ids::MachineId::new("quirm");
    view.agents.push(lost);
    agent_mut(&mut view, "author-12").state = temet_work_view::view::StateWord::Errored;
    let machines = view_map::all_agents(&view, sample::NOW_MS);
    let listed: Vec<_> = machines
        .iter()
        .map(|m| {
            let agents: Vec<&str> = m.agents.iter().map(|a| a.id.as_ref()).collect();
            (
                m.name.as_ref(),
                m.note.as_deref(),
                agents,
                m.more.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                "morpork",
                Some("not reached since 12:49"),
                vec!["reviewer-7", "merger-2", "author-9"],
                None
            ),
            (
                "ankh",
                Some("reached"),
                vec![
                    "author-12",
                    "refiner-5",
                    "refiner-4",
                    "author-11",
                    "author-10",
                    "ended-1",
                    "ended-2",
                    "ended-3",
                    "ended-4",
                    "ended-5"
                ],
                Some("2 more ended")
            ),
            ("quirm", Some("no answer yet"), vec!["author-1"], None),
        ],
        "the view's machines in its order, each with the agents that need a person first"
    );
    let ankh = &machines[1].agents;
    assert!(ankh.iter().all(|a| a.machine.as_deref() == Some("ankh")));
    assert_eq!(
        ankh.iter().filter(|a| a.ended).count(),
        view_map::ENDED_LISTED
    );
}
