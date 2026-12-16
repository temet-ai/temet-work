//! Moving through an effective flow and replaying previous moves.

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, Check, CheckState, Plan, Role, Stage};
use crate::settings::{Scope, Value};
use crate::view::{StageWord, View};

/// A live world and every event applied to it, so a test can replay the log
/// as the daemon does at start.
#[derive(Default)]
struct Logged {
    w: World,
    log: Vec<Event>,
}

impl Logged {
    fn apply(&mut self, event: Event) -> Vec<Effect> {
        let effects = self.w.apply(&event);
        self.log.push(event);
        effects
    }

    fn apply_all(&mut self, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
        events.into_iter().flat_map(|e| self.apply(e)).collect()
    }

    /// Runs `command` as a person and applies what it becomes.
    fn person(&mut self, command: &Command) -> Vec<Effect> {
        let events = self
            .w
            .events(None, command)
            .unwrap_or_else(|e| panic!("a person is refused: {e}"));
        self.apply_all(events)
    }

    /// Runs `command` as the agent `by` and applies what it becomes.
    fn run(&mut self, by: &str, command: &Command) -> Vec<Effect> {
        let events = self
            .w
            .events(Some(&agent(by)), command)
            .unwrap_or_else(|e| panic!("{by} is refused: {e}"));
        self.apply_all(events)
    }

    /// Why `command` from `by` (a person for none) is refused; it becomes no
    /// event.
    fn refused(&self, by: Option<&str>, command: &Command) -> String {
        match self.w.events(by.map(agent).as_ref(), command) {
            Err(why) => why,
            Ok(events) => panic!("taken as {events:?}"),
        }
    }

    /// The world the log replays to, which is the live one.
    fn replayed(&self) -> World {
        let (w, _) = World::replay(&self.log);
        assert_eq!(w, self.w, "the replay gives the live state");
        w
    }
}

fn pid(id: &str) -> ProjectId {
    ProjectId::new(id)
}

fn watch(key: &str) -> IssueId {
    IssueId::new("watch", key)
}

/// The issue every test moves.
fn twelve() -> IssueId {
    watch("12")
}

fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

fn group() -> GroupId {
    GroupId::new("watch")
}

fn stop(id: &str) -> Effect {
    Effect::StopAgent { agent: agent(id) }
}

fn release(folder: &str) -> Effect {
    Effect::ReleaseFolder {
        folder: FolderId::new(folder),
    }
}

fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: AgentState::Ended,
        lost: false,
    }
}

fn started(id: &str, role: Role, issue: IssueId, folder: Option<&str>) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: group(),
        role,
        issue: Some(issue),
        machine: MachineId::new("morpork"),
        folder: folder.map(FolderId::new),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

fn synced(issue: IssueId, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        title: format!("issue {issue}"),
        issue,
        milestone: None,
        depends_on: vec![],
        order,
        from_outside: false,
        closed: false,
    }
}

/// A plan with one check, waiting, as a refiner's plan is recorded.
fn plan() -> Plan {
    Plan {
        checks: vec![Check {
            state: Some(CheckState::Waiting),
            ..Check::new(
                "a message names the tower that sent it",
                "cargo test overhead",
            )
        }],
        ..Plan::default()
    }
}

fn plan_of(issue: IssueId) -> Event {
    Event::PlanWritten {
        issue,
        plan: plan(),
    }
}

fn refiner_of(issue: IssueId) -> Effect {
    Effect::StartAgent {
        group: group(),
        role: Role::Refiner,
        issue,
        folder: None,
    }
}

fn author_of(issue: IssueId, folder: &str) -> Effect {
    Effect::StartAgent {
        group: group(),
        role: Role::Author,
        issue,
        folder: Some(FolderId::new(folder)),
    }
}

fn starts_on(effects: &[Effect], issue: &IssueId) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::StartAgent { issue: i, .. } if i == issue))
}

fn move_to(issue: IssueId, stage: StageWord) -> Command {
    Command::Move {
        guard: crate::version::Guard::FORCE,
        issue,
        stage: stage.name().into(),
    }
}

fn pull_ready(pulls: &[(&str, &str)], replies: &[&str]) -> Event {
    Event::PullRequestReady {
        issue: twelve(),
        pull: None,
        pulls: pulls.iter().map(|(r, n)| (pid(r), n.to_string())).collect(),
        replies: replies.iter().map(ToString::to_string).collect(),
        tests: None,
    }
}

fn verdict(round: u8, verdict: Verdict, failed: Vec<usize>) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: twelve(),
        round,
        verdict,
        failed: Some(failed),
        open: Some(Vec::new()),
    }
}

fn block(point: &str) -> Verdict {
    Verdict::Block {
        points: vec![point.into()],
    }
}

/// The project watch with the work folders `folders`, two review rounds before
/// an arbiter rules, and the group watch, which refines one issue at a time.
fn watch_project(folders: &[&str]) -> Logged {
    let mut l = Logged::default();
    l.apply(Event::ProjectAdded {
        project: pid("watch"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("fake".into()),
        repo: None,
    });
    l.apply_all(folders.iter().map(|f| Event::FolderAdded {
        folder: FolderId::new(*f),
        project: pid("watch"),
        machine: MachineId::new("morpork"),
        path: format!("/srv/watch/{f}"),
        kind: Default::default(),
    }));
    l.apply_all([
        Event::SettingSet {
            scope: Scope::Project(pid("watch")),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(2),
            by: "person".into(),
        },
        Event::GroupCreated {
            group: group(),
            name: "Night watch".into(),
            projects: vec![pid("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]);
    l
}

/// watch#12 refined by refiner-1, with watch#13 at new behind it, waiting for
/// the group's one refining slot.
fn refining() -> Logged {
    let mut l = watch_project(&["w1"]);
    assert!(l.apply(synced(twelve(), 5)).contains(&refiner_of(twelve())));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(!starts_on(&l.apply(synced(watch("13"), 1)), &watch("13")));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    l
}

/// watch#13 takes the refining slot watch#12 left, so a move of watch#12 back
/// to new waits for the slot.
fn thirteen_refining(l: &mut Logged) {
    assert!(
        l.apply(synced(watch("13"), 1))
            .contains(&refiner_of(watch("13")))
    );
    l.apply(started("refiner-2", Role::Refiner, watch("13"), None));
}

/// watch#12 planned and ready, with no work folder for its author yet: the
/// project has none. watch#13 is refining.
fn ready() -> Logged {
    let mut l = watch_project(&[]);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(!starts_on(&l.apply(plan_of(twelve())), &twelve()));
    l.apply(ended("refiner-1"));
    thirteen_refining(&mut l);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    l
}

/// watch#12 worked on by author-1 in the first of `folders`; watch#13 is
/// refining.
fn working(folders: &[&str]) -> Logged {
    let mut l = watch_project(folders);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(
        l.apply(plan_of(twelve()))
            .contains(&author_of(twelve(), folders[0]))
    );
    l.apply(ended("refiner-1"));
    l.apply(started(
        "author-1",
        Role::Author,
        twelve(),
        Some(folders[0]),
    ));
    thirteen_refining(&mut l);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Working);
    l
}

/// CI passed on watch#12's change.
fn ci_passed() -> Event {
    Event::ChecksFinished {
        issue: twelve(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    }
}

/// watch#12 with pull request 57 on the branch fix/12-gaspode in review round
/// 1 by reviewer-1, once CI passed on it.
fn in_review() -> Logged {
    let mut l = working(&["w1"]);
    l.apply(pull_ready(&[("watch", "57")], &[]));
    l.apply(ci_passed());
    l.apply(started("reviewer-1", Role::Reviewer, twelve(), None));
    l.apply(Event::PullBranch {
        from_fork: false,
        issue: twelve(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "fix/12-gaspode".into(),
    });
    assert_eq!(l.w.issues[&twelve()].stage, Stage::InReview { round: 1 });
    l
}

/// watch#12 back with author-1 after round 1 blocked on its one check.
fn fixing() -> Logged {
    let mut l = in_review();
    l.apply(verdict(1, block("say which tower sent it"), vec![1]));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Fixing { round: 1 });
    l
}

/// watch#12 with arbiter-1 after round 2 blocked too.
fn arbitration() -> Logged {
    let mut l = fixing();
    l.apply(pull_ready(&[], &["it says so now"]));
    l.apply(ci_passed());
    l.apply(Event::Told {
        issue: twelve(),
        upto: 0,
    });
    l.apply(verdict(2, block("still the wrong tower"), vec![1]));
    l.apply(started("arbiter-1", Role::Arbiter, twelve(), None));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Arbitration { round: 2 });
    l
}

/// watch#12 approved after its checks passed: it is merging.
fn merging() -> Logged {
    let mut l = in_review();
    l.apply(verdict(1, Verdict::Approve, vec![]));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Merging);
    l
}

fn done() -> Logged {
    let mut l = merging();
    l.apply(Event::Merged {
        snapshot: None,
        commit: None,
        issue: twelve(),
        repo: Some(pid("watch")),
    });
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Done);
    l
}

/// What a move of watch#12 back to new must leave: no group, plan, folder,
/// agent or change; each of `running` stopped and each of `held` released; and
/// a fresh refiner once watch#13's plan frees the refining slot.
fn moves_back_to_new(case: &str, mut l: Logged, running: &[&str], held: &[&str]) {
    let effects = l.person(&move_to(twelve(), StageWord::New));
    let i = &l.w.issues[&twelve()];
    assert_eq!(
        (i.stage, &i.group, &i.plan),
        (Stage::New, &None, &None),
        "{case}"
    );
    let stops: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::StopAgent { .. }))
        .collect();
    assert_eq!(stops.len(), running.len(), "{case}: {effects:?}");
    for a in running {
        assert!(effects.contains(&stop(a)), "{case}, {a}: {effects:?}");
    }
    for f in held {
        assert!(effects.contains(&release(f)), "{case}, {f}: {effects:?}");
    }
    assert!(
        l.w.folders
            .values()
            .all(|f| f.holder.as_ref() != Some(&twelve())),
        "{case}"
    );
    assert_eq!((&i.folder, i.other_folders.len()), (&None, 0), "{case}");
    assert!(
        i.pulls.is_empty() && i.branches.is_empty() && i.closed.is_empty(),
        "{case}"
    );
    assert!(i.fix.is_empty(), "{case}");
    assert_eq!(
        (i.round, i.review_ok, i.checks_ok, i.review_waived, i.told),
        (0, false, None, false, false),
        "{case}"
    );
    assert!(!starts_on(&effects, &twelve()), "{case}: {effects:?}");
    let effects = l.apply(plan_of(watch("13")));
    assert!(
        effects.contains(&refiner_of(twelve())),
        "{case}: {effects:?}"
    );
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining, "{case}");
    let fresh =
        l.w.launch(&group(), Role::Refiner, &twelve(), None)
            .expect("a refiner's launch")
            .agent;
    assert!(!running.contains(&fresh.0.as_str()), "{case}: {fresh}");
    assert!(l.w.running(&twelve(), Role::Refiner).is_none(), "{case}");
    l.replayed();
}

#[test]
fn every_stage_with_a_plan_moves_back_to_new_and_refining_waits_for_a_slot() {
    let mut l = refining();
    let effects = l.person(&move_to(twelve(), StageWord::New));
    assert!(effects.contains(&refiner_of(watch("13"))), "{effects:?}");
    assert!(effects.contains(&stop("refiner-1")), "{effects:?}");
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::New);
    let effects = l.apply(plan_of(watch("13")));
    assert!(effects.contains(&refiner_of(twelve())), "{effects:?}");
    l.replayed();
    let cases: [(&str, Logged, &[&str], &[&str]); 5] = [
        ("ready", ready(), &[], &[]),
        ("working", working(&["w1"]), &["author-1"], &["w1"]),
        (
            "in review",
            in_review(),
            &["author-1", "reviewer-1"],
            &["w1"],
        ),
        ("fixing", fixing(), &["author-1", "reviewer-1"], &["w1"]),
        (
            "with the arbiter",
            arbitration(),
            &["author-1", "reviewer-1", "arbiter-1"],
            &["w1"],
        ),
    ];
    for (case, l, running, held) in cases {
        moves_back_to_new(case, l, running, held);
    }
}

/// What a move of watch#12 back to ready must leave: its plan and group, each
/// check waiting, round 0 and no change; each of `running` stopped, folder w1
/// released, and a fresh author placed there once author-1 has ended.
fn moves_back_to_ready(case: &str, mut l: Logged, running: &[&str]) {
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    let i = &l.w.issues[&twelve()];
    assert_eq!(
        (i.stage, &i.group),
        (Stage::Ready, &Some(group())),
        "{case}"
    );
    let checks = &i.plan.as_ref().expect("the plan is kept").checks;
    assert_eq!(checks.len(), 1, "{case}");
    assert!(
        checks.iter().all(|c| c.state == Some(CheckState::Waiting)),
        "{case}"
    );
    for a in running {
        assert!(effects.contains(&stop(a)), "{case}, {a}: {effects:?}");
    }
    assert!(effects.contains(&release("w1")), "{case}: {effects:?}");
    assert_eq!(l.w.folders[&FolderId::new("w1")].holder, None, "{case}");
    assert_eq!(i.folder, None, "{case}");
    assert!(
        i.pulls.is_empty() && i.branches.is_empty() && i.closed.is_empty(),
        "{case}"
    );
    assert!(i.fix.is_empty(), "{case}");
    assert_eq!(
        (i.round, i.review_ok, i.checks_ok, i.review_waived),
        (0, false, None, false),
        "{case}"
    );
    assert!(!starts_on(&effects, &twelve()), "{case}: {effects:?}");
    assert!(l.w.missing().start.contains(&stop("author-1")), "{case}");
    let effects = l.apply(ended("author-1"));
    assert!(
        effects.contains(&author_of(twelve(), "w1")),
        "{case}: {effects:?}"
    );
    assert!(!l.w.agents[&agent("author-1")].ended_waited_on, "{case}");
    let fresh =
        l.w.launch(
            &group(),
            Role::Author,
            &twelve(),
            Some(&FolderId::new("w1")),
        )
        .expect("an author's launch")
        .agent;
    assert!(!running.contains(&fresh.0.as_str()), "{case}: {fresh}");
    l.replayed();
}

#[test]
fn every_stage_with_an_author_moves_back_to_ready_and_a_new_author_starts_once_the_old_one_has_ended()
 {
    let cases: [(&str, Logged, &[&str]); 4] = [
        ("working", working(&["w1"]), &["author-1"]),
        ("in review", in_review(), &["author-1", "reviewer-1"]),
        ("fixing", fixing(), &["author-1", "reviewer-1"]),
        (
            "with the arbiter",
            arbitration(),
            &["author-1", "reviewer-1", "arbiter-1"],
        ),
    ];
    for (case, l, running) in cases {
        moves_back_to_ready(case, l, running);
    }
    let mut l = working(&["w1"]);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert!(!starts_on(&l.apply(synced(watch("14"), 9)), &twelve()));
    assert!(!starts_on(&l.w.missing().start, &twelve()));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    assert_eq!(l.apply(ended("author-1")), [author_of(twelve(), "w1")]);
}

/// The area guild of ui and api, one folder in each, and the group watch.
fn guild() -> Logged {
    let mut l = Logged::default();
    l.apply_all([
        Event::AreaDefined {
            area: pid("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![pid("ui"), pid("api")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        Event::ProjectAdded {
            project: pid("ui"),
            tracker: String::new(),
            name: "guild/ui".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectAdded {
            project: pid("api"),
            tracker: "fake".into(),
            name: "guild/api".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("ui-1"),
            project: pid("ui"),
            machine: MachineId::new("morpork"),
            path: "/srv/ui-1".into(),
            kind: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("api-1"),
            project: pid("api"),
            machine: MachineId::new("morpork"),
            path: "/srv/api-1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: group(),
            name: "Night watch".into(),
            projects: Vec::new(),
            areas: vec![pid("guild")],
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]);
    l
}

fn gld() -> IssueId {
    IssueId::new("guild", "GLD-12")
}

/// GLD-12 changing ui and api, with pull requests 3 in ui and 4 in api in
/// review.
fn guild_in_review() -> Logged {
    let mut l = guild();
    l.apply(synced(gld(), 1));
    l.apply(Event::PlanWritten {
        issue: gld(),
        plan: Plan {
            repos: vec![pid("ui"), pid("api")],
            ..plan()
        },
    });
    l.apply(started("author-1", Role::Author, gld(), Some("ui-1")));
    l.apply(Event::PullRequestReady {
        issue: gld(),
        pull: None,
        pulls: [(pid("ui"), "3".into()), (pid("api"), "4".into())].into(),
        replies: vec![],
        tests: None,
    });
    assert_eq!(l.w.issues[&gld()].stage, Stage::InReview { round: 1 });
    l
}

/// GLD-12 back with its author after ui's pull request merged and api's was
/// refused.
fn guild_half_merged() -> Logged {
    let mut l = guild_in_review();
    l.apply(Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    l.apply(Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: Some(vec![]),
        open: Some(vec![]),
    });
    l.apply(Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: Some(pid("ui")),
    });
    l.apply(Event::MergeRefused {
        issue: gld(),
        reason: "it conflicts with main".into(),
    });
    let i = &l.w.issues[&gld()];
    assert!(matches!(i.stage, Stage::Fixing { .. }) && i.merged.contains(&pid("ui")));
    l
}

fn named(stage: &str) -> Command {
    Command::Move {
        issue: twelve(),
        stage: stage.into(),
        guard: crate::version::Guard::FORCE,
    }
}

#[test]
fn world_moves_tests_refusals_leave_every_execution_unchanged() {
    let mut issued = merging();
    let attempt = crate::model::MergeAttempt {
        execution: 0,
        serial: 7,
        repo: pid("watch"),
        number: "57".into(),
        head: "cafe".into(),
    };
    issued.apply(Event::MergeIssued {
        issue: twelve(),
        attempt: attempt.clone(),
    });
    let mut stale = attempt;
    stale.serial += 1;
    issued.apply(Event::MergeSettled {
        issue: twelve(),
        attempt: stale,
    });
    let mut wrong = named("merge");
    if let Command::Move { guard, .. } = &mut wrong {
        guard.force = false;
        guard.expect = Some(crate::version::Version::Revision(999));
    }
    for (l, command, why) in [
        (working(&["w1"]), named("implement"), "already"),
        (refining(), named("plan"), "already"),
        (in_review(), named("review"), "already"),
        (merging(), named("merge"), "already"),
        (ready(), named("ready"), "already"),
        (working(&["w1"]), named("unknown"), "no stage"),
        (working(&["w1"]), wrong, "changed"),
        (done(), named("plan"), "is done"),
        (issued, named("plan"), "merge in flight"),
        (
            guild_half_merged(),
            move_to(gld(), StageWord::New),
            "cannot undo a merge",
        ),
    ] {
        let before = l.w.clone();
        let refused = l.refused(None, &command);
        assert!(refused.contains(why), "{command:?}: {refused}");
        assert_eq!(before, l.w);
        l.replayed();
    }
}

#[test]
fn an_unknown_issue_is_refused_and_an_agent_may_not_move_an_issue() {
    let l = working(&["w1"]);
    assert_eq!(
        l.refused(None, &move_to(watch("99"), StageWord::New)),
        "there is no issue watch#99"
    );
    let why = l.refused(Some("author-1"), &move_to(twelve(), StageWord::Ready));
    assert!(
        why.starts_with("move is a person's: author-1 is an agent"),
        "{why}"
    );
}

#[test]
fn world_moves_tests_the_view_lists_exactly_the_moves_the_command_takes() {
    let mut renamed = working(&["w1"]);
    renamed.apply(super::tests::flow_with_loop_words(
        twelve().project,
        "flow:ready",
    ));
    let mut renamed_review = in_review();
    renamed_review.apply(super::tests::flow_with_loop_words(
        twelve().project,
        "flow:ready",
    ));
    let mut custom = watch_project(&[]);
    custom.apply_all([
        Event::IssueFlowsEnabled,
        Event::Held,
        synced(twelve(), 1),
        crate::flow::tests::saved(
            &twelve(),
            serde_json::json!([
                {"name":"design"}, {"name":"build","checkout":"worktree"},
                {"name":"inspect","reviewers":["angua"]}, {"name":"land","merge":true}
            ]),
            1,
        ),
    ]);
    let author = vec!["plan", "plan-review", "review", "merge"];
    let review = vec!["plan", "plan-review", "implement", "merge"];
    let candidates = [
        "plan",
        "plan-review",
        "implement",
        "review",
        "merge",
        "design",
        "build",
        "inspect",
        "land",
        "flow:ready",
        "flow:flow:ready",
        "flow:in_review",
        "check",
        "in_review",
        "merging",
        "working",
        "flow:plan",
        "unknown",
        "new",
        "ready",
    ];
    for (l, wanted, aliases) in [
        (
            refining(),
            vec!["plan-review", "implement", "review", "merge"],
            true,
        ),
        (ready(), author.clone(), false),
        (working(&["w1"]), author.clone(), true),
        (fixing(), author, true),
        (in_review(), review.clone(), true),
        (arbitration(), review, true),
        (
            merging(),
            vec!["plan", "plan-review", "implement", "review"],
            true,
        ),
        (done(), vec![], false),
        (renamed, vec!["flow:ready", "check", "flow:in_review"], true),
        (
            renamed_review,
            vec!["flow:ready", "flow:flow:ready", "flow:in_review"],
            true,
        ),
        (custom, vec!["build", "inspect", "land"], false),
    ] {
        let w = &l.w;
        let i = &w.issues[&twelve()];
        assert_eq!(w.moves_of(i), wanted, "{:?}", i.stage);
        let view = View::new(w, &Default::default());
        let shown = view.issues.iter().find(|v| v.id == "watch#12");
        if i.stage != Stage::Done {
            let shown = shown.expect("open watch#12");
            assert_eq!(shown.moves, wanted, "{:?}", i.stage);
            let lanes: Vec<_> = wanted
                .iter()
                .filter_map(|&name| {
                    let lane = match name {
                        "plan" | "flow:ready" => StageWord::New,
                        "implement" | "build" | "flow:flow:ready" => StageWord::Ready,
                        "merge" | "land" | "flow:in_review" => StageWord::Merging,
                        "review" | "plan-review"
                            if wanted.contains(&"plan-review") && wanted.contains(&"review") =>
                        {
                            return None;
                        }
                        "review" | "plan-review" | "check" | "inspect" => StageWord::InReview,
                        _ => panic!("{name}"),
                    };
                    Some((lane, name))
                })
                .collect();
            assert_eq!(shown.board_moves().collect::<Vec<_>>(), lanes, "{wanted:?}");
        }
        for name in candidates {
            let accepted = match name {
                "new" => aliases || i.stage == Stage::Ready,
                "ready" => aliases || i.stage == Stage::New,
                _ => wanted.contains(&name),
            };
            let result = w.events(None, &named(name));
            assert_eq!(
                crate::moves::may_move(w, i, name).is_ok(),
                accepted,
                "{name} for {wanted:?}"
            );
            assert_eq!(
                result.is_ok(),
                accepted,
                "{name} for {wanted:?}: {result:?}"
            );
            if accepted && !matches!(name, "new" | "ready") {
                assert!(
                    matches!(&result.unwrap()[..],[Event::StageMoved{change,..}] if change.target == name.strip_prefix("flow:").unwrap_or(name))
                );
            }
        }
    }
    assert!(
        guild_half_merged()
            .w
            .moves_of(&guild_half_merged().w.issues[&gld()])
            .is_empty()
    );
}

fn assert_loaded(l: &Logged) {
    let w = l.replayed();
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(loaded.issues, w.issues);
    assert_eq!(loaded.steps, w.steps);
    assert_eq!(loaded.missing().start, w.missing().start);
}

#[test]
fn world_moves_tests_skips_and_rounds_survive_replay_and_reload() {
    let mut l = watch_project(&["w1"]);
    l.apply_all([
        Event::IssueFlowsEnabled,
        synced(twelve(), 1),
        started("refiner-1", Role::Refiner, twelve(), None),
    ]);
    let launch =
        l.w.launch(&group(), Role::Refiner, &twelve(), None)
            .unwrap();
    let mut pre = Logged {
        w: l.w.clone(),
        log: l.log.clone(),
    };
    assert_eq!(pre.person(&named("plan-review")), [stop("refiner-1")]);
    assert_eq!(
        pre.w.issues[&twelve()].move_wait(),
        Some("waiting for a plan")
    );
    assert_loaded(&pre);
    let effects = l.person(&named("review"));
    assert_eq!(effects, [stop("refiner-1")]);
    assert!(l.w.launch_refused(&launch).is_some());
    let event = l.log.last().unwrap();
    let encoded = serde_json::to_vec(event).unwrap();
    assert_eq!(serde_json::from_slice::<Event>(&encoded).unwrap(), *event);
    let view = View::new(&l.w, &Default::default());
    let shown = &view.issues[0];
    assert_eq!(shown.stage, "review");
    let detail = crate::text::issue(&l.w, &twelve(), &Err("offline".into())).unwrap();
    assert!(detail.contains("Skipped: plan-review, round 1"), "{detail}");
    assert!(shown.stage_text.contains("waiting for a pull request"));
    for name in ["plan", "plan-review", "implement"] {
        assert_eq!(shown.skipped[name], [1]);
        assert!(
            shown
                .stages
                .iter()
                .any(|s| s.stage == name && s.state == crate::view::StageRowState::Skipped)
        );
    }
    assert_loaded(&l);
    assert!(l.apply(ci_passed()).is_empty());
    let i = &l.w.issues[&twelve()];
    assert!(i.pulls.is_empty() && !i.review_ok && i.checks_ok.is_none());
    let mut merge = Logged {
        w: l.w.clone(),
        log: l.log.clone(),
    };
    assert!(merge.person(&named("merge")).is_empty());
    let i = &merge.w.issues[&twelve()];
    assert_eq!(i.move_wait(), Some("waiting for a pull request"));
    assert!(merge.w.merge_action(i).is_none());
    assert!(crate::moves::may_move(&merge.w, i, "plan").is_ok());
    assert_loaded(&merge);
    l.apply(ended("refiner-1"));
    assert_eq!(l.person(&named("plan")), [refiner_of(twelve())]);
    let state = || l.w.issues[&twelve()].flow.as_ref().unwrap();
    assert_eq!(state().stage_rounds["plan"], 2);
    assert_eq!(state().stage_rounds["implement"], 1);
    assert!(state().completed.is_empty());
    l.apply(plan_of(twelve()));
    let f = l.w.issues[&twelve()].flow.as_ref().unwrap();
    assert_eq!(f.stage_rounds["plan-review"], 2);
    let generation = f.review.as_ref().unwrap().generation;
    for seat in ["plan-architect", "plan-specialist"] {
        l.apply(approved("plan-review", generation, seat));
    }
    assert_eq!(
        l.w.issues[&twelve()].flow.as_ref().unwrap().stage_rounds["implement"],
        2
    );
    l.apply(pull_ready(&[("watch", "57")], &[]));
    assert_eq!(
        l.w.issues[&twelve()].flow.as_ref().unwrap().stage_rounds["review"],
        2
    );
    assert_loaded(&l);

    let mut completed = in_review();
    let previous = completed
        .w
        .steps_on(&twelve())
        .find(|s| s.stage == "implement" && !s.is_open())
        .unwrap()
        .clone();
    completed.person(&named("plan"));
    completed.person(&named("review"));
    assert_loaded(&completed);
    let replayed = completed.replayed();
    let loaded = World::from_loaded(replayed.objects(), replayed.catalog.clone());
    for w in [&replayed, &loaded] {
        assert_eq!(w.steps[&(twelve(), previous.step)], previous);
        let view = View::new(w, &Default::default());
        let shown = view.issues.iter().find(|i| i.id == "watch#12").unwrap();
        assert_eq!(shown.skipped["implement"], [2]);
        assert_eq!(shown.skipped["plan"], [2]);
        assert!(shown.stages.iter().any(|s| s.stage == "implement"
            && s.round == 2
            && s.state == crate::view::StageRowState::Skipped));
    }
}

fn approved(stage: &str, generation: u32, seat: &str) -> Event {
    Event::SeatReviewRecorded {
        issue: twelve(),
        stage: stage.into(),
        generation,
        round: 1,
        seat: seat.into(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    }
}

#[test]
fn world_moves_tests_a_return_keeps_the_other_review_and_its_results() {
    let mut l = watch_project(&["w1"]);
    l.apply_all([
        Event::IssueFlowsEnabled,
        Event::Held,
        synced(twelve(), 1),
        crate::flow::tests::saved(
            &twelve(),
            serde_json::json!([
                {"name":"plan"}, {"name":"build","checkout":"worktree"},
                {"name":"inspect","after":["build"],"reviewers":["angua"]},
                {"name":"read","after":["build"],"reviewers":["carrot"]},
                {"name":"land","after":["inspect","read"],"merge":true}
            ]),
            1,
        ),
        Event::Resumed,
        plan_of(twelve()),
        pull_ready(&[("watch", "57")], &[]),
        ci_passed(),
        started("reviewer-1", Role::Reviewer, twelve(), None),
        started("reviewer-2", Role::Reviewer, twelve(), None),
    ]);
    let i = &l.w.issues[&twelve()];
    let other = i.review_for(Some("read")).unwrap().clone();
    let generation = i.review_for(Some("inspect")).unwrap().generation;
    let vote = approved("inspect", generation, "angua");
    l.apply(vote.clone());
    let history = l.w.issues[&twelve()].reviews.clone();
    let effects = l.person(&named("inspect"));
    assert!(!effects.contains(&stop("reviewer-2")) && !effects.contains(&release("w1")));
    assert!(!l.w.before_move(&l.w.agents[&agent("reviewer-2")]));
    assert!(l.apply(vote).is_empty());
    let i = &l.w.issues[&twelve()];
    assert_eq!(i.pulls[&pid("watch")], "57");
    assert_eq!(i.review_for(Some("read")), Some(&other));
    assert_eq!(i.reviews, history);
    assert_eq!(i.flow.as_ref().unwrap().stage_rounds["inspect"], 2);
    assert_loaded(&l);
}

#[test]
fn the_reply_says_the_new_stage_and_names_each_pull_request_left_open() {
    let reply = |mut l: Logged, issue: IssueId, to: StageWord| {
        let dropped = l.w.open_pulls(&issue);
        l.person(&move_to(issue.clone(), to));
        crate::text::moved(&l.w, &issue, &dropped)
    };
    assert_eq!(
        reply(working(&["w1"]), twelve(), StageWord::Ready),
        "watch#12 is at implement, round 2, waiting to start"
    );
    assert_eq!(
        reply(in_review(), twelve(), StageWord::New),
        "watch#12 is at plan, round 2, waiting to start; the move dropped its pull request 57, which is left open on the code \
         host for you to close or reuse"
    );
    assert_eq!(
        reply(guild_in_review(), gld(), StageWord::Ready),
        "guild#GLD-12 is at implement, round 2, waiting to start; the move dropped its pull requests 3 in ui and 4 in api, which \
         are left open on the code host for you to close or reuse"
    );
    let mut l = watch_project(&["w1"]);
    l.apply(synced(twelve(), 5));
    assert_eq!(
        reply(l, twelve(), StageWord::New),
        "watch#12 is at plan, round 2"
    );
}

#[test]
fn a_move_keeps_decisions_and_settings_is_logged_replays_alike_and_starts_nothing_while_held() {
    decisions_and_settings_stay_after_a_move();
    the_move_is_in_the_log_and_a_replay_gives_the_same_world();
    a_move_is_taken_while_held_and_starts_nothing_until_resumed();
}

#[test]
fn an_agent_started_before_a_move_is_refused_and_stopped_again_and_uses_no_start() {
    an_old_refiner_whose_stop_fails_is_asked_again_while_a_fresh_one_refines();
    an_old_agent_that_ends_after_the_move_uses_no_start();
    an_old_author_is_refused_and_stopped_again_while_a_new_one_works_in_another_folder();
    an_old_reviewer_hears_no_round_and_an_old_arbiter_no_dispute();
}

fn decisions_and_settings_stay_after_a_move() {
    let mut l = working(&["w1"]);
    l.run(
        "author-1",
        &Command::Choose {
            issue: twelve(),
            question: "Which field carries the tower?".into(),
            options: vec!["a header".into(), "the body".into()],
            took: "a header".into(),
            why: "the clacks read headers".into(),
            cost: Some("low".into()),
        },
    );
    l.apply(Event::SettingSet {
        scope: Scope::Task(twelve()),
        role: None,
        key: "starts".into(),
        value: Value::Number(5),
        by: "person".into(),
    });
    let decisions = l.w.decisions.clone();
    l.person(&move_to(twelve(), StageWord::New));
    let i = &l.w.issues[&twelve()];
    assert_eq!(i.stage, Stage::New);
    assert!(i.fix.is_empty(), "its fix points go: {:?}", i.fix);
    assert_eq!(l.w.decisions, decisions);
    assert_eq!(l.w.setting_number(&twelve(), None, "starts"), 5);
    l.replayed();
}

fn an_old_refiner_whose_stop_fails_is_asked_again_while_a_fresh_one_refines() {
    let mut l = watch_project(&["w1"]);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    let effects = l.person(&move_to(twelve(), StageWord::New));
    assert!(effects.contains(&stop("refiner-1")), "{effects:?}");
    assert!(effects.contains(&refiner_of(twelve())), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    let missing = l.w.missing();
    assert!(missing.start.contains(&stop("refiner-1")), "{missing:?}");
    assert!(missing.start.contains(&refiner_of(twelve())), "{missing:?}");
    l.apply(started("refiner-2", Role::Refiner, twelve(), None));
    assert_eq!(l.w.missing().start, [stop("refiner-1")]);
    assert_eq!(l.replayed().missing().start, [stop("refiner-1")]);
    assert_eq!(
        l.w.running(&twelve(), Role::Refiner).map(|a| a.id.clone()),
        Some(agent("refiner-2"))
    );
    let old = &l.w.agents[&agent("refiner-1")];
    assert!(!l.w.waiting_on(old), "it is not reminded");
    assert!(l.w.waiting_on(&l.w.agents[&agent("refiner-2")]));
    let planned = Command::Plan {
        issue: twelve(),
        plan: plan(),
    };
    let why = l.refused(Some("refiner-1"), &planned);
    assert!(
        why.contains("a person moved watch#12 to plan after refiner-1 started")
            && why.contains("refiner-2 is working on it now"),
        "{why}"
    );
    let chose = Command::Choose {
        issue: twelve(),
        question: "Which tower?".into(),
        options: vec!["Hub".into(), "Genua".into()],
        took: "Hub".into(),
        why: "it is nearer".into(),
        cost: Some("low".into()),
    };
    let why = l.refused(Some("refiner-1"), &chose);
    assert!(why.contains("a person moved watch#12 to plan"), "{why}");
    let set = Command::Set {
        guard: crate::version::Guard::FORCE,
        target: crate::settings::Target::Issue(twelve()),
        role: None,
        key: "model".into(),
        value: "opus".into(),
    };
    let why = l.refused(Some("refiner-1"), &set);
    assert!(why.contains("a person moved watch#12 to plan"), "{why}");
    l.run(
        "refiner-2",
        &Command::Note {
            issue: twelve(),
            id: "0193a1b2-7c3d-4e4f-8a5b-000000000123".into(),
            kind: "result".into(),
            text: "Name the tower in the header".into(),
            replaces: None,
            step: None,
        },
    );
    l.run("refiner-2", &planned);
    let review = l.w.issues[&twelve()].active_review().unwrap();
    assert_eq!(review.stage, "plan-review");
    let generation = review.generation;
    for seat in ["plan-architect", "plan-specialist"] {
        l.apply(approved("plan-review", generation, seat));
    }
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Working);
}

fn an_old_author_is_refused_and_stopped_again_while_a_new_one_works_in_another_folder() {
    let mut l = working(&["w1", "w2"]);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(effects.contains(&stop("author-1")), "{effects:?}");
    assert!(effects.contains(&release("w1")), "{effects:?}");
    assert!(effects.contains(&author_of(twelve(), "w2")), "{effects:?}");
    l.apply(started("author-2", Role::Author, twelve(), Some("w2")));
    assert_eq!(l.w.folders[&FolderId::new("w1")].holder, None);
    let ready = Command::Ready {
        issue: twelve(),
        pull: Some("58".into()),
        pulls: Default::default(),
        replies: vec![],
    };
    let why = l.refused(Some("author-1"), &ready);
    assert!(
        why.contains("a person moved watch#12 to implement after author-1 started")
            && why.contains("author-2 is working on it now"),
        "{why}"
    );
    for w in [&l.w, &l.replayed()] {
        let start = w.missing().start;
        assert!(start.contains(&stop("author-1")), "{start:?}");
        assert!(!starts_on(&start, &twelve()), "{start:?}");
        assert_eq!(
            w.running(&twelve(), Role::Author).map(|a| a.id.clone()),
            Some(agent("author-2"))
        );
    }
    l.run("author-2", &ready);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::InReview { round: 1 });
}

fn an_old_reviewer_hears_no_round_and_an_old_arbiter_no_dispute() {
    let mut l = arbitration();
    l.person(&move_to(twelve(), StageWord::Ready));
    l.apply(ended("author-1"));
    l.apply(started("author-2", Role::Author, twelve(), Some("w1")));
    l.apply(pull_ready(&[("watch", "61")], &[]));
    let effects = l.apply(ci_passed());
    assert!(effects.contains(&Effect::StartReview {
        issue: twelve(),
        round: 1
    }));
    assert!(l.w.running(&twelve(), Role::Reviewer).is_none());
    let review = Command::Review {
        issue: twelve(),
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
    };
    let why = l.refused(Some("reviewer-1"), &review);
    assert!(
        why.contains("a person moved watch#12 to implement"),
        "{why}"
    );
    l.apply(started("reviewer-2", Role::Reviewer, twelve(), None));
    let rev = l.w.issues[&twelve()].active_review().unwrap().clone();
    let effects = l.apply_all(rev.seats.iter().map(|seat| Event::SeatReviewRecorded {
        issue: twelve(),
        stage: rev.stage.clone(),
        generation: rev.generation,
        round: rev.round,
        seat: seat.clone(),
        agent: Some(agent("reviewer-2")),
        verdict: block("no tower"),
        failed: vec![1],
        open: vec![],
        dispute: true,
        report: None,
    }));
    let arbiter = Effect::StartAgent {
        group: group(),
        role: Role::Arbiter,
        issue: twelve(),
        folder: None,
    };
    assert!(effects.contains(&arbiter), "{effects:?}");
    let rule = Command::Rule {
        issue: twelve(),
        approve: true,
        reason: "good enough".into(),
        question: None,
    };
    let why = l.refused(Some("arbiter-1"), &rule);
    assert!(
        why.contains("a person moved watch#12 to implement"),
        "{why}"
    );
    let start = l.w.missing().start;
    for old in ["reviewer-1", "arbiter-1"] {
        assert!(start.contains(&stop(old)), "{old}: {start:?}");
    }
}

fn an_old_agent_that_ends_after_the_move_uses_no_start() {
    let mut l = watch_project(&["w1"]);
    l.apply(Event::SettingSet {
        scope: Scope::Project(pid("watch")),
        role: None,
        key: "starts".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    l.person(&move_to(twelve(), StageWord::New));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    l.apply(ended("refiner-1"));
    assert!(!l.w.agents[&agent("refiner-1")].ended_waited_on);
    let missing = l.w.missing();
    assert_eq!(missing.start, [refiner_of(twelve())]);
    assert!(missing.given_up.is_empty(), "{missing:?}");
}

fn a_move_is_taken_while_held_and_starts_nothing_until_resumed() {
    let mut l = working(&["w1", "w2"]);
    l.apply(Event::Held);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(effects.contains(&stop("author-1")), "{effects:?}");
    assert!(effects.contains(&release("w1")), "{effects:?}");
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    let start = l.w.missing().start;
    assert!(start.contains(&stop("author-1")), "{start:?}");
    assert!(!starts_on(&start, &twelve()), "{start:?}");
    let effects = l.apply(Event::Resumed);
    assert!(effects.contains(&author_of(twelve(), "w2")), "{effects:?}");
}

fn the_move_is_in_the_log_and_a_replay_gives_the_same_world() {
    let mut l = in_review();
    l.person(&move_to(twelve(), StageWord::New));
    assert!(matches!(l.log.last(),Some(Event::StageMoved{change,..}) if change.target=="plan"));
    let mut legacy = in_review();
    let before = legacy.w.issues[&twelve()].clone();
    for stage in ["Deploying", "Verifying"] {
        let event = serde_json::from_value(serde_json::json!({
            "Moved": {"issue": twelve(), "stage": stage}
        }))
        .unwrap();
        assert!(legacy.apply(event).is_empty(), "{stage}");
        assert_eq!(legacy.w.issues[&twelve()], before, "{stage}");
    }
    legacy.apply(Event::Moved {
        issue: twelve(),
        stage: Stage::New,
    });
    assert!(legacy.replayed().issues[&twelve()].moved.is_some());
    let w = l.replayed();
    assert_eq!(w.issues[&twelve()].stage, Stage::New);
    assert!(w.issues[&twelve()].move_serial().is_some());
    let timed: Vec<(u64, &Event)> = (1_000..).zip(&l.log).collect();
    let (at, _) = World::default().replay_at(timed.iter().copied());
    let mut live = World::default();
    for (ms, e) in &timed {
        live.apply_at(*ms, e);
    }
    assert_eq!(at, live);
}

#[path = "objects_tests.rs"]
mod objects;

#[path = "claims_tests.rs"]
mod claims;
