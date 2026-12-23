//! Resuming the session of an agent whose program was lost: the next
//! agent of its role carries on that session when its id is known, it was lost
//! while its issue waited on it, and the new agent runs where it ran.

pub(crate) use crate::fixture::world_resume::{
    HOUR, SESSION, agent, author, ended, lost, next_author, planned, resumed, rota12,
};

use super::*;
use crate::fixture::flow::role_file;
use crate::ids::{FolderId, GroupId, MachineId, ProjectId};
use crate::launch::{Continues, Fresh, Launch};
use crate::model::{FolderKind, Stage};
use crate::settings::{Scope, Value};

/// One minute, in milliseconds.
const MINUTE: u64 = 60 * 1000;

/// A world where author-1, with the session [`SESSION`], was lost an hour into
/// its work on ankh-morpork/watch#12.
fn lost_an_hour_in() -> World {
    let mut w = planned();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    w
}

#[test]
fn a_lost_author_is_resumed_from_the_last_session_that_ran_and_hears_its_fixes_first() {
    a_lost_author_with_a_session_id_is_resumed();
    a_resumed_author_lost_after_five_minutes_is_resumed_again();
    a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume();
    an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt();
}

#[test]
fn an_author_starts_fresh_when_its_lost_session_cannot_be_carried_on() {
    type Case = (&'static str, fn() -> World);
    let cases: [Case; 7] = [
        ("a lost author with no session id", || {
            let mut w = planned();
            w.apply(&author("author-1", None, None));
            w.apply(&lost("author-1"));
            w
        }),
        ("an author that ended by itself", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&ended("author-1"));
            w
        }),
        (
            "an author whose model changed since: the model chosen now is not the one it ran",
            || {
                let mut w = planned();
                w.apply(&author("author-1", Some("haiku"), Some(SESSION)));
                w.apply(&lost("author-1"));
                w
            },
        ),
        ("an agent moved by a person and never briefed", || {
            let mut w = lost_an_hour_in();
            let a = w.agents.get_mut(&agent("author-1")).expect("author-1");
            a.moved_from = Some(IssueId::new("ankh-morpork/watch", "9"));
            a.briefed = false;
            w
        }),
        ("a resumed author lost within five minutes", || {
            let mut w = lost_an_hour_in();
            w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
            w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
            w.apply_at(HOUR + 3 * MINUTE, &lost("author-2"));
            w
        }),
        ("a resume with no times known", || {
            let mut w = planned();
            w.apply(&author("author-1", None, Some(SESSION)));
            w.apply(&lost("author-1"));
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&lost("author-2"));
            w
        }),
        ("a resume that never ran", || {
            let mut w = lost_an_hour_in();
            w.apply(&author("author-2", None, Some("f-2")));
            w.apply(&resumed("author-2", "author-1"));
            w.apply(&Event::AgentNotStarted {
                agent: agent("author-2"),
                why: format!("the resume of session {SESSION} ended at once; a fresh one starts"),
            });
            w
        }),
    ];
    let reasons = [
        Fresh::NoSession,
        Fresh::NotWaitedOn,
        Fresh::ModelChanged,
        Fresh::MovedUnbriefed,
        Fresh::LostSoonAfterResume,
        Fresh::UnknownDuration,
        Fresh::NotStarted,
    ];
    for ((case, world), why) in cases.into_iter().zip(reasons) {
        let launch = next_author(&world());
        assert_eq!(launch.resume, None, "{case}");
        assert_eq!(launch.fresh, Some(why), "{case}");
    }
}

#[test]
fn resumed_authors_count_toward_the_lost_limit_and_a_resume_survives_a_replay() {
    resumed_authors_count_toward_the_lost_limit();
}

#[test]
fn a_resumed_session_stays_on_the_lost_agents_account_or_the_daemons_own_sign_in() {
    a_resumed_session_keeps_the_lost_agents_account();
    a_resumed_session_on_the_daemons_own_sign_in_stays_on_it();
}

fn a_lost_author_with_a_session_id_is_resumed() {
    let w = lost_an_hour_in();
    let launch = next_author(&w);
    assert_eq!(launch.agent, agent("author-2"));
    assert_eq!(launch.machine, MachineId::new("pseudopolis"));
    let resume = launch.resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
    assert_eq!(resume.session_id, SESSION);
    assert!(
        resume.message.contains("author of ankh-morpork/watch#12")
            && resume.message.contains("author-1"),
        "{}",
        resume.message
    );
    assert!(
        launch.brief.task.contains("Mend the clock"),
        "the brief stays whole for a fresh start"
    );
}

fn an_author_whose_fixes_have_not_reached_it_hears_them_as_its_first_prompt() {
    let mut w = lost_an_hour_in();
    let i = w.issues.get_mut(&rota12()).expect("ankh-morpork/watch#12");
    i.stage = Stage::Fixing { round: 1 };
    i.told = false;
    i.fix = vec!["The clock strikes thirteen".into()];
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("Fix these") && resume.message.contains("strikes thirteen"),
        "its session has not heard the fixes, so its first prompt is them: {}",
        resume.message
    );
    w.issues
        .get_mut(&rota12())
        .expect("ankh-morpork/watch#12")
        .told = true;
    let resume = next_author(&w).resume.expect("a resume");
    assert!(
        resume.message.contains("program was lost"),
        "it had heard them: {}",
        resume.message
    );
}

fn a_resumed_author_lost_after_five_minutes_is_resumed_again() {
    let mut w = lost_an_hour_in();
    w.apply_at(HOUR + MINUTE, &author("author-2", None, Some("f-2")));
    w.apply_at(HOUR + MINUTE, &resumed("author-2", "author-1"));
    w.apply_at(HOUR + 7 * MINUTE, &lost("author-2"));
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-2"));
    assert_eq!(resume.session_id, SESSION, "the same session, carried on");
}

fn a_fresh_start_that_never_ran_leaves_the_lost_session_to_resume() {
    let mut w = lost_an_hour_in();
    w.apply(&author("author-2", None, Some("f-2")));
    w.apply(&Event::AgentNotStarted {
        agent: agent("author-2"),
        why: "the runner could not be reached".into(),
    });
    let resume = next_author(&w).resume.expect("a resume");
    assert_eq!(resume.from, agent("author-1"));
}

pub fn resumed_authors_count_toward_the_lost_limit() {
    let mut w = planned();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(rota12()),
        role: Some(Role::Author),
        key: "starts".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    for n in 2_u64..=3 {
        let id = format!("author-{n}");
        let from = format!("author-{}", n - 1);
        assert!(next_author(&w).resume.is_some(), "{id} resumes");
        let at = n * HOUR;
        w.apply_at(at, &author(&id, None, Some("fresh")));
        w.apply_at(at, &resumed(&id, &from));
        w.apply_at(at + HOUR, &lost(&id));
    }
    let missing = w.missing();
    assert_eq!(missing.start, vec![]);
    assert_eq!(
        missing.given_up,
        [
            "ankh-morpork/watch#12: the programs of 3 authors were lost before it moved on; no more are started"
        ]
    );
}

/// A lost author's session is in the folder of the account it started under,
/// so the author that carries it on starts under that account, not the first
/// listed one.
fn a_resumed_session_keeps_the_lost_agents_account() {
    use crate::model::AgentAccount;
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    let home = AgentAccount {
        name: "home".into(),
        folder: "/home/vimes/.alpha-home".into(),
    };
    w.apply_at(
        0,
        &Event::AgentAccount {
            agent: agent("author-1"),
            account: home.clone(),
        },
    );
    w.apply_at(HOUR, &lost("author-1"));
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &rota12(),
            Some(&FolderId::new("w1")),
        )
        .expect("a launch");
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, Some(home));
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", Some("home")))
    );
}

/// A lost agent that ran on the daemon's own sign-in carries on there, not
/// under the listed accounts.
fn a_resumed_session_on_the_daemons_own_sign_in_stays_on_it() {
    let mut w = with_two_accounts();
    w.apply_at(0, &author("author-1", None, Some(SESSION)));
    w.apply_at(HOUR, &lost("author-1"));
    let launch = next_author(&w);
    assert!(launch.resume.is_some(), "it carries on author-1's session");
    assert_eq!(launch.account, None, "on the daemon's own sign-in");
    assert_eq!(
        w.account_of_start(&next_start()),
        Some(account("alpha", None))
    );
}

fn next_start() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: rota12(),
        folder: Some(FolderId::new("w1")),
    }
}

fn account(runtime: &str, name: Option<&str>) -> crate::model::Account {
    crate::model::Account {
        runtime: runtime.into(),
        machine: MachineId::new("pseudopolis"),
        name: name.map(String::from),
    }
}

/// [`planned`], with accounts `work` and `home` of runtime alpha listed in
/// that order.
fn with_two_accounts() -> World {
    let mut w = planned();
    for (name, folder) in [
        ("work", "/home/vimes/.alpha-work"),
        ("home", "/home/vimes/.alpha-home"),
    ] {
        w.apply_at(
            0,
            &Event::AccountSet {
                account: name.into(),
                runtime: "alpha".into(),
                machine: MachineId::new("pseudopolis"),
                folder: folder.into(),
            },
        );
    }
    w.apply_at(
        0,
        &Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: "account".into(),
            value: Value::Text("work, home".into()),
            by: "person".into(),
        },
    );
    w
}

/// A flow where the plan's review stands between the plan and the work that continues it.
const CONTINUES: &str = "
[project]
worktrees = '.work'
[[stage]]
name = 'plan'
[[stage]]
name = 'plan-review'
reviewers = ['vimes']
rounds = 2
[[stage]]
name = 'implement'
checkout = 'worktree'
continues = 'plan'
[[stage]]
name = 'land'
merge = true
";

const MAIN: &str = "/srv/rota/main";
const WORKTREE: &str = "/srv/rota/main/.work/issue-12";

/// What each case changes in how the plan of ankh-morpork/watch#12 was made.
struct Planned {
    flow: String,
    cwd: &'static str,
    machine: &'static str,
    model: Option<&'static str>,
    effort: Option<&'static str>,
    session: Option<&'static str>,
}

impl Default for Planned {
    fn default() -> Self {
        Self {
            flow: CONTINUES.into(),
            cwd: MAIN,
            machine: "pseudopolis",
            model: None,
            effort: None,
            session: Some(SESSION),
        }
    }
}

fn judged(w: &World, verdict: Verdict) -> Event {
    let review = w.issues[&rota12()].active_review().expect("a plan review");
    Event::SeatReviewRecorded {
        issue: rota12(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    }
}

/// The start of `id`, an agent of `role` on ankh-morpork/watch#12 in the folder `cwd`.
fn at_stage(w: &World, id: &str, role: Role, cwd: &str, p: &Planned) -> [Event; 2] {
    let stage = w.launch_stage(&rota12(), role).expect("a stage");
    let state = w.issues[&rota12()].flow.as_ref();
    let execution = state.and_then(|f| f.execution(&stage)).unwrap_or(1);
    let mut start = author(id, p.model, p.session);
    if let Event::AgentStarted {
        role: r,
        folder,
        machine,
        effort,
        ..
    } = &mut start
    {
        *r = role;
        *folder = (role == Role::Author).then(|| FolderId::new("w1"));
        *machine = MachineId::new(p.machine);
        *effort = p.effort.map(String::from);
    }
    let stage = Event::AgentStage {
        location: Some(crate::transcript::Location {
            cwd: cwd.into(),
            home: None,
        }),
        agent: agent(id),
        stage,
        execution,
        seat: None,
    };
    [start, stage]
}

/// A world where refiner-1 planned ankh-morpork/watch#12 as `p` says, the review sent the plan
/// back once and passed it, and the author is due in a worktree. The session still runs.
fn reviewed_plan(p: &Planned) -> World {
    let mut w = World::default();
    let runtimes = crate::settings::Choice {
        allowed: vec!["alpha".into(), "beta".into()],
        default: Some("alpha".into()),
        takes: Default::default(),
        ..crate::fixture::flow::runtime()
    };
    w.catalog.insert("runtime".into(), runtimes);
    let [group, _, issue, plan] = crate::fixture::world_resume::rota_events();
    let (path, vimes) = role_file("vimes");
    w.apply_at(0, &Event::IssueFlowsEnabled);
    w.apply_at(
        0,
        &Event::ProjectAdded {
            project: ProjectId::new("ankh-morpork/watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    );
    w.apply_at(
        0,
        &Event::ProjectFileRead {
            project: ProjectId::new("ankh-morpork/watch"),
            commit: "c0ffee1".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), p.flow.clone()), (path, vimes)].into(),
        },
    );
    w.apply_at(0, &group);
    let checkout = MAIN.to_string();
    let folder = Event::FolderAdded {
        folder: FolderId::new("w1"),
        project: ProjectId::new("ankh-morpork/watch"),
        machine: MachineId::new("pseudopolis"),
        path: "/srv/rota/main/.worktrees/w1".into(),
        kind: FolderKind::Worktree { checkout },
    };
    w.apply_at(0, &folder);
    w.apply_at(0, &issue);
    for e in at_stage(&w, "refiner-1", Role::Refiner, p.cwd, p) {
        w.apply_at(0, &e);
    }
    w.apply_at(HOUR, &plan);
    let points = vec!["Name the bell that rings.".into()];
    let block = judged(&w, Verdict::Block { points });
    w.apply_at(HOUR, &block);
    w.apply_at(HOUR, &plan);
    let pass = judged(&w, Verdict::Approve);
    w.apply_at(HOUR, &pass);
    w.apply_at(
        HOUR,
        &Event::FolderPrepared {
            folder: FolderId::new("w1"),
            issue: rota12(),
            commit: None,
        },
    );
    w
}

/// The author's launch once refiner-1, whose session planned the issue, has ended.
fn after_the_plan(p: &Planned) -> Launch {
    let mut w = reviewed_plan(p);
    w.apply_at(HOUR, &ended("refiner-1"));
    next_author(&w)
}

#[test]
fn a_stage_with_continues_resumes_the_named_stages_session_in_the_issues_worktree() {
    let mut w = reviewed_plan(&Planned::default());
    let agent_id = agent("refiner-1");
    let stop = Effect::StopAgent { agent: agent_id };
    assert_eq!(w.missing().start, [stop], "the author waits for its end");
    w.apply_at(HOUR, &ended("refiner-1"));
    let launch = next_author(&w);
    assert_eq!(launch.brief.folder, Some(WORKTREE.into()));
    assert_eq!(launch.fresh, None);
    let resume = launch.resume.clone().expect("a resume");
    assert_eq!(
        (&resume.from, resume.session_id.as_str(), resume.by_person),
        (&agent("refiner-1"), SESSION, false)
    );
    assert_eq!(
        launch.continues,
        Some(Continues {
            stage: "plan".into(),
            folder: MAIN.into(),
            too_large: 200_000,
        })
    );
    let said = &resume.message;
    let mut at = 0;
    for words in [
        "temet-work: This session continues. You did plan for ankh-morpork/watch#12, and now \
         you do implement, as its author.",
        "You work in /srv/rota/main/.work/issue-12 now",
        "plan-review asked for these changes:\n- Name the bell that rings.\n",
        "The brief of implement follows.",
        "Work on ankh-morpork/watch#12",
    ] {
        let found = said[at..].find(words);
        at += found.unwrap_or_else(|| panic!("{words:?} in its place in {said}"));
    }
    assert!(!launch.brief.task.contains("This session continues"));
    assert!(said.ends_with(&launch.brief.task["temet-work: ".len()..]));

    let own = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
    let p = Planned {
        session: Some(own),
        ..Planned::default()
    };
    for e in at_stage(&w, "author-1", Role::Author, WORKTREE, &p) {
        w.apply_at(HOUR, &e);
    }
    w.apply_at(
        HOUR,
        &Event::SessionResumed {
            agent: agent("author-1"),
            from: agent("refiner-1"),
            session_id: own.into(),
        },
    );
    let flow = w.issue_flow(&rota12()).clone();
    let line = crate::text::stage_line(&w, &w.issues[&rota12()], &flow).1;
    assert_eq!(line, "implement, round 1, continued from plan");
    assert_eq!(w.forked_ms(&agent("author-1")), Some(HOUR));
    let used = |agent: &str, tokens| Event::AgentUsed {
        agent: crate::ids::AgentId::new(agent),
        tokens,
        cost_cents: None,
        requests: None,
    };
    w.apply_at(2 * HOUR, &used("refiner-1", 70));
    w.apply_at(2 * HOUR, &used("author-1", 90));
    let author_1 = &w.agents[&agent("author-1")];
    assert_eq!(author_1.used.map(|u| u.added_tokens), Some(90));

    w.apply_at(3 * HOUR, &lost("author-1"));
    let again = next_author(&w);
    assert_eq!(again.continues, None);
    let resume = again.resume.expect("its own session");
    assert_eq!(
        (resume.from, resume.session_id.as_str()),
        (agent("author-1"), own)
    );
}

#[test]
fn a_stage_with_continues_starts_a_new_session_when_the_named_one_cannot_go_on() {
    let under = Event::SettingSet {
        scope: Scope::Global,
        role: Some(Role::Author),
        key: "account".into(),
        value: Value::Text("work".into()),
        by: "person".into(),
    };
    let with = |key: &str| Planned {
        flow: CONTINUES.replace("continues = 'plan'", &format!("continues = 'plan'\n{key}")),
        ..Planned::default()
    };
    let account = Event::AccountSet {
        account: "work".into(),
        runtime: "alpha".into(),
        machine: MachineId::new("pseudopolis"),
        folder: "/home/vimes/.alpha-work".into(),
    };
    let without = CONTINUES.replace("continues = 'plan'\n", "");
    let p = Planned::default;
    let cases = [
        (
            "no key",
            Fresh::FirstOfRole,
            Planned {
                flow: without,
                ..p()
            },
            vec![],
        ),
        (
            "another program",
            Fresh::RuntimeChanged,
            with("program = 'beta'"),
            vec![],
        ),
        (
            "another model",
            Fresh::ModelChanged,
            with("model = 'haiku'"),
            vec![],
        ),
        (
            "another effort",
            Fresh::EffortChanged,
            with("effort = 'low'"),
            vec![],
        ),
        (
            "another machine",
            Fresh::MachineChanged,
            Planned {
                machine: "quirm",
                ..p()
            },
            vec![],
        ),
        (
            "another account",
            Fresh::AccountChanged,
            p(),
            vec![account, under],
        ),
        (
            "a folder that is no checkout of the repository",
            Fresh::OtherRepository,
            Planned {
                cwd: "/srv/temet-work/readers/watch",
                ..p()
            },
            vec![],
        ),
        (
            "no session id",
            Fresh::NoSession,
            Planned {
                session: None,
                ..p()
            },
            vec![],
        ),
        (
            "a session stopped after its reminders",
            Fresh::StoppedIdle,
            p(),
            vec![Event::StoppedAfterReminders {
                agent: agent("refiner-1"),
            }],
        ),
    ];
    for (case, why, planned, then) in cases {
        let mut w = reviewed_plan(&planned);
        for e in then {
            w.apply_at(HOUR, &e);
        }
        w.apply_at(HOUR, &ended("refiner-1"));
        let launch = next_author(&w);
        assert_eq!(launch.fresh, Some(why), "{case}");
        assert_eq!((launch.resume, launch.continues), (None, None), "{case}");
        assert!(
            !launch.brief.task.contains("This session continues"),
            "{case}"
        );
    }

    let mut w = reviewed_plan(&p());
    w.apply_at(HOUR, &ended("refiner-1"));
    let planner = w.agents.get_mut(&agent("refiner-1")).expect("refiner-1");
    planner.ended_waited_on = true;
    assert_eq!(next_author(&w).fresh, Some(Fresh::NotFinished));

    let readers = "/srv/rota/main/.work/readers";
    let launch = after_the_plan(&Planned {
        cwd: readers,
        ..p()
    });
    assert!(
        launch.resume.is_some(),
        "the readers' worktree is a checkout too"
    );
}
