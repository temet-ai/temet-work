use crate::command::Commands as _;
use std::collections::BTreeMap;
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
use temet_work_model::model::AgentSpec;
use temet_work_model::model::Check;
use temet_work_model::model::Decision;
use temet_work_model::model::DecisionKind;
use temet_work_model::model::Outcome;
use temet_work_model::model::Plan;
use temet_work_model::model::Review;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_world::world::World;

pub fn watch44() -> IssueId {
    IssueId::new("ankh", "44")
}

pub fn group() -> GroupId {
    GroupId::new("watch")
}

pub fn spec(id: &str, model: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: "alpha".into(),
        model: model.into(),
        effort: None,
        escalate_to: None,
    }
}

/// ankh#44, planned and worked on by author-1, in a group whose reviewer runs
/// as `vimes` and whose arbiter runs as `vetinari`, both on alpha's sonnet.
pub struct Run {
    pub w: World,
    reviewers: u32,
    decisions: u64,
}

impl Run {
    /// With `rounds` review rounds before the arbiter rules.
    pub fn new(rounds: u64) -> Self {
        let mut run = Run {
            w: World::default(),
            reviewers: 0,
            decisions: 0,
        };
        let ankh = ProjectId::new("ankh");
        for event in [
            Event::ProjectAdded {
                project: ankh.clone(),
                tracker: "t".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("yard"),
                project: ankh.clone(),
                machine: MachineId::new("morpork"),
                path: "/srv/yard".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: group(),
                name: "Night watch".into(),
                projects: vec![ankh.clone()],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: [
                    (Role::Author, spec("coder", "sonnet")),
                    (Role::Reviewer, spec("vimes", "sonnet")),
                    (Role::Arbiter, spec("vetinari", "sonnet")),
                ]
                .into(),
            },
            Event::SettingSet {
                scope: Scope::Project(ankh),
                role: None,
                key: "review_rounds".into(),
                value: Value::Number(rounds),
                by: "file".into(),
            },
            Event::IssueSynced {
                labels: None,
                issue: watch44(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
        ] {
            run.apply(event);
        }
        run.start("refiner-1", Role::Refiner, None);
        let plan = Command::Plan {
            issue: watch44(),
            plan: Plan {
                checks: vec![Check::new("the clock strikes thirteen", "listening")],
                repos: Vec::new(),
                settings: BTreeMap::new(),
                ..Default::default()
            },
        };
        let events = run
            .w
            .events(Some(&AgentId::new("refiner-1")), &plan)
            .expect("accepted");
        for e in events {
            run.apply(e);
        }
        assert_eq!(run.w.issues[&watch44()].stage, Stage::Working);
        run.start("author-1", Role::Author, Some("sonnet"));
        run
    }

    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        self.w.apply(&event)
    }

    pub fn start(&mut self, id: &str, role: Role, model: Option<&str>) {
        self.apply(Event::AgentStarted {
            agent: AgentId::new(id),
            group: group(),
            role,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: model.map(Into::into),
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
    }

    /// The author's ready, which starts the next round.
    pub fn ready(&mut self) -> u8 {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.w.issues[&watch44()].round
    }

    /// The author's ready, then the verdict of the round it starts, by a
    /// reviewer on sonnet.
    pub fn review(&mut self, approve: bool) {
        if self.w.running(&watch44(), Role::Reviewer).is_none() {
            self.reviewers += 1;
            let id = format!("reviewer-{}", self.reviewers);
            self.start(&id, Role::Reviewer, Some("sonnet"));
        }
        let round = self.ready();
        self.verdict(round, approve);
    }

    pub fn verdict(&mut self, round: u8, approve: bool) {
        let verdict = if approve {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["the clock still strikes twelve".into()],
            }
        };
        self.apply(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: watch44(),
            round,
            verdict,
            failed: None,
            open: None,
        });
    }

    pub fn checks(&mut self, passed: bool) {
        self.apply(Event::ChecksFinished {
            issue: watch44(),
            passed,
            failing: Vec::new(),
            on_main: Vec::new(),
        });
    }

    /// The arbiter's ruling, or a person's.
    pub fn rule(&mut self, by: &str, approve: bool) -> DecisionId {
        self.decisions += 1;
        let id = DecisionId(self.decisions);
        self.apply(Event::DecisionMade {
            decision: Decision {
                id,
                issue: watch44(),
                by: AgentId::new(by),
                kind: DecisionKind::Ruling { approve },
                question: "Is the clock mended?".into(),
                options: vec!["merge".into(), "fix first".into()],
                chosen: if approve { 0 } else { 1 },
                reason: "it strikes thirteen".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        });
        id
    }

    /// Takes the issue to the arbiter and has `vetinari` rule.
    pub fn arbitrated(&mut self, approve: bool) -> DecisionId {
        self.start("arbiter-1", Role::Arbiter, Some("sonnet"));
        self.rule("arbiter-1", approve)
    }

    pub fn overturn(&mut self, decision: DecisionId) {
        let to = 1 - self.w.decisions[&decision].chosen;
        self.apply(Event::DecisionOverturned {
            decision,
            to,
            reason: "the hands are stuck".into(),
            by: "person".into(),
        });
    }

    pub fn merge(&mut self) {
        assert_eq!(self.w.issues[&watch44()].stage, Stage::Merging);
        self.apply(Event::Merged {
            snapshot: None,
            commit: None,
            issue: watch44(),
            repo: None,
        });
        assert_eq!(self.w.issues[&watch44()].stage, Stage::Done);
    }

    pub fn reviews(&self) -> Vec<Option<Outcome>> {
        self.w.issues[&watch44()]
            .reviews
            .iter()
            .map(|r| r.outcome)
            .collect()
    }

    pub fn review_at(&self, at: usize) -> &Review {
        &self.w.issues[&watch44()].reviews[at]
    }

    /// The issue's count of `outcome` for `role` run as `ran_as`.
    pub fn count(&self, role: Role, ran_as: Option<&str>, outcome: Outcome) -> u64 {
        self.w.issues[&watch44()]
            .outcomes
            .iter()
            .filter(|c| c.role == role && c.ran_as.as_deref() == ran_as && c.outcome == outcome)
            .map(|c| c.count)
            .sum()
    }

    /// Every count the issue holds, as (role, agent, outcome, count).
    pub fn counts(&self) -> Vec<(Role, Option<String>, Outcome, u64)> {
        self.w.issues[&watch44()]
            .outcomes
            .iter()
            .map(|c| (c.role, c.ran_as.clone(), c.outcome, c.count))
            .collect()
    }
}
