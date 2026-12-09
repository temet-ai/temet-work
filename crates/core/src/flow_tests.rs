use super::*;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{FolderId, GroupId, MachineId, MilestoneId};
use crate::model::Stage as IssueStage;

const OWN: &str = include_str!("../../../tests/fixtures/stage-files/own/.temet/flow.toml");
const REVIEW: &str = include_str!("../../../tests/fixtures/stage-files/review/.temet/flow.toml");
const EXPECTED_REVIEWER: &str =
    include_str!("../../../tests/fixtures/stage-files/review/expected-reviewer.txt");

/// Role file `name` of the review fixture, with its path in that project.
fn role_file(name: &str) -> (String, String) {
    let path = Facts::default().agent_path(name);
    let at = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/stage-files/review")
        .join(&path);
    let text = std::fs::read_to_string(&at).unwrap_or_else(|e| panic!("{}: {e}", at.display()));
    (path, text)
}

/// The review fixture's files, by path in its project.
fn review_files() -> Vec<(String, String)> {
    let mut files = vec![(FILE.to_string(), REVIEW.to_string())];
    files.push(role_file("vimes"));
    files.push(role_file("vetinari"));
    files
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn six() -> IssueId {
    IssueId::new("ankh", "6")
}

fn read(files: &[(String, String)]) -> Event {
    Event::ProjectFileRead {
        project: ankh(),
        commit: "c0ffee11111111".into(),
        text: None,
        briefs: files.iter().cloned().collect(),
    }
}

fn own() -> Vec<(String, String)> {
    vec![(FILE.to_string(), OWN.to_string())]
}

fn watch(files: Option<&[(String, String)]>) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    if let Some(files) = files {
        w.apply(&read(files));
    }
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: "/srv/ankh/f1".into(),
        kind: Default::default(),
    });
    w
}

fn task(w: &World, role: Role, folder: Option<&str>) -> String {
    let folder = folder.map(FolderId::new);
    w.launch(&GroupId::new("watch"), role, &six(), folder.as_ref())
        .map(|l| l.brief.task)
        .unwrap_or_default()
}

fn sync() -> Event {
    Event::IssueSynced {
        issue: six(),
        title: "Ring the bell at midnight".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 6,
        closed: false,
    }
}

fn started(effects: &[Effect]) -> Vec<Role> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartAgent { role, .. } => Some(*role),
            _ => None,
        })
        .collect()
}

#[test]
fn a_flow_with_its_own_stages_runs_exactly_those_in_its_order() {
    let flow = parse(OWN).unwrap();
    assert_eq!(
        flow.runs(),
        [
            ("plan", Some(Step::Refine)),
            ("build", Some(Step::Author)),
            ("check-in", None),
        ]
    );
    assert!(!flow.has(Step::Review));
}

#[test]
fn a_project_stage_file_runs_its_stages_with_its_own_brief_text() {
    let mut w = watch(Some(&own()));
    assert_eq!(started(&w.apply(&sync())), [Role::Refiner]);
    let plan = task(&w, Role::Refiner, None);
    assert!(
        plan.contains("Ankh-Morpork plan: write down what the Watch will change."),
        "{plan}"
    );
    assert!(!plan.contains(ON_DEFAULT), "{plan}");
    let effects = w.apply(&Event::PlanWritten {
        issue: six(),
        plan: crate::model::Plan::default(),
    });
    assert_eq!(started(&effects), [Role::Author]);
    let build = task(&w, Role::Author, Some("f1"));
    assert!(
        build.contains("Ankh-Morpork build: change the code on the branch"),
        "{build}"
    );
    assert!(build.contains("This issue's branch is fix-6."), "{build}");
    assert!(!build.contains("Ankh-Morpork plan"), "{build}");
    w.apply(&Event::PullRequestReady {
        issue: six(),
        pull: Some("60".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert!(w.issues[&six()].review_ok, "no review stage, so no review");
    let effects = w.apply(&Event::ChecksFinished {
        issue: six(),
        passed: true,
        failing: vec![],
    });
    assert!(
        !effects.iter().any(|e| matches!(
            e,
            Effect::StartReview { .. }
                | Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
        )),
        "{effects:?}"
    );
    assert_eq!(w.issues[&six()].stage, IssueStage::Merging, "{effects:?}");
}

#[test]
fn every_roles_prompt_is_its_stage_text_plus_facts() {
    let w = watch(Some(&review_files()));
    let text = |role| w.stage_text(&six(), &ankh(), role);
    assert!(text(Role::Refiner).starts_with("Write the plan for the Watch."));
    assert!(text(Role::Author).starts_with("Build what the plan says."));
    assert!(text(Role::Reviewer).starts_with(EXPECTED_REVIEWER.trim()));
    assert!(
        text(Role::Arbiter)
            .starts_with("You are the Patrician. Rule each open point; your ruling is final.")
    );
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        assert!(
            text(role).ends_with(
                "From the defaults, as the project's .temet/flow.toml sets none: branch issue-6, \
                 no build command, no test command, no check command, no setup command."
            ),
            "{role:?}: {}",
            text(role)
        );
    }
}

#[test]
fn a_reviewer_is_told_its_role_file_then_the_stage_brief() {
    let flow = parse(REVIEW).unwrap();
    let agents = [("vimes".to_string(), role_file("vimes").1)].into();
    assert_eq!(
        flow.instruction(Role::Reviewer, &agents),
        EXPECTED_REVIEWER.trim()
    );
    assert_eq!(
        flow.agent_paths(),
        [role_file("vetinari").0, role_file("vimes").0]
    );
}

#[test]
fn a_project_with_no_stage_file_runs_on_the_default_set_and_says_so() {
    let mut w = watch(None);
    w.apply(&read(&[]));
    let (flow, _, default) = w.flow_of(&ankh());
    assert!(default);
    assert_eq!(
        flow.stages
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["plan", "plan-review", "implement", "review", "merge"]
    );
    w.apply(&sync());
    let plan = task(&w, Role::Refiner, None);
    assert!(plan.contains(ON_DEFAULT), "{plan}");
    assert!(
        plan.contains("The issue's Done when lines are its acceptance criteria"),
        "{plan}"
    );
    let review = w.stage_text(&six(), &ankh(), Role::Reviewer);
    assert!(review.starts_with(ON_DEFAULT), "{review}");
    assert!(
        review.contains("You review one pull request. The plan that passed plan review"),
        "{review}"
    );
}

#[test]
fn an_issues_worktree_and_branch_come_from_the_projects_facts_or_the_defaults() {
    let repo = Path::new("/srv/ankh-morpork/watch");
    let own = parse(OWN).unwrap().facts;
    assert_eq!(
        own.worktree(repo, "6"),
        (repo.join("wt/fix-6"), "fix-6".to_string())
    );
    let none = Facts::default();
    let folder = default_facts().worktrees.unwrap();
    assert_eq!(
        none.worktree(repo, "6"),
        (repo.join(&folder).join("issue-6"), "issue-6".to_string())
    );
    assert_eq!(
        own.defaults_line("6", true).as_deref(),
        Some(
            "From the defaults, as the project's .temet/flow.toml sets none: no test command, no \
             check command, no setup command."
        )
    );
    assert_eq!(
        none.defaults_line("6", true),
        Some(format!(
            "From the defaults, as the project's .temet/flow.toml sets none: branch issue-6, \
             worktree folder {folder}, no build command, no test command, no check command, no \
             setup command."
        ))
    );
}

#[test]
fn a_flow_whose_author_works_in_no_worktree_keeps_its_review_and_a_broken_one_is_a_problem() {
    let folder = "[[stage]]\nname = \"build\"\ncheckout = \"folder\"\n[[stage]]\nname = \"merge\"\nmerge = \"squash\"\n";
    let w = watch(Some(&[(FILE.to_string(), folder.to_string())]));
    assert!(
        !w.skips_review(&ankh()),
        "no author stage found, so review is not skipped"
    );
    let w = watch(Some(&own()));
    assert!(w.skips_review(&ankh()));
    let mut w = watch(Some(&[(
        FILE.to_string(),
        "[[stage]\nname = \"plan\"\n".to_string(),
    )]));
    let problems = w.project_file_problems();
    assert!(
        problems
            .iter()
            .any(|(at, why)| at.starts_with("ankh's .temet/flow.toml at ")
                && why.ends_with("it runs on the default stages until the file reads")),
        "{problems:?}"
    );
    assert!(
        w.flow_of(&ankh()).2,
        "a broken file runs on the default set"
    );
    w.apply(&read(&own()));
    assert!(w.project_file_problems().is_empty());
}

#[test]
fn a_review_stage_that_names_no_arbiter_gives_the_arbiter_the_default_arbiters_text() {
    let flow = "[[stage]]\nname = \"build\"\ncheckout = \"worktree\"\nbrief = \"Build it.\"\n\
                [[stage]]\nname = \"review\"\nreviewers = [\"vimes\"]\nbrief = \"Judge it.\"\n";
    let w = watch(Some(&[(FILE.to_string(), flow.to_string())]));
    let arbiter = w.stage_text(&six(), &ankh(), Role::Arbiter);
    let default = DEFAULT_AGENTS
        .iter()
        .find(|(n, _)| *n == "arbiter")
        .map(|(_, t)| body(t))
        .unwrap();
    assert!(
        arbiter.starts_with(&format!("{}\n\n{default}", unnamed_role("arbiter"))),
        "{arbiter}"
    );
    assert!(!arbiter.contains(ON_DEFAULT), "{arbiter}");
    let reviewer = w.stage_text(&six(), &ankh(), Role::Reviewer);
    assert!(reviewer.starts_with("Judge it."), "{reviewer}");
    assert!(!reviewer.contains("stages/default"), "{reviewer}");
}

#[test]
fn a_role_files_header_is_left_out_of_its_body() {
    assert_eq!(body("---\nname: x\n---\n\nSay it.\n"), "Say it.");
    assert_eq!(body("No header.\n"), "No header.");
}
