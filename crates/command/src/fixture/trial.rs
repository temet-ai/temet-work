use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::DecisionId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::ids::RuleId;
use temet_work_model::model::AgentState;
use temet_work_model::model::Decision;
use temet_work_model::model::DecisionKind;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::model::Rule;
use temet_work_model::model::RuleState;
use temet_work_model::model::Stage;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_model::trial::TRIAL_ISSUES;
use temet_work_world::world::World;

pub const RULE: &str = "Lock the gate at night. Prefer: the iron bar. Why: Nobby forgot it";

pub fn id(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

pub fn watch(key: &str) -> IssueId {
    id("watch", key)
}

/// The group that takes `project`'s issues: core takes watch, night takes ankh.
pub fn group_of(project: &str) -> GroupId {
    GroupId::new(if project == "watch" { "core" } else { "night" })
}

/// A world and every event applied to it, in order, so a test can replay them.
pub struct Run {
    pub w: World,
    pub log: Vec<Event>,
    agents: u32,
}

impl Run {
    /// Two groups, core on watch and night on ankh, each with one work folder,
    /// and trials of `n` issues.
    pub fn new(n: u64) -> Self {
        let mut run = Self {
            w: World::default(),
            log: Vec::new(),
            agents: 0,
        };
        for (group, project) in [("core", "watch"), ("night", "ankh")] {
            run.apply(Event::GroupCreated {
                group: GroupId::new(group),
                name: format!("The {group} watch"),
                projects: vec![ProjectId::new(project)],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 10,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            });
            run.apply(Event::FolderAdded {
                folder: FolderId::new(project),
                project: ProjectId::new(project),
                machine: MachineId::new("morpork"),
                path: format!("/srv/{project}"),
                kind: Default::default(),
            });
        }
        run.apply(Event::SettingSet {
            scope: Scope::Global,
            role: None,
            key: TRIAL_ISSUES.into(),
            value: Value::Number(n),
            by: "person".into(),
        });
        run
    }

    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let out = self.w.apply(&event);
        self.log.push(event);
        out
    }

    /// Runs `command` as a person, applying the events it becomes.
    pub fn person(&mut self, command: &Command) -> Result<Vec<Event>, String> {
        let events = self.w.events(None, command)?;
        for e in &events {
            self.apply(e.clone());
        }
        Ok(events)
    }

    pub fn sync(&mut self, issue: &IssueId, closed: bool) {
        self.apply(Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("Mend the gate, part {}", issue.key),
            milestone: None,
            depends_on: Vec::new(),
            order: issue.key.parse().unwrap_or(0),
            from_outside: false,
            closed,
        });
    }

    /// Starts an agent of `role` on `issue` for its project's group.
    pub fn start(&mut self, role: Role, issue: &IssueId) -> AgentId {
        self.start_for(role, issue, group_of(&issue.project.0))
    }

    /// Starts an agent of `role` on `issue` for `group`, as its logged start
    /// names it.
    pub fn start_for(&mut self, role: Role, issue: &IssueId, group: GroupId) -> AgentId {
        self.agents += 1;
        let agent = AgentId::new(format!("{}-{}", role.name(), self.agents));
        let folder = (role == Role::Author)
            .then(|| self.w.issues[issue].folder.clone())
            .flatten();
        self.apply(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: agent.clone(),
            group,
            role,
            issue: Some(issue.clone()),
            machine: MachineId::new("morpork"),
            folder,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        agent
    }

    /// A decision on `issue` by `by`, then a person's overturn of it when
    /// `overturned`. Returns its id.
    pub fn decide(&mut self, issue: &IssueId, by: &AgentId, overturned: bool) -> DecisionId {
        let n = DecisionId(self.w.decisions.len() as u64 + 1);
        self.apply(Event::DecisionMade {
            decision: Decision {
                id: n,
                issue: issue.clone(),
                by: by.clone(),
                kind: DecisionKind::Choice,
                question: "Which bar locks the gate?".into(),
                options: vec!["the iron bar".into(), "the wooden bar".into()],
                chosen: 1,
                reason: "it was nearer".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        if overturned {
            self.overturn(n);
        }
        n
    }

    pub fn overturn(&mut self, decision: DecisionId) {
        self.apply(Event::DecisionOverturned {
            decision,
            to: 0,
            reason: "Nobby forgot it".into(),
            by: "person".into(),
        });
    }

    /// Takes `issue` from its refiner's start to its merge, with `overturns`
    /// decisions overturned, `blocks` review rounds blocked, and, when
    /// `ci_again`, a failed check reviewed again in the same round.
    pub fn through(&mut self, issue: &IssueId, overturns: usize, blocks: u8, ci_again: bool) {
        let refiner = self.start(Role::Refiner, issue);
        self.finish(issue, refiner, overturns, blocks, ci_again);
    }

    /// As [`Run::through`], for an issue whose refiner has started.
    pub fn finish(
        &mut self,
        issue: &IssueId,
        refiner: AgentId,
        overturns: usize,
        blocks: u8,
        ci_again: bool,
    ) {
        for _ in 0..overturns {
            self.decide(issue, &refiner, true);
        }
        self.apply(Event::PlanWritten {
            issue: issue.clone(),
            plan: Plan::default(),
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Working, "{issue} placed");
        let author = self.start(Role::Author, issue);
        let ready = |issue: &IssueId| Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(format!("7{}", issue.key)),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        };
        let verdict = |round: u8, approve: bool| Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue.clone(),
            round,
            verdict: if approve {
                Verdict::Approve
            } else {
                Verdict::Block {
                    points: vec!["the gate swings open at midnight".into()],
                }
            },
            failed: None,
            open: None,
        };
        let checks = |passed: bool| Event::ChecksFinished {
            issue: issue.clone(),
            passed,
            failing: Vec::new(),
            on_main: Vec::new(),
        };
        self.apply(ready(issue));
        for round in 1..=blocks {
            self.apply(verdict(round, false));
            self.apply(ready(issue));
        }
        let last = blocks + 1;
        self.apply(verdict(last, true));
        if ci_again {
            self.apply(checks(false));
            self.apply(ready(issue));
            self.apply(verdict(last, true));
        }
        self.apply(checks(true));
        assert_eq!(
            self.w.issues[issue].stage,
            Stage::Merging,
            "{issue} merging"
        );
        self.apply(Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue.clone(),
            repo: None,
        });
        assert_eq!(self.w.issues[issue].stage, Stage::Done, "{issue} done");
        for agent in [refiner, author] {
            self.apply(Event::AgentChanged {
                agent,
                state: AgentState::Ended,
                lost: false,
            });
        }
    }

    /// Syncs `issue` and takes it to its merge, as [`Run::through`].
    pub fn merged(&mut self, issue: &IssueId, overturns: usize, blocks: u8) {
        self.sync(issue, false);
        self.through(issue, overturns, blocks, false);
    }

    /// A rule proposed from a decision on `issue`, as an overturn proposes it.
    pub fn propose(&mut self, rule: u64, issue: &IssueId) {
        let by = AgentId::new("refiner-1");
        let decision = self.decide(issue, &by, true);
        self.apply(Event::RuleProposed {
            rule: Rule {
                id: RuleId(rule),
                text: RULE.into(),
                decision,
                issue: issue.clone(),
                decided_by: by,
                overturned_by: "person".into(),
                state: RuleState::Proposed,
                trial: None,
            },
        });
    }

    pub fn trial(&mut self, rule: u64) -> Result<Vec<Event>, String> {
        self.person(&Command::Trial { rule: RuleId(rule) })
    }

    pub fn state(&self, rule: u64) -> RuleState {
        self.w.rules[&RuleId(rule)].state
    }

    /// The task a fresh agent of `role` on `issue` would be briefed with.
    pub fn brief(&self, role: Role, issue: &IssueId) -> String {
        self.w
            .launch(&group_of(&issue.project.0), role, issue, None)
            .expect("known")
            .brief
            .task
    }

    /// Applies each trial end that is due, as the host does after a batch.
    pub fn end_trials(&mut self) -> Vec<Event> {
        let due = self.w.trial_events();
        for e in &due {
            self.apply(e.clone());
        }
        due
    }
}

/// Two issues merged in core, each with one overturn and two review rounds,
/// and the rule proposed from watch#1, with trials of two issues.
pub fn before() -> Run {
    let mut run = Run::new(2);
    run.merged(&watch("1"), 1, 1);
    run.merged(&watch("2"), 1, 1);
    run.propose(1, &watch("1"));
    run
}
