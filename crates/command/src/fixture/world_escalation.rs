use crate::command::Commands as _;
use std::collections::BTreeMap;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentSpec;
use temet_work_model::model::AgentState;
use temet_work_model::model::Check;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::settings::Choice;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Takes;
use temet_work_model::settings::Value;
use temet_work_world::world::World;

pub fn watch44() -> IssueId {
    IssueId::new("ankh", "44")
}

pub fn group() -> GroupId {
    GroupId::new("watch")
}

/// An agent as the machine file names it: its id, runtime, model and effort,
/// and the agent it escalates to.
pub fn spec(id: &str, runtime: &str, model: &str, effort: Option<&str>) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: runtime.into(),
        model: model.into(),
        effort: effort.map(Into::into),
        escalate_to: None,
    }
}

pub fn runs(
    runtime: &str,
    model: &str,
    effort: Option<&str>,
) -> (Option<String>, Option<String>, Option<String>) {
    (
        Some(runtime.into()),
        Some(model.into()),
        effort.map(Into::into),
    )
}

pub fn escalating(mut from: AgentSpec, to: AgentSpec) -> AgentSpec {
    from.escalate_to = Some(Box::new(to));
    from
}

/// A build of stand-in runtimes: alpha takes opus, sonnet and haiku with an
/// effort from low to max; beta any gpt- model with one from minimal to xhigh;
/// gamma any model and no effort.
pub fn catalog() -> BTreeMap<String, Choice> {
    let takes = |models: &[&str], efforts: &[&str]| Takes {
        models: models.iter().map(ToString::to_string).collect(),
        efforts: efforts.iter().map(ToString::to_string).collect(),
        permissions: Vec::new(),
    };
    [(
        "runtime".to_string(),
        Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into(), "gamma".into()],
            default: Some("alpha".into()),
            takes: [
                (
                    "alpha".to_string(),
                    takes(
                        &["opus", "sonnet", "haiku"],
                        &["low", "medium", "high", "xhigh", "max"],
                    ),
                ),
                (
                    "beta".to_string(),
                    takes(&["gpt-*"], &["minimal", "low", "medium", "high", "xhigh"]),
                ),
                ("gamma".to_string(), takes(&[], &[])),
            ]
            .into(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    )]
    .into()
}

/// A world and every event applied to it, in order, so a test can replay them.
pub struct Run {
    pub w: World,
    pub log: Vec<Event>,
    authors: u32,
}

impl Run {
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let out = self.w.apply(&event);
        self.log.push(event);
        out
    }

    /// Runs `command` as `by`, applying the events it becomes.
    pub fn command(&mut self, by: &str, command: &Command) -> Result<Vec<Effect>, String> {
        let events = self.w.events(Some(&AgentId::new(by)), command)?;
        Ok(events.into_iter().flat_map(|e| self.apply(e)).collect())
    }

    /// What the author of ankh#44 runs now.
    pub fn author(&self) -> (Option<String>, Option<String>, Option<String>) {
        let c = self.w.chosen(&group(), Role::Author, Some(&watch44()));
        (c.runtime, c.model, c.effort)
    }

    /// What a fresh author of ankh#44 would be started as.
    pub fn brief(&self) -> (Option<String>, Option<String>, Option<String>) {
        let b = self
            .w
            .launch(&group(), Role::Author, &watch44(), None)
            .expect("known")
            .brief;
        (b.runtime, b.model, b.effort)
    }

    /// Starts a fresh author on ankh#44 and returns its id.
    pub fn start_author(&mut self) -> AgentId {
        self.authors += 1;
        let agent = AgentId::new(format!("author-{}", self.authors));
        self.apply(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: agent.clone(),
            group: group(),
            role: Role::Author,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: Some(FolderId::new("yard")),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        agent
    }

    pub fn end(&mut self, agent: &AgentId) {
        self.apply(Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        });
    }

    /// The author's ready, then a reviewer's block of the round it starts.
    pub fn block(&mut self) -> Vec<Effect> {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        let round = self.w.issues[&watch44()].round;
        self.apply(Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: watch44(),
            round,
            verdict: Verdict::Block {
                points: vec!["the clock still strikes twelve".into()],
            },
            failed: None,
            open: None,
        })
    }

    /// The author's ready, then CI failing on the round it starts.
    pub fn ci_fails(&mut self) -> Vec<Effect> {
        self.apply(Event::PullRequestReady {
            issue: watch44(),
            pull: Some("7".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        self.apply(Event::ChecksFinished {
            issue: watch44(),
            passed: false,
            failing: Vec::new(),
            on_main: Vec::new(),
        })
    }

    pub fn set(&mut self, scope: Scope, key: &str, value: &str, by: &str) {
        self.apply(Event::SettingSet {
            scope,
            role: None,
            key: key.into(),
            value: Value::Text(value.into()),
            by: by.into(),
        });
    }

    /// Puts `values` in the author's stage of the project's stage file.
    pub fn set_stage(&mut self, values: &str) {
        let stage = "name = \"implement\"";
        self.set(
            Scope::Project(ProjectId::new("ankh")),
            crate::flow::FLOW_SETTING,
            &crate::flow::DEFAULT_FLOW.replace(stage, &format!("{stage}\n{values}")),
            "file",
        );
    }
}

/// ankh#44 being refined by refiner-1 in group watch, whose author is `author`,
/// with up to 9 review rounds so no arbiter rules before a test is done.
pub fn refining(author: AgentSpec) -> Run {
    let mut run = Run {
        w: World {
            catalog: catalog(),
            ..World::default()
        },
        log: Vec::new(),
        authors: 0,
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
            agents: [(Role::Author, author)].into(),
        },
        Event::SettingSet {
            scope: Scope::Project(ankh),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(9),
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
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("refiner-1"),
            group: group(),
            role: Role::Refiner,
            issue: Some(watch44()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
    ] {
        run.apply(event);
    }
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Refining);
    run
}

/// ankh#44's plan, with `settings`.
pub fn plan(settings: &[(&str, &str)]) -> Command {
    Command::Plan {
        issue: watch44(),
        plan: Plan {
            checks: vec![Check::new(
                "the clock strikes thirteen",
                "listening at midnight",
            )],
            repos: Vec::new(),
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), Value::Text(v.to_string())))
                .collect(),
            ..Default::default()
        },
    }
}

/// ankh#44 planned with `settings` and worked on by author-1.
pub fn worked(author: AgentSpec, settings: &[(&str, &str)]) -> Run {
    let mut run = refining(author);
    run.command("refiner-1", &plan(settings)).expect("accepted");
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Working);
    run.start_author();
    run
}

/// The author of the ladder most tests climb: alpha sonnet at low, which
/// escalates to beta's gpt-5 at high.
pub fn climber() -> AgentSpec {
    escalating(
        spec("coder", "alpha", "sonnet", Some("low")),
        spec("deep", "beta", "gpt-5", Some("high")),
    )
}

/// The steps ankh#44's author takes from here, one for each send-back a judge
/// makes, until the ladder ends.
pub fn climb(run: &mut Run) -> Vec<String> {
    let mut steps = Vec::new();
    while let Some(step) = run.w.escalation(&watch44(), 1, "arbiter ruling", true) {
        assert!(steps.len() < 5, "the ladder has no end: {steps:?}");
        steps.push(match (&step.agent, &step.effort) {
            (Some(agent), _) => format!("agent {}", agent.id),
            (None, effort) => format!("effort {}", effort.as_deref().unwrap_or("none")),
        });
        let issue = run.w.issues.get_mut(&watch44()).expect("known");
        issue.escalations.push(step);
    }
    steps
}
