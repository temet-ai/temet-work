use super::*;
use crate::effect::Effect;
use crate::event::Event;
pub(crate) use crate::fixture::flow::{
    OWN, REVIEW, ankh, format_file, own, read, review_files, role_file, saved, six, start_seat,
    started, sync, two_seats, watch, watch_in,
};
use crate::ids::{AgentId, FolderId, GroupId, MachineId};
use crate::model::Stage as IssueStage;
const EXPECTED_REVIEWER: &str =
    include_str!("../../../tests/fixtures/stage-files/review/expected-reviewer.txt");

#[test]
fn flow_health_limits_are_project_facts() {
    use crate::work_health::Limits;
    let mut limits = watch(None);
    assert_eq!(limits.work_limits(&ankh()), (Limits::default(), vec![]));
    let file = |values: &str| {
        read(&[(
            FILE.into(),
            format!("[project]\n{values}\n[[stage]]\nname='land'\nmerge=true\n"),
        )])
    };
    limits.apply(&file(
        "session_requests_per_hour=0\nreview_rounds='many'\nworktree_gb=-1",
    ));
    assert_eq!(
        limits.work_limits(&ankh()),
        (
            Limits {
                requests: 0,
                rounds: 3,
                gb: 50
            },
            vec!["review_rounds", "worktree_gb"]
        )
    );
    assert_eq!(limits.work_problems(0).len(), 2);
    let stages = limits.project_flow(&ankh()).stages;
    limits.apply(&file(
        "session_requests_per_hour=1\nreview_rounds=0\nworktree_gb=9",
    ));
    assert_eq!(limits.project_flow(&ankh()).stages, stages);
    assert_eq!(
        limits.work_limits(&ankh()),
        (
            Limits {
                requests: 1,
                rounds: 0,
                gb: 9
            },
            vec![]
        )
    );
    assert_eq!(
        limits.work_limits(&ProjectId::new("guild")),
        (Limits::default(), vec![])
    );
    assert!(limits.work_problems(0).is_empty());
}

#[test]
fn an_issue_gets_its_own_worktree_where_the_project_says_and_it_is_removed_once_when_released() {
    let f1 = FolderId::new("f1");
    let author = AgentId::new("author-1");
    let default = format!("R/{}/issue-6", default_facts().worktrees.unwrap());
    let on_main = [
        ("R/wt/fix-6", "fix-6", Some(own())),
        (default.as_str(), "issue-6", None),
    ];
    for (path, branch, files) in on_main {
        let kind = crate::model::FolderKind::Worktree {
            checkout: "R".into(),
        };
        let mut w = watch_in(files.as_deref(), kind);
        w.apply(&sync());
        let prepares = w.apply(&Event::PlanWritten {
            issue: six(),
            plan: crate::model::Plan::default(),
        });
        assert_eq!(
            prepares,
            [Effect::Prepare {
                issue: six(),
                folder: f1.clone()
            }]
        );
        assert_eq!(
            w.worktree_for(&f1, &six()),
            Some((path.into(), branch.into()))
        );
        w.reads_issue_branches = true;
        assert!(w.missing().start.contains(&Effect::ReadIssueBranches {
            issue: six(),
            project: six().project
        }));
        let read = w.apply(&Event::IssueBranchesRead {
            issue: six(),
            project: six().project,
            pulls: vec!["vimes/lamps".into()],
            linked: vec![],
        });
        assert_eq!(read, prepares);
        assert_eq!(
            w.worktree_for(&f1, &six()),
            Some((path.into(), "vimes/lamps".into()))
        );
        let brief = w.stage_text(&six(), &six().project, Role::Author);
        assert!(
            brief.contains("This issue's branch is vimes/lamps."),
            "{brief}"
        );
        assert!(!brief.contains(&format!("branch {branch},")), "{brief}");
        assert_eq!(w.folders[&f1].work_path(), "/srv/ankh/f1");
        let effects = w.apply(&Event::FolderPrepared {
            folder: f1.clone(),
            issue: six(),
            commit: None,
        });
        assert_eq!(started(&effects), [Role::Author]);
        w.apply(&Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(six()),
            machine: MachineId::new("morpork"),
            folder: Some(f1.clone()),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        let agent = &w.agents[&author];
        assert_eq!(w.folder_of(agent), Some(path.into()));
        assert_eq!(w.agent_folder(agent), Some(path.into()));

        let ended = |w: &mut World| {
            w.apply(&Event::AgentChanged {
                agent: author.clone(),
                state: crate::model::AgentState::Ended,
                lost: false,
            })
        };
        w.apply(&Event::PullRequestReady {
            issue: six(),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: six(),
            round: 1,
            verdict: crate::event::Verdict::Approve,
            failed: None,
            open: None,
        });
        w.apply(&Event::ChecksFinished {
            issue: six(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        let merged = w.apply(&Event::Merged {
            snapshot: None,
            commit: None,
            issue: six(),
            repo: None,
        });
        let removes = |effects: &[Effect]| {
            effects
                .iter()
                .filter(|e| matches!(e, Effect::RemoveWorktree { .. }))
                .count()
        };
        assert_eq!(
            removes(&merged),
            0,
            "the author still runs in it: {merged:?}"
        );
        let effects = ended(&mut w);
        assert_eq!(
            effects
                .iter()
                .filter_map(|e| match e {
                    Effect::RemoveWorktree {
                        path: p, checkout, ..
                    } => Some((p.as_str(), checkout.as_str())),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [(path, "R")]
        );
        assert_eq!(removes(&w.missing().start), 1, "asked again until reported");
        assert_eq!(w.folders[&f1].holder, None);
        assert!(w.folders[&f1].removing.is_some());
        let mut kept = w.clone();
        kept.reads_issue_branches = false;
        let mut next = sync();
        let seven = IssueId::new("ankh", "7");
        if let Event::IssueSynced { issue, .. } = &mut next {
            *issue = seven.clone();
        }
        kept.apply(&next);
        kept.apply(&Event::PlanWritten {
            issue: seven.clone(),
            plan: Default::default(),
        });
        assert!(kept.folders[&f1].holder.is_none());
        let placed = kept.apply(&Event::WorktreeLeft { folder: f1.clone() });
        assert_eq!(kept.folders[&f1].holder.as_ref(), Some(&seven));
        assert!(kept.folders[&f1].work.is_none());
        assert!(
            placed.contains(&Effect::Prepare {
                issue: seven,
                folder: f1.clone()
            }),
            "{placed:?}"
        );
        assert_eq!(removes(&kept.missing().start), 0);
        w.apply(&Event::WorktreeRemoved { folder: f1.clone() });
        let f = &w.folders[&f1];
        assert_eq!(
            (f.work.clone(), f.removing.clone(), f.prepared.clone()),
            (None, None, None)
        );
        assert_eq!(removes(&w.missing().start), 0);
        assert_eq!(removes(&w.apply(&sync())), 0);
    }
}

#[test]
fn every_roles_prompt_is_its_role_file_body_then_its_stage_text_plus_facts() {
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
    let default = DEFAULT_AGENTS
        .iter()
        .find(|(n, _)| *n == "code-reviewer")
        .map(|(_, t)| body(t))
        .unwrap();
    assert!(
        default.contains("your verdict does not wait for it")
            && !default.contains("with its checks passing"),
        "{default}"
    );

    assert_eq!(body("---\nname: x\n---\n\nSay it.\n"), "Say it.");
    assert_eq!(body("No header.\n"), "No header.");
}

#[test]
fn worktree_and_branch_come_from_the_facts_and_an_author_in_no_worktree_keeps_its_review() {
    let repo = Path::new("/srv/ankh-morpork/watch");
    let own_facts = parse(OWN).unwrap().facts;
    assert_eq!(
        own_facts.worktree(repo, "6"),
        (repo.join("wt/fix-6"), "fix-6".to_string())
    );
    let none = Facts::default();
    let folder = default_facts().worktrees.unwrap();
    assert_eq!(
        none.worktree(repo, "6"),
        (repo.join(&folder).join("issue-6"), "issue-6".to_string())
    );
    assert_eq!(
        own_facts.defaults_line("6", true).as_deref(),
        Some(
            "From the defaults, as the project's .temet/flow.toml sets none: no test command, no \
             check command, no setup command."
        )
    );
    assert_eq!(
        own_facts.commands_line().as_deref(),
        Some("From the project's .temet/flow.toml: build `make`.")
    );
    assert_eq!(none.commands_line(), None);
    let w = watch(Some(&own()));
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        let said = w.stage_text(&six(), &ankh(), role);
        assert!(
            said.contains(
                "From the project's .temet/flow.toml: build `make`.\n\nFrom the defaults"
            ),
            "{role:?}: {said}"
        );
    }
    assert_eq!(
        none.defaults_line("6", true),
        Some(format!(
            "From the defaults, as the project's .temet/flow.toml sets none: branch issue-6, \
             worktree folder {folder}, no build command, no test command, no check command, no \
             setup command."
        ))
    );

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
fn every_round_uses_each_reviewers_model_and_resumes_only_that_seat() {
    let mut w = two_seats(
        "reviewers = ['plan-architect', 'plan-specialist']\nmodel = 'opus'\nreviewer_models = { plan-specialist = 'sonnet' }",
    );
    w.catalog.get_mut("runtime").unwrap().resumes = vec!["hex".into()];
    let group = GroupId::new("watch");
    let mut first = Vec::new();
    for (name, model) in [("plan-architect", "opus"), ("plan-specialist", "sonnet")] {
        let l = w.launch(&group, Role::Reviewer, &six(), None).unwrap();
        assert_eq!(l.seat.as_deref(), Some(name));
        assert_eq!(l.brief.model.as_deref(), Some(model));
        first.push(l.agent.clone());
        start_seat(&mut w, l, Some(name.into()));
    }
    for id in &first {
        w.apply(&Event::AgentChanged {
            agent: id.clone(),
            state: crate::model::AgentState::Ended,
            lost: false,
        });
    }
    let i = w.issues.get_mut(&six()).unwrap();
    i.stage = IssueStage::InReview { round: 2 };
    i.flow.as_mut().unwrap().review.as_mut().unwrap().round = 2;
    assert_eq!(w.call_of(&six(), Role::Reviewer).unwrap().id, first[1]);
    w.agents.get_mut(&first[0]).unwrap().session_id = None;
    for id in first {
        let a = &w.agents[&id];
        let l = w
            .launch_for(
                &group,
                Role::Reviewer,
                &six(),
                None,
                Some("plan-review"),
                a.seat.as_deref(),
                0,
            )
            .unwrap();
        assert_eq!(l.brief.model, a.model);
        if a.session_id.is_some() {
            assert_eq!(
                l.resume.as_ref().map(|r| &r.from),
                Some(&id),
                "{:?}",
                l.fresh
            );
        } else {
            assert!(l.resume.is_none());
            assert_eq!(l.fresh, Some(crate::launch::Fresh::NoSession));
        }
    }
}

#[test]
fn stage_check_and_rebase_follow_the_worktree_boundary() {
    let text = "[[stage]]\nname='plan'\ncheck='early'\n[[stage]]\nname='read'\nreviewers=['vimes']\ncheck='early'\n[[stage]]\nname='implement'\ncheckout='worktree'\ncheck='make tests'\n[[stage]]\nname='review'\nreviewers=['vimes']\ncheck='make check'\ntimeout_minutes=7";
    let flow = parse(text).unwrap();
    assert!(flow.facts.rebase_before_review());
    assert!(
        !parse("[project]\nrebase_before_review=false")
            .unwrap()
            .facts
            .rebase_before_review()
    );
    assert!(parse("[project]\nrebase_before_review='no'").is_err());
    assert_eq!(
        flow.stage_of(Step::Author)
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .command,
        "make tests"
    );
    assert_eq!(
        flow.stage_of(Step::Review)
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .timeout_minutes,
        7
    );
    let w = watch(Some(&[(FILE.into(), text.into())]));
    let problems = w.project_file_problems();
    let [(_, why)] = &problems[..] else {
        panic!("{problems:?}")
    };
    assert!(
        why.contains("stage plan")
            && why.contains("stage read")
            && !why.contains("stage implement")
            && !why.contains("stage review"),
        "{why}"
    );
    for invalid in ["check=' '", "check='make test'\ntimeout_minutes=0"] {
        assert!(
            parse(&format!(
                "[[stage]]\nname='implement'\ncheckout='worktree'\n{invalid}"
            ))
            .is_err(),
            "{invalid}"
        );
    }
}
