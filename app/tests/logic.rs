//! The app's logic, without a window: the sample in the shape of the radar page's data, the
//! page's choices, the issue table's columns, a milestone's subtitle, the pane's count line, and
//! the icons and faces the parts need, and the `refine` a RefineDialog's Save sends.

use std::collections::HashSet;

use gpui::{SharedString, px};
use temet_work_app::assets::FILES;
use temet_work_app::components::labels::icon::{IconName, IconSize};
use temet_work_app::components::labels::stage_tag::{Stage, StageTag};
use temet_work_app::components::labels::status_tag::Status;
use temet_work_app::components::nav::agent_row::{
    self, Minute, Room as AgentRoom, dollars, gauge, series_words, tokens,
};

use temet_work_app::components::surfaces::pane_close::closes;
use temet_work_app::composites::decisions::decision_row::{Decision, UndoCost};
use temet_work_app::composites::issues::issue_pane::one_deadline;
use temet_work_app::composites::issues::issue_table::{
    Columns, GroupBy, Room, colgroup, count, grouped, optional_columns, room,
};
use temet_work_app::composites::issues::refine_dialog::RefineCheck;
use temet_work_app::composites::milestones::milestone_panel::{progress, subtitle};
use temet_work_app::pages::project::{
    Grouping, Project, ViewMode, all_issues_summary, refine_command,
};
use temet_work_app::runs::{self, QueueIssue};
use temet_work_app::sample;
use temet_work_app::theme;
use temet_work_app::theme::size::{AgentColumns, IssueColumns};
use temet_work_view::Command;
use temet_work_view::ids::IssueId;
use temet_work_view::milestone_run::{Action, RunState};
use temet_work_view::model::Check;
use temet_work_view::view::StageWord;

fn columns() -> IssueColumns {
    IssueColumns {
        key: px(96.),
        stage: px(120.),
        milestone: px(88.),
        agent: px(124.),
        updated: px(88.),
        title_min: px(272.),
        title_narrow: px(180.),
    }
}

#[test]
fn a_problems_count_and_next_try_are_in_words() {
    use temet_work_app::composites::daemon::problem_list::plainly;
    let said = plainly("no answer; failed 29 time(s), next attempt at 1797773668441 ms; twice");
    assert!(
        said.starts_with("no answer; failed 29 times, next try at "),
        "{said}"
    );
    assert!(said.ends_with("Dec; twice"), "{said}");
    assert_eq!(
        plainly("failed 1 time(s), next attempt at noon"),
        "failed once, next attempt at noon"
    );
}

#[test]
fn the_sample_has_the_shape_of_the_radar_pages_data() {
    let view = sample::project_view();
    let issues: Vec<_> = view.milestones.iter().flat_map(|m| &m.issues).collect();
    assert_eq!(issues.len(), 53, "open issues");
    let backlog = view
        .milestones
        .iter()
        .find(|m| m.name.as_ref() == "Backlog")
        .expect("Backlog");
    assert_eq!(backlog.issues.len(), 43);
    assert!(!backlog.taken, "no group takes Backlog");
    assert_eq!(
        backlog.note.as_deref(),
        Some("no group takes it \u{b7} 18 held by grand-trunk, out of scope")
    );
    let names: Vec<&str> = view.milestones.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(names, ["0.4", "0.5", "Backlog"], "0.3 has nothing open");
    assert_eq!(view.stages.last(), Some(&(Stage::Done, 91)));
    assert_eq!(view.areas.len(), 0, "no areas");
    assert_eq!(view.projects.len(), 1);
    assert_eq!(
        view.projects[0].waiting, 0,
        "no decision in the sample is high to undo, so nothing waits on the person"
    );
    let groups = &view.projects[0].groups;
    assert!(
        !groups.is_empty(),
        "the project lists the groups that work on it"
    );
    assert!(
        groups.iter().all(|g| g.agents.is_empty()),
        "no daemon answers, so no agent runs"
    );
    assert!(view.problems.is_empty(), "no daemon answers, so none");
    let keys: HashSet<_> = issues.iter().map(|i| &i.key).collect();
    assert_eq!(keys.len(), issues.len(), "keys are unique");
    let selected = sample::selected().expect("an issue starts open");
    assert!(keys.contains(&selected));
}

#[test]
fn with_the_daemon_running_seven_agents_work_and_two_new_issues_are_refining() {
    let view = sample::running_view();
    let agents: Vec<_> = view.projects[0]
        .groups
        .iter()
        .flat_map(|g| &g.agents)
        .map(|a| {
            (
                a.name.to_string(),
                a.on.clone().map(|w| w.to_string()),
                a.status,
            )
        })
        .collect();
    assert_eq!(
        agents,
        [
            (
                "author-71".into(),
                Some("clacks#212".into()),
                Status::Running
            ),
            (
                "investigator-6".into(),
                Some("clacks#212".into()),
                Status::Running
            ),
            (
                "author-69".into(),
                Some("clacks#215".into()),
                Status::Running
            ),
            (
                "reviewer-74".into(),
                Some("clacks#201".into()),
                Status::Running
            ),
            (
                "reviewer-75".into(),
                Some("clacks#203".into()),
                Status::Idle
            ),
            (
                "refiner-82".into(),
                Some("clacks#224".into()),
                Status::Running
            ),
            (
                "refiner-83".into(),
                Some("clacks#226".into()),
                Status::Blocked
            ),
        ]
    );
    let refining: Vec<_> = view
        .milestones
        .iter()
        .flat_map(|m| &m.issues)
        .filter(|i| i.stage == Stage::Refining)
        .map(|i| (i.key.to_string(), i.updated.to_string()))
        .collect();
    assert_eq!(
        refining,
        [
            ("clacks#224".to_string(), "just now".to_string()),
            ("clacks#226".to_string(), "just now".to_string())
        ]
    );
    assert_eq!(view.problems.len(), 2);
}

#[test]
fn each_milestone_lists_only_its_open_issues() {
    let milestones = sample::project_view().milestones;
    for m in &milestones {
        assert!(m.issues.len() <= m.total - m.done, "{}", m.name);
    }
    let run = |name: &str| milestones.iter().find(|m| m.name == name).map(|m| &m.run);
    assert_eq!(run("0.4").map(|r| r.state), Some(RunState::Running));
    assert!(run("0.4").is_some_and(|r| r.pending.contains_key(&Action::Pause)));
    assert_eq!(run("0.5").map(|r| r.state), Some(RunState::Paused));
    assert_eq!(run("Backlog").map(|r| r.state), Some(RunState::WithGroup));
}

#[test]
fn the_issues_code_and_done_facts_are_written_as_the_radar_page_writes_them() {
    let facts: Vec<_> = sample::project_view()
        .facts
        .iter()
        .map(|f| (f.label.to_string(), f.value.to_string()))
        .collect();
    assert_eq!(
        facts,
        [
            (
                "Issues".to_string(),
                "GitHub grand-trunk/clacks".to_string()
            ),
            (
                "Code".to_string(),
                "github.com/grand-trunk/clacks".to_string()
            ),
            ("Done".to_string(), "91 issues".to_string())
        ]
    );
}

#[test]
fn opening_an_issue_selects_it_and_closing_clears_it() {
    use temet_work_view::version::{Guard, Version};
    let mut view = sample::project_view();
    let key = SharedString::from("clacks#210");
    view.details.get_mut(&key).expect("issue details").version = 19;
    let mut page = Project::new(view, sample::selected());
    assert!(page.select(&key));
    assert!(matches!(
        page.move_command(Stage::New),
        Some(Command::Move { issue, guard: Guard { expect: Some(Version::Revision(19)), force: false }, .. })
            if issue == IssueId::new("clacks", "210")
    ));

    assert!(
        !page.select(&"clacks#210".into()),
        "the same issue changes nothing"
    );
    page.close();
    assert_eq!(page.selected(), None);
    assert_eq!(page.mode(), ViewMode::List, "the window opens on List");
}

#[test]
fn a_table_has_room_for_updated_then_agent_then_neither() {
    let c = columns();
    assert_eq!(room(px(340. + 88. + 272.), &c, true, false), Room::Both);
    assert_eq!(room(px(340. + 88. + 271.), &c, true, false), Room::Agent);
    assert_eq!(room(px(340. + 180.), &c, true, false), Room::Agent);
    assert_eq!(room(px(340. + 179.), &c, true, false), Room::Neither);
    assert_eq!(room(px(340. + 88. + 272.), &c, true, true), Room::Agent);
    assert_eq!(optional_columns(None, Room::Both), (true, true));
    assert_eq!(optional_columns(None, Room::Agent), (true, false));
    assert_eq!(optional_columns(None, Room::Neither), (false, false));
    assert_eq!(optional_columns(Some(false), Room::Neither), (false, true));
    let all = Columns {
        stage: true,
        milestone: true,
        agent: true,
        updated: true,
    };
    assert_eq!(
        colgroup(&c, all),
        vec![
            Some(px(96.)),
            None,
            Some(px(120.)),
            Some(px(88.)),
            Some(px(124.)),
            Some(px(88.))
        ]
    );
    assert_eq!(
        colgroup(
            &c,
            Columns {
                stage: false,
                milestone: false,
                ..all
            }
        ),
        vec![Some(px(96.)), None, Some(px(124.)), Some(px(88.))]
    );
}

#[test]
fn a_milestone_says_what_is_done_when_it_is_due_and_its_note() {
    assert_eq!(
        subtitle(Some(7), Some(12), Some("12 Dec"), None, None).as_deref(),
        Some("7 / 12 done · due 12 Dec")
    );
    assert_eq!(
        subtitle(Some(1), Some(44), None, None, Some("no group takes it")).as_deref(),
        Some("1 / 44 done · no group takes it")
    );
    assert_eq!(
        subtitle(None, None, Some("16 Jan"), None, None).as_deref(),
        Some("due 16 Jan")
    );
    assert_eq!(
        subtitle(Some(1), Some(2), None, Some("3 issues"), None).as_deref(),
        Some("3 issues")
    );
    assert_eq!(subtitle(None, None, None, None, None), None);
    assert_eq!(
        subtitle(Some(0), Some(0), Some("20 Feb"), Some("3 issues"), None).as_deref(),
        Some("due 20 Feb")
    );
    assert_eq!(subtitle(Some(0), Some(0), None, None, None), None);
    assert_eq!(progress(0, 0), 0.);
    assert_eq!(progress(7, 14), 0.5);
}

#[test]
fn a_milestones_run_is_told_in_times_and_words() {
    let now = 1_795_879_800_000;
    for (text, want) in [
        ("18:00", Ok(1_795_888_800_000)),
        (" 15:00 ", Ok(1_795_964_400_000)),
        ("2026-11-29 09:30", Ok(1_795_944_600_000)),
        ("2026-11-01 08:00", Ok(1_793_520_000_000)),
    ] {
        assert_eq!(runs::parse_at(text, now), want, "{text:?}");
    }
    for text in ["half past six", "25:00", "2026-11-29", ""] {
        let why = runs::parse_at(text, now).expect_err(text);
        assert!(why.contains("hh:mm") && why.contains("yyyy-mm-dd"), "{why}");
    }
    assert_eq!(runs::at_words(1_795_888_800_000, now), "18:00");
    assert_eq!(runs::at_words(1_795_944_600_000, now), "29 Nov 09:30");

    let tip = |state| runs::run_tip("Hogswatch", state, &[(Action::Pause, "18:00".to_string())]);
    assert_eq!(
        tip(RunState::Running),
        "Pauses Hogswatch; agents at work finish their stage. Pauses by itself at 18:00."
    );
    assert_eq!(
        tip(RunState::Paused),
        "Resumes Hogswatch. Pauses by itself at 18:00."
    );
    assert_eq!(
        tip(RunState::Stopped),
        "Runs Hogswatch. Pauses by itself at 18:00."
    );
    let since = Some(1_795_874_520_000);
    for (state, until, want) in [
        (RunState::Running, None, "Running since 14:02."),
        (
            RunState::Running,
            Some(StageWord::InReview),
            "Running since 14:02, up to in review.",
        ),
        (
            RunState::Paused,
            None,
            "Paused since 14:02; agents at work go on.",
        ),
        (RunState::Stopped, None, "Not running."),
    ] {
        assert_eq!(runs::state_words(state, since, until, None, now), want);
    }

    let issue = |number: &str, stage, at_work, waits: &[&str]| QueueIssue {
        number: number.to_string(),
        stage,
        at_work,
        waits_for: waits.iter().map(|w| w.to_string()).collect(),
    };
    let queue = [
        issue("12", Stage::InReview, true, &[]),
        issue("14", Stage::Working, true, &[]),
        issue("15", Stage::Ready, false, &[]),
        issue("16", Stage::New, false, &["12"]),
    ];
    assert_eq!(
        runs::queue_words(&queue),
        "At work: #12 in review, #14 working. Next: #15, then #16 (waits for #12)."
    );
    assert_eq!(
        runs::queue_words(&queue[2..3]),
        "Nothing at work. Next: #15."
    );
    let many: Vec<QueueIssue> = (20..27)
        .map(|n| issue(&n.to_string(), Stage::New, false, &[]))
        .collect();
    assert_eq!(
        runs::queue_words(&many),
        "Nothing at work. Next: #20, then #21, then #22, then #23, then 3 more."
    );

    let stops: Vec<bool> = runs::squares(Some(StageWord::InReview))
        .iter()
        .map(|(_, on)| *on)
        .collect();
    assert_eq!(stops, [true, true, true, false]);
    assert!(runs::squares(None).iter().all(|(_, on)| *on));
    use temet_work_app::components::labels::run_dots::Dot;
    assert_eq!(
        runs::dots(
            &[
                Stage::Refining,
                Stage::InReview,
                Stage::Fixing,
                Stage::Merging
            ],
            Some(StageWord::InReview)
        ),
        [Dot::OnItsWay, Dot::AtStop, Dot::AtStop, Dot::Past]
    );
    assert_eq!(runs::dots(&[Stage::Merging], None), [Dot::OnItsWay]);
}

#[test]
fn every_status_and_stage_has_the_design_systems_view_and_an_embedded_icon() {
    let names: Vec<&str> = Status::ALL.iter().map(|s| s.name()).collect();
    let map: Vec<&str> = theme::statuses().iter().map(|s| s.name).collect();
    assert_eq!(names, map, "the statuses, in StatusTag's order");
    let stages: Vec<&str> = Stage::ALL.iter().map(|s| s.name()).collect();
    let map: Vec<&str> = theme::stages().iter().map(|s| s.name).collect();
    assert_eq!(stages, map, "the stages, in order");
    for status in Status::ALL {
        let _ = status.icon();
    }
    for stage in Stage::ALL {
        let _ = stage.icon();
    }
}

#[test]
fn every_icon_is_embedded_on_both_grids() {
    let paths: HashSet<&str> = FILES.iter().map(|(p, _)| *p).collect();
    for icon in IconName::ALL {
        for size in [IconSize::Standard, IconSize::Large] {
            let path = icon.path(size);
            assert!(paths.contains(path.as_ref()), "{path} is not embedded");
        }
        assert_eq!(IconName::from_name(icon.name()), Some(icon));
    }
    assert_eq!(paths.len(), IconName::ALL.len() * 2);
}

#[test]
fn every_font_file_the_design_system_lists_is_embedded() {
    let embedded: HashSet<&str> = temet_work_app::assets::FONTS
        .iter()
        .map(|(p, _)| *p)
        .collect();
    let listed: HashSet<&str> = theme::font_files().collect();
    assert_eq!(embedded, listed);
}

#[test]
fn grouping_by_stage_runs_from_the_furthest_stage_and_by_group_by_first_appearance() {
    let issues: Vec<_> = sample::project_view()
        .milestones
        .into_iter()
        .flat_map(|m| m.issues)
        .collect();
    let by_stage = grouped(issues.clone(), GroupBy::Stage);
    let stages: Vec<(Stage, usize)> = by_stage
        .iter()
        .filter_map(|(s, _, these)| s.map(|s| (s, these.len())))
        .collect();
    assert_eq!(
        stages,
        [
            (Stage::Fixing, 1),
            (Stage::InReview, 2),
            (Stage::Working, 1),
            (Stage::Ready, 22),
            (Stage::New, 27)
        ],
        "the issues closest to shipping first"
    );
    let by_group = grouped(issues.clone(), GroupBy::Group);
    let names: Vec<(&str, usize)> = by_group
        .iter()
        .map(|(_, n, these)| (n.as_ref(), these.len()))
        .collect();
    assert_eq!(names, [("grand-trunk", 26), ("No group", 27)]);
    assert_eq!(count(1), "1 issue");
    assert_eq!(count(3), "3 issues");
}

#[test]
fn the_view_and_group_by_controls_map_to_what_the_middle_draws() {
    assert_eq!(ViewMode::from_value("board"), Some(ViewMode::Board));
    assert_eq!(ViewMode::from_value("list"), Some(ViewMode::List));
    assert_eq!(ViewMode::from_value("agents"), Some(ViewMode::Agents));
    assert_eq!(
        ViewMode::ALL.map(ViewMode::label),
        ["Board", "List", "Agents"],
        "Agents is the third option"
    );
    assert_eq!(ViewMode::from_value("grid"), None);
    assert_eq!(Grouping::Milestone.table(), None);
    assert_eq!(Grouping::Stage.table(), Some(GroupBy::Stage));
    assert_eq!(Grouping::from_value("group"), Some(Grouping::Group));
    assert_eq!(Grouping::from_value("week"), None);
    let view = sample::project_view();
    assert_eq!(
        all_issues_summary(&view.milestones),
        "53 open in 0.4, 0.5, Backlog"
    );
}

#[test]
fn the_pane_has_only_the_parts_an_issue_has() {
    let view = sample::project_view();
    let full = &view.details[&SharedString::from("clacks#212")];
    assert_eq!(full.plan.as_ref().map(|p| p.checks.len()), Some(12));
    assert_eq!(full.card.reviews.len(), 1);
    assert_eq!(full.decisions.as_ref().map(Vec::len), Some(11));
    let quiet = &view.details[&SharedString::from("clacks#228")];
    assert!(
        quiet.plan.is_none() && quiet.card.reviews.is_empty() && quiet.decisions.is_none(),
        "a new issue has its facts only"
    );
}

/// A decision with a cost and a deadline, for the count line.
fn decision(cost: UndoCost, before: &str, overturned: bool) -> Decision {
    Decision {
        question: Some("How many towers?".into()),
        took: "8".into(),
        by: "refiner-66".into(),
        issue: None,
        at: None,
        cost: Some(cost),
        weighed: Vec::new(),
        why: None,
        options: Vec::new(),
        overturn_before: Some(before.to_string().into()),
        overturned: overturned.then(|| "Overturned".into()),
        overturned_to: None,
        overturn_reason: None,
    }
}

#[test]
fn a_deadline_every_open_decision_shares_is_said_by_none_of_them() {
    let mut ds = vec![decision(UndoCost::Medium, "merge", false)];
    ds.extend((0..2).map(|_| decision(UndoCost::Low, "merge", false)));
    assert_eq!(one_deadline(&ds).as_deref(), Some("merge"));
    ds.push(decision(UndoCost::Low, "deploy", false));
    ds.push(decision(UndoCost::High, "merge", true));
    assert_eq!(one_deadline(&ds), None);
    assert_eq!(
        one_deadline(&[decision(UndoCost::Low, "merge", false)]),
        None,
        "one decision keeps its own"
    );
}

#[test]
fn q_closes_the_pane_unless_a_text_field_has_the_focus_or_a_modifier_is_held() {
    assert!(closes("q", false, false));
    assert!(!closes("q", false, true), "typed into the field");
    assert!(
        !closes("q", true, false),
        "ctrl-q and the like are commands"
    );
    assert!(!closes("w", false, false));
}

#[test]
fn a_tag_shows_the_round_only_on_the_stages_that_count_rounds() {
    let text = |stage, round| StageTag::new(stage).round(round).text().to_string();
    assert_eq!(text(Stage::Fixing, Some(1)), "fixing, round 1");
    assert_eq!(text(Stage::InReview, Some(2)), "in review, round 2");
    assert_eq!(text(Stage::WithArbiter, Some(3)), "with arbiter, round 3");
    assert_eq!(
        text(Stage::InReview, Some(0)),
        "in review",
        "before the first round"
    );
    assert_eq!(text(Stage::InReview, None), "in review");
    assert_eq!(
        text(Stage::Working, Some(2)),
        "working",
        "working counts no rounds"
    );
}

fn check(done_when: &str, proven_by: &str) -> RefineCheck {
    RefineCheck::new(done_when.to_string(), proven_by.to_string())
}

/// The plan's checks a RefineDialog opens with.
fn plan() -> Vec<RefineCheck> {
    vec![
        check(
            "Signing in stores a token in the keyring",
            "cargo nextest run -p watch-house sign_in",
        ),
        check("A revoked token sends the constable back to sign-in", ""),
    ]
}

#[test]
fn a_title_edit_alone_sends_the_title_and_no_checks() {
    let title = "Store the constable's token";
    let command = refine_command(
        IssueId::new("watch", "WATCH-44"),
        (title, &plan()),
        ("Keep the token  ", &plan()),
        false,
    );
    assert_eq!(
        command,
        Some(Command::Refine {
            issue: IssueId::new("watch", "WATCH-44"),
            title: Some("Keep the token".into()),
            checks: None,
            send: false,
        })
    );
}

#[test]
fn changed_checks_are_sent_whole_and_empty_rows_are_left_out() {
    let title = "Store the constable's token";
    let mut typed = plan();
    typed[1].proven_by = "cargo nextest run -p watch-house revoked\n".into();
    typed.push(check("  ", "left empty"));
    let command = refine_command(
        IssueId::new("watch", "WATCH-44"),
        (title, &plan()),
        (title, &typed),
        false,
    );
    assert_eq!(
        command,
        Some(Command::Refine {
            issue: IssueId::new("watch", "WATCH-44"),
            title: None,
            checks: Some(vec![
                Check::new(
                    "Signing in stores a token in the keyring",
                    "cargo nextest run -p watch-house sign_in"
                ),
                Check::new(
                    "A revoked token sends the constable back to sign-in",
                    "cargo nextest run -p watch-house revoked"
                ),
            ]),
            send: false,
        })
    );
    let command = refine_command(
        IssueId::new("watch", "WATCH-44"),
        (title, &plan()),
        (title, &[]),
        false,
    );
    assert!(matches!(command, Some(Command::Refine { checks: Some(c), .. }) if c.is_empty()));
}

#[test]
fn nothing_changed_sends_nothing_unless_it_is_sent_to_a_refiner() {
    let title = "Store the constable's token";
    let padded = vec![
        check(
            " Signing in stores a token in the keyring ",
            "cargo nextest run -p watch-house sign_in",
        ),
        plan()[1].clone(),
    ];
    assert_eq!(
        refine_command(
            IssueId::new("watch", "WATCH-44"),
            (title, &plan()),
            (title, &padded),
            false
        ),
        None
    );
    assert_eq!(
        refine_command(
            IssueId::new("watch", "WATCH-44"),
            (title, &plan()),
            (title, &plan()),
            true
        ),
        Some(Command::Refine {
            issue: IssueId::new("watch", "WATCH-44"),
            title: None,
            checks: None,
            send: true,
        })
    );
}

mod board {
    use gpui::{Pixels, SharedString, px};
    use temet_work_app::components::labels::stage_tag::Stage;
    use temet_work_app::composites::board::stage_board::{
        BoardIssue, BoardLane, column_widths, lane_note, scroll_beside_pane,
    };
    use temet_work_app::composites::issues::issue_card::decisions_phrase;
    use temet_work_app::sample;

    #[test]
    fn columns_in_use_share_the_width_and_empty_ones_keep_theirs() {
        let used = [true, false, true];
        let widths = column_widths(&used, px(400.), px(146.), px(32.), px(4.));
        assert_eq!(widths, [px(180.), px(32.), px(180.)]);
        let widths = column_widths(&used, px(200.), px(146.), px(32.), px(4.));
        assert_eq!(widths, [px(146.), px(32.), px(146.)]);
    }

    fn starts(widths: &[Pixels], gap: Pixels) -> Vec<Pixels> {
        let mut x = Pixels::ZERO;
        widths
            .iter()
            .map(|w| {
                let s = x;
                x += *w + gap;
                s
            })
            .collect()
    }

    #[test]
    fn a_card_beside_the_pane_stays_and_one_under_it_scrolls_to_a_column_start() {
        let widths = [px(200.); 6];
        let starts = starts(&widths, px(4.));
        assert_eq!(
            scroll_beside_pane(&starts, &widths, 2, Pixels::ZERO, px(700.)),
            None,
            "the third column ends at 608, left of the pane"
        );
        assert_eq!(
            scroll_beside_pane(&starts, &widths, 3, Pixels::ZERO, px(700.)),
            Some(px(204.))
        );
        assert_eq!(
            scroll_beside_pane(&starts, &widths, 5, Pixels::ZERO, px(300.)),
            Some(px(1020.)),
            "a pane wider than the room left: the card's own column at the left edge"
        );
        assert_eq!(
            scroll_beside_pane(&starts, &widths, 1, px(408.), px(700.)),
            Some(px(204.))
        );
    }

    fn issue(decisions: usize) -> BoardIssue {
        BoardIssue {
            key: SharedString::from(format!("clacks#{decisions}")),
            title: "Night lamps switch on by the clock".into(),
            stage: Stage::Ready,
            column: Stage::Ready.name().into(),
            agents: Vec::new(),
            decisions,
            updated: None,
            moves: None,
            assignable: None,
        }
    }

    #[test]
    fn a_closed_lane_says_its_open_decisions_and_on_how_many_issues() {
        let lane = |issues: Vec<BoardIssue>, note: Option<&str>| BoardLane {
            id: "0.4".into(),
            title: "0.4".into(),
            note: note.map(|n| n.to_string().into()),
            default_open: true,
            issues,
        };
        let three = lane(
            vec![issue(4), issue(0), issue(7)],
            Some("no group takes it"),
        );
        assert_eq!(lane_note(&three, true), "3 issues \u{b7} no group takes it");
        assert_eq!(
            lane_note(&three, false),
            "3 issues \u{b7} 11 decisions on 2 issues \u{b7} no group takes it"
        );
        assert_eq!(
            lane_note(&lane(vec![issue(1)], None), false),
            "1 issue \u{b7} 1 decision"
        );
        assert_eq!(
            lane_note(&lane(vec![issue(5), issue(0)], None), false),
            "2 issues \u{b7} 5 decisions on 1 issue"
        );
        assert_eq!(decisions_phrase(1), "1 decision");
        assert_eq!(decisions_phrase(11), "11 decisions");
    }

    #[test]
    fn the_cards_count_the_decisions_the_pane_counts() {
        let view = sample::project_view();
        for issue in view.lanes.iter().flat_map(|l| &l.issues) {
            let pane = view
                .details
                .get(&issue.key)
                .map_or(0, |d| d.open_decisions());
            assert_eq!(issue.decisions, pane, "{}", issue.key);
        }
        let on = |key: &str| {
            view.lanes
                .iter()
                .flat_map(|l| &l.issues)
                .find(|i| i.key.as_ref() == key)
                .map(|i| i.decisions)
        };
        assert_eq!(on("clacks#219"), Some(4));
        assert_eq!(on("clacks#207"), Some(7));
        assert_eq!(on("clacks#215"), Some(1));
    }
}

#[test]
fn tokens_read_as_k_and_m_and_a_cost_as_dollars() {
    assert_eq!(tokens(950).as_ref(), "950");
    assert_eq!(tokens(20_500).as_ref(), "21k");
    assert_eq!(tokens(84_000).as_ref(), "84k");
    assert_eq!(tokens(999_400).as_ref(), "999k");
    assert_eq!(tokens(999_600).as_ref(), "1.0M");
    assert_eq!(tokens(1_250_000).as_ref(), "1.3M");
    assert_eq!(tokens(2_900_000).as_ref(), "2.9M");
    assert_eq!(dollars(1234).as_ref(), "$12.34");
    assert_eq!(dollars(5).as_ref(), "$0.05");
}

#[test]
fn the_gauge_fills_its_ten_cells_to_the_rounded_share_of_the_window() {
    assert_eq!(gauge(84_000, 200_000), Some((4, 42)));
    assert_eq!(gauge(176_000, 258_400), Some((7, 68)));
    assert_eq!(gauge(0, 200_000), Some((0, 0)));
    assert_eq!(
        gauge(250_000, 200_000),
        Some((10, 125)),
        "no more than ten cells"
    );
    assert_eq!(gauge(1, 0), None, "no window to fill");
}

#[test]
fn the_series_tooltip_counts_its_minutes_by_state() {
    let mut series = vec![None; 12];
    series.push(Some(Minute::Idle));
    series.extend(vec![Some(Minute::Working); 17]);
    assert_eq!(
        series_words(&series).as_ref(),
        "Last 30 min: 17 working, 1 idle"
    );
    assert_eq!(
        series_words(&[None; 30]).as_ref(),
        "Last 30 min: not started"
    );
}

#[test]
fn an_agent_row_has_room_for_its_series_then_its_gauge_then_its_usage() {
    let c = AgentColumns {
        name: px(232.),
        machine: px(96.),
        model: px(88.),
        state: px(128.),
        activity: px(160.),
        context: px(112.),
        usage: px(56.),
        series: px(152.),
        cell: px(6.),
        cell_gap: px(2.),
        minute: px(4.),
        minute_gap: px(1.),
        bar: px(12.),
    };
    let gap = px(12.);
    let room = |w: f32| agent_row::room(px(w), &c, gap);
    let all = AgentRoom {
        usage: true,
        context: true,
        series: true,
    };
    assert_eq!(room(1000.), all);
    assert_eq!(
        room(999.),
        AgentRoom {
            series: false,
            ..all
        }
    );
    assert_eq!(
        room(836.),
        AgentRoom {
            series: false,
            ..all
        }
    );
    assert_eq!(
        room(835.),
        AgentRoom {
            usage: true,
            context: false,
            series: false
        }
    );
    assert_eq!(
        room(711.),
        AgentRoom {
            usage: false,
            context: false,
            series: false
        }
    );
}

#[test]
fn rows_in_reach() {
    use temet_work_app::list_state::rows_in_reach;
    let cases: [(f32, usize, std::ops::Range<usize>); 6] = [
        (0., 163, 0..50),
        (200., 163, 0..44),
        (-3000., 163, 83..150),
        (-100_000., 163, 163..163),
        (50_000., 163, 0..0),
        (0., 0, 0..0),
    ];
    for (top, count, want) in cases {
        let got = rows_in_reach(top, 30., count, 1000.);
        assert_eq!(got, want, "top {top}, {count} rows");
    }
    assert!(rows_in_reach(0., 30., 163, 1000.).len() <= 2 * 1000 / 30 + 2);
}

#[test]
fn list_state_cases() {
    use serde_json::json;
    use temet_work_app::list_state::{
        HIDDEN, IssueStatus, Kept, MILESTONES, ORDER, StatusFacts, VIEW, hidden_body, matches,
        moved_before, order_apply, order_body, record_id, status_of,
    };
    use temet_work_view::ids::ProjectId;
    use temet_work_view::records::Record;

    let ids: [(&str, Option<u64>, &str); 4] = [
        ("Soul Cake", None, "Soul_Cake"),
        ("Soul Cake", Some(4), "4"),
        ("", None, "none"),
        ("0.4-a/b", None, "0.4-a_b"),
    ];
    for (title, number, want) in ids {
        assert_eq!(record_id(title, number), want, "{title}");
    }

    let found: [(&str, &str, &str, bool); 8] = [
        ("#12", "ankh-morpork/watch#12", "Mend the kettle", true),
        ("12", "ankh-morpork/watch#12", "Mend the kettle", true),
        ("12", "ankh-morpork/watch#120", "Mend the kettle", false),
        ("12", "ankh-morpork/watch#1", "Take 12 lamps", false),
        ("KETTLE", "ankh-morpork/watch#3", "Mend the kettle", true),
        ("#", "ankh-morpork/watch#3", "Mend the kettle", false),
        ("  ", "ankh-morpork/watch#3", "Mend the kettle", true),
        ("lamp", "ankh-morpork/watch#3", "Mend the kettle", false),
    ];
    for (query, key, title, want) in found {
        assert_eq!(matches(query, key, title), want, "{query:?} on {key}");
    }

    let on = StatusFacts::default();
    let statuses = [
        (
            StatusFacts {
                needs_you: true,
                agent: true,
                waits: true,
                not_started: true,
            },
            IssueStatus::NeedsYou,
        ),
        (
            StatusFacts {
                agent: true,
                waits: true,
                ..on
            },
            IssueStatus::Busy,
        ),
        (
            StatusFacts {
                waits: true,
                not_started: true,
                ..on
            },
            IssueStatus::Waits,
        ),
        (
            StatusFacts {
                not_started: true,
                ..on
            },
            IssueStatus::NotStarted,
        ),
        (on, IssueStatus::Between),
    ];
    for (facts, want) in statuses {
        assert_eq!(status_of(facts), want, "{facts:?}");
    }

    let names = ["a", "b", "c", "d"].map(String::from);
    let stored = ["c".to_string(), "x".to_string(), "a".to_string()];
    assert_eq!(
        order_apply(&names, |n| n.clone(), &stored),
        ["c", "a", "b", "d"]
    );
    assert_eq!(moved_before(&names, "d", Some("b")), ["a", "d", "b", "c"]);
    assert_eq!(moved_before(&names, "a", None), ["b", "c", "d", "a"]);
    assert_eq!(moved_before(&names, "z", Some("a")), names);

    let record = |kind: &str, key: &str, version, body| Record {
        project: ProjectId::new("ankh-morpork/watch"),
        kind: kind.into(),
        key: key.into(),
        version,
        at_ms: 0,
        body,
    };
    let mut kept = Kept::default();
    kept.apply(&record(
        ORDER,
        MILESTONES,
        7,
        Some(json!([4, "Soul_Cake", 3])),
    ));
    kept.apply(&record(ORDER, "issues/3", 8, Some(json!([12, 11]))));
    kept.apply(&record(VIEW, "folded/4", 9, Some(json!(true))));
    kept.apply(&record(
        VIEW,
        HIDDEN,
        10,
        Some(json!(["busy", "done", "nonsense"])),
    ));
    kept.apply(&record("issue_thread", "12", 11, Some(json!({}))));
    assert_eq!(kept.milestone_order(), ["4", "Soul_Cake", "3"]);
    assert_eq!(kept.issue_order("3"), ["12", "11"]);
    assert!(kept.folded("4") && !kept.folded("3"));
    assert_eq!(
        kept.hidden().into_iter().collect::<Vec<_>>(),
        [IssueStatus::Busy, IssueStatus::Done]
    );
    assert_eq!(kept.version(ORDER, MILESTONES), 7);
    assert_eq!(kept.version(ORDER, "issues/9"), 0);
    assert!(kept.body("issue_thread", "12").is_none());
    kept.apply(&record(VIEW, "folded/4", 12, None));
    assert!(!kept.folded("4"));
    assert_eq!(
        order_body(&["4".into(), "Soul_Cake".into()]),
        json!([4, "Soul_Cake"])
    );
    assert_eq!(
        hidden_body(
            &[IssueStatus::Waits, IssueStatus::Busy]
                .into_iter()
                .collect()
        ),
        json!(["busy", "waits"])
    );
    assert_eq!(
        kept.set(&ProjectId::new("p/q"), ORDER, MILESTONES, json!([1])),
        Command::SetRecord {
            project: ProjectId::new("p/q"),
            kind: "order".into(),
            key: "milestones".into(),
            body: json!([1]),
            version: Some(7),
        }
    );
}

#[test]
fn the_stages_card_maps_each_stage_and_run_and_reads_again_at_most_once_a_second() {
    use std::time::{Duration, Instant};
    use temet_work_app::components::controls::workflow_switch::SwitchLook;
    use temet_work_app::components::labels::stage_square::SquareLook;
    use temet_work_app::components::lists::run_row::{RunLead, RunLine};
    use temet_work_app::components::lists::stage_row::RowEnd;
    use temet_work_app::stages::{self, CardIssue, Next, Read, Reads};

    let view = sample::stages_view();
    let issue = |key: &str| {
        let i = view
            .issues
            .iter()
            .find(|i| i.id == key)
            .expect("in the sample");
        CardIssue::of(&view, i)
    };
    let now = sample::NOW_MS;
    let looped = stages::card(
        &issue("watch#12"),
        Some(&Read::Loop(sample::stages_runs())),
        None,
        now,
    );
    let keys: Vec<&str> = looped.stages.iter().map(|s| s.row.key.as_ref()).collect();
    assert_eq!(
        keys,
        [
            "refining",
            "ready",
            "working",
            "fixing",
            "in_review",
            "merging"
        ]
    );
    assert_eq!(
        (looped.done, looped.total),
        (6, 6),
        "with arbiter never ran and is left out once the review passed"
    );
    assert!(looped.switch.is_none(), "the loop's issue has no switch");
    let review = &looped.stages[4];
    assert_eq!(review.row.end, RowEnd::Verdict { passed: true });
    for run in &review.runs {
        assert!(run.details.contains("Machine: pseudopolis"));
        assert!(run.details.contains("Model: ") && run.details.contains("Effort: "));
        assert!(run.details.contains("Started: ") && run.details.contains("Duration: "));
    }
    assert_eq!(review.row.detail.as_deref(), Some("PASS from angua"));
    assert_eq!(
        review
            .runs
            .iter()
            .map(|r| (r.lead, r.rule_above))
            .collect::<Vec<_>>(),
        [
            (
                RunLead::Square(SquareLook::Needs { sent_back: true }),
                false
            ),
            (RunLead::Square(SquareLook::Done), true)
        ],
        "round 2 under a rule"
    );
    assert_eq!(
        review.runs[0].lines[..2],
        [
            RunLine::Point("The bell rings twice when the shutter jams".into()),
            RunLine::Reply("A jammed shutter now rings once and logs the jam".into())
        ]
    );
    assert!(
        review.runs[0]
            .lines
            .iter()
            .any(|l| matches!(l, RunLine::Note { kind, .. } if kind == "finding"))
    );
    assert_eq!(
        looped.stages[5]
            .row
            .pull
            .as_ref()
            .map(|p| p.number.as_ref()),
        Some("31")
    );

    let read = Read::Workflow {
        workflow: Box::new(sample::stages_workflow()),
        steps: sample::stages_steps(),
    };
    let flow = stages::card(&issue("watch#14"), Some(&read), Some("refused"), now);
    let rows: Vec<(&str, SquareLook)> = flow
        .stages
        .iter()
        .map(|s| (s.row.key.as_ref(), s.row.look))
        .collect();
    assert_eq!(
        rows,
        [
            ("plan", SquareLook::Done),
            ("plan-review", SquareLook::Done),
            ("implement", SquareLook::Done),
            ("review", SquareLook::AtWork { idle: false }),
            ("merge", SquareLook::Next(5)),
        ]
    );
    assert_eq!(flow.at_work.as_deref(), Some("review"));
    assert_eq!(
        flow.problem.as_deref(),
        Some("Can't read the stages: refused")
    );
    let at_review = &flow.stages[3];
    assert_eq!(at_review.row.round.as_ref().map(|r| r.0), Some(2));
    assert_eq!(
        at_review.row.detail.as_deref(),
        Some("angua \u{b7} started 4 min ago")
    );
    assert_eq!(at_review.runs[1].lead, RunLead::Number(2));
    assert!(at_review.runs[1].details.contains("Machine: pseudopolis"));
    assert!(at_review.runs[1].details.contains("Model: "));
    assert!(
        !at_review.runs[1].details.contains("Duration: "),
        "an open run has no final duration"
    );
    assert_eq!(
        flow.stages[2].row.detail.as_deref(),
        Some("run 2 \u{b7} carrot \u{b7} pseudopolis \u{b7} 11:21\u{2013}12:30")
    );
    let switch = flow.switch.clone().expect("a kept workflow has a switch");
    assert_eq!(
        (switch.look, switch.stage.as_ref()),
        (SwitchLook::Runs, "review")
    );
    let order: Vec<u64> = flow.in_order().iter().map(|r| r.started_ms).collect();
    assert!(order.windows(2).all(|w| w[0] <= w[1]) && order.len() == 6);

    let mut stopped = sample::stages_workflow();
    stopped.until = Some("implement".into());
    let done = &sample::stages_steps()[..5];
    assert!(stages::at_stop(&stopped, &done[..3]));
    assert!(
        !stages::at_stop(&stopped, done),
        "a stage past the stop ran"
    );
    match stages::switch_command(&stopped, true, 1) {
        Command::SetWorkflow {
            runs,
            until,
            at_ms,
            expect,
            ..
        } => {
            assert!(runs && until.is_none(), "at its stop it runs on to the end");
            assert_eq!((at_ms, expect), (stopped.at_ms + 1, Some(stopped.at_ms)));
        }
        other => panic!("{other:?}"),
    }

    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut reads = Reads::default();
    let cases = [
        ("open", reads.open(ms(0)), Next::Send),
        (
            "a change inside the second",
            reads.changed(ms(100)),
            Next::Wait(Duration::from_millis(900)),
        ),
        ("another while armed", reads.changed(ms(200)), Next::Nothing),
        ("the armed read", reads.due(ms(1_000)), Next::Send),
        ("nothing armed", reads.due(ms(1_100)), Next::Nothing),
        (
            "a change past the second",
            reads.changed(ms(2_500)),
            Next::Send,
        ),
    ];
    for (case, got, want) in cases {
        assert_eq!(got, want, "{case}");
    }
    reads.changed(ms(2_600));
    reads.shut();
    assert_eq!(
        reads.due(ms(3_600)),
        Next::Nothing,
        "a shut pane reads nothing"
    );
}

#[test]
fn pane_read_in_flight_coalesces_changes_and_rejects_invalid_data() {
    use temet_work_app::pane_reads::{PaneReads, ReadKind};
    let mut reads = PaneReads::default();
    reads.open(
        temet_work_view::ids::IssueId::new("ankh-morpork/watch", "12"),
        0,
    );
    assert!(
        reads
            .ask(ReadKind::Issue, 0, Some(1), false, None)
            .is_some()
    );
    assert!(
        reads
            .ask(ReadKind::Issue, 20_000, Some(2), false, None)
            .is_none()
    );
    reads.answered(ReadKind::Issue, Ok("wrong data".into()), false);
    assert!(reads.reads[&ReadKind::Issue].error.is_some());
    assert!(
        reads
            .ask(ReadKind::Issue, 20_000, Some(2), true, None)
            .is_some()
    );
    reads.answered(
        ReadKind::Issue,
        sample::pane_answer(&ReadKind::Issue.command(reads.id.clone().unwrap(), None)),
        false,
    );
    assert!(
        reads
            .ask(ReadKind::Issue, 21_000, Some(3), false, None)
            .is_none()
    );
    assert!(
        reads
            .ask(ReadKind::Issue, 30_000, Some(4), false, None)
            .is_some()
    );
}

#[test]
fn activity_says_what_happened_in_words_and_leaves_out_what_tells_a_person_nothing() {
    let told = |kind: &str, words: &str| {
        temet_work_app::activity::told(&temet_work_view::pane::Entry {
            at_ms: 0,
            kind: kind.into(),
            words: words.into(),
            agent: None,
            machine: None,
            about: None,
        })
    };
    for (kind, words, want) in [
        ("NoticeChanged", "NoticeChanged", None),
        ("SlotReleased", "SlotReleased", None),
        ("RangTheBell", "a kind from a newer daemon", None),
        ("AgentChanged", "carrot: working: winding the clock", None),
        ("AgentChanged", "carrot: idle", None),
        ("AgentChanged", "carrot: ended", Some("carrot ended")),
        (
            "AgentChanged",
            "carrot: blocked: the ladder is too short",
            Some("carrot waits for an answer: the ladder is too short"),
        ),
        (
            "AgentChanged",
            "carrot: ended; program lost",
            Some("carrot's program was lost"),
        ),
        (
            "AgentChanged",
            "carrot: error: no oil",
            Some("carrot stopped on an error: no oil"),
        ),
        (
            "WorkflowSet",
            "WorkflowSet",
            Some("The workflow was changed"),
        ),
        (
            "AgentStarted",
            "carrot (author) on ankh; session 66ae",
            Some("carrot started as author"),
        ),
        (
            "NoteWritten",
            "handoff 01a2 by person/client: the lamps: lit",
            Some("A person or a program wrote a note (handoff): the lamps: lit"),
        ),
        (
            "NoteWritten",
            "result 01a2 by carrot; session 66ae: done",
            Some("carrot wrote a note (result): done"),
        ),
        ("NoteWritten", "in another form", Some("in another form")),
        (
            "MessageSent",
            "message 1 from angua to author: look again",
            Some("angua wrote to the author: look again"),
        ),
        (
            "ReviewFinished",
            "round 2: blocked; Change: unread; files opened: 0; took: 1m0s",
            Some("Review round 2 asked for changes"),
        ),
        (
            "StepEnded",
            "step 3 plan-review on ankh; session 66ae; Done(())",
            Some("Stage plan-review ended"),
        ),
        (
            "MergeRefused",
            "MergeRefused",
            Some("The pull request could not merge"),
        ),
    ] {
        assert_eq!(told(kind, words).as_deref(), want, "{kind}: {words}");
    }
    let shown = temet_work_view::pane::SHOWN;
    for kind in temet_work_view::Event::KINDS {
        let said = told(kind, kind);
        let want = shown.contains(kind) && *kind != "AgentChanged";
        assert_eq!(said.is_some(), want, "{kind} is told only when it is shown");
        let said = said.unwrap_or_default();
        assert!(!said.contains(kind) || *kind == "Merged", "{kind}: {said}");
    }
    for kind in shown {
        assert!(
            temet_work_view::Event::KINDS.contains(kind),
            "{kind} is no event"
        );
    }
}

#[test]
fn an_activity_page_that_shows_nothing_reads_the_page_before_it_until_one_shows_something() {
    use temet_work_app::pane_reads::{PaneReads, ReadKind};
    let mut reads = PaneReads::default();
    reads.open(
        temet_work_view::ids::IssueId::new("ankh-morpork/watch", "12"),
        0,
    );
    let page = |words: &str, earlier: usize, before: Option<&str>| {
        Ok(serde_json::json!({
            "entries": [{"at_ms": 1, "kind": "AgentChanged", "words": words}],
            "earlier": earlier,
            "before": before,
        })
        .to_string())
    };
    let mut sent = vec![
        reads
            .ask(ReadKind::Activity, 0, Some(1), false, None)
            .expect("the first read"),
    ];
    for (n, (answer, append)) in [
        (page("carrot: idle", 90, Some("60")), false),
        (page("carrot: working: trimming", 40, Some("20")), true),
        (page("carrot: ended", 19, Some("19")), true),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(reads.reads[&ReadKind::Activity].pending, "read {n} is sent");
        sent.extend(reads.answered(ReadKind::Activity, answer, append));
    }
    let befores: Vec<_> = sent
        .iter()
        .map(|command| match command {
            temet_work_view::Command::Timeline { before, .. } => before.clone(),
            other => panic!("not a timeline read: {other:?}"),
        })
        .collect();
    assert_eq!(
        befores,
        [None, Some("60".into()), Some("20".into())],
        "pages that show nothing are read past, and a page that shows something stops it"
    );
    assert!(!reads.reads[&ReadKind::Activity].pending);
    let held = reads
        .data::<temet_work_view::pane::TimelineRead>(ReadKind::Activity)
        .expect("the pages");
    assert_eq!((held.entries.len(), held.earlier), (3, 19));
    assert!(
        reads
            .answered(ReadKind::Activity, page("carrot: idle", 0, None), false)
            .is_none(),
        "the oldest page reads no further"
    );
}
