use std::sync::{Arc, Mutex};
pub(crate) use temet_work_command::fixture::setup::{DEFAULT_HEAD, synced};

use super::*;
use crate::corpus::{self, Half, Side, Subject};
use crate::host::Host;
use crate::ids::{AgentId, GroupId};
use crate::launch::Program;
use crate::{IssueText, Part};
const ISSUE_TEXT: &str = "The Watch needs a new clock";

/// Turns a start into a program and the program into an agent's start, as the
/// harness and runner parts do, with the effort the brief named; answers the
/// issue's text; and keeps what it was asked.
struct Starter {
    asked: Arc<Mutex<Vec<Effect>>>,
    tasks: Arc<Mutex<Vec<String>>>,
}

impl Part for Starter {
    fn id(&self) -> &'static str {
        "starter"
    }

    fn issue_text(&self, _: &World, _: &IssueId) -> Option<Result<IssueText, String>> {
        Some(Ok(IssueText {
            meta: None,
            from: "the last sync".into(),
            text: ISSUE_TEXT.into(),
        }))
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, _: u64) -> Outcome {
        match effect {
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => {
                let Some(launch) = world.launch(group, *role, issue, folder.as_ref()) else {
                    return Outcome::Failed("unknown issue".into());
                };
                self.tasks
                    .lock()
                    .expect("lock")
                    .push(launch.brief.task.clone());
                Outcome::Done {
                    events: vec![],
                    effects: vec![Effect::Run {
                        launch: Box::new(launch),
                        runtime: "night".into(),
                        program: Program {
                            argv: vec!["agent".into()],
                            env: vec![
                                ("NIGHT_CONFIG_DIR".into(), "/home/vimes/.night-watch".into()),
                                (crate::launch::SECRET_VAR.into(), "hidden".into()),
                            ],
                        },
                        before: None,
                        resume: None,
                    }],
                }
            }
            Effect::Run { launch, .. } => Outcome::Done {
                events: vec![Event::AgentStarted {
                    agent: launch.agent.clone(),
                    group: launch.group.clone(),
                    role: launch.brief.role,
                    issue: launch.brief.issue.clone(),
                    machine: launch.machine.clone(),
                    folder: launch.folder.clone(),
                    fresh: None,
                    secret_digest: None,
                    runtime: Some("night".into()),
                    model: None,
                    session_id: None,
                    effort: Some("high".into()),
                    brief: None,
                    base: None,
                    issue_text: None,
                }],
                effects: vec![],
            },
            Effect::ReadCorpus { .. } => {
                self.asked.lock().expect("lock").push(effect.clone());
                Outcome::done()
            }
            _ => Outcome::NotMine,
        }
    }
}

type Captured<T> = Arc<Mutex<Vec<T>>>;

fn host() -> (Host, Captured<Effect>, Captured<String>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let tasks = Arc::new(Mutex::new(Vec::new()));
    let part = Starter {
        asked: asked.clone(),
        tasks: tasks.clone(),
    };
    let mut h = Host::new(World::default(), vec![Box::new(part)]);
    for e in [
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![],
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: DEFAULT_HEAD.into(),
            text: None,
            briefs: Default::default(),
        },
    ] {
        h.handle(0, e).expect("setup");
    }
    (h, asked, tasks)
}

#[test]
fn an_agent_start_keeps_its_brief_base_and_issue_text() {
    let (mut h, asked, tasks) = host();
    h.handle(1, synced("1")).expect("handle");
    let agent = &h.world().agents[&AgentId::new("refiner-1")];
    let task = tasks.lock().expect("lock")[0].clone();
    assert_eq!(agent.brief, Some(records::text_key(&task)));
    let spans_key = records::spans_key(&records::text_key(&task));
    assert!(
        h.world()
            .text_mark(&ProjectId::new("ankh"), &spans_key)
            .is_some()
    );
    assert_eq!(agent.issue_text, Some(records::text_key(ISSUE_TEXT)));
    assert_eq!(agent.base.as_deref(), Some(DEFAULT_HEAD));
    assert_eq!(agent.effort.as_deref(), Some("high"));
    assert_eq!(agent.runtime.as_deref(), Some("night"));
    let put = h.take_batch().changes.put;
    for text in [task.as_str(), ISSUE_TEXT] {
        let key = ObjectKey::Text(ProjectId::new("ankh"), records::text_key(text));
        assert!(
            matches!(put.get(&key), Some(Object::Text(t)) if t.text.as_deref() == Some(text)),
            "{text}"
        );
    }
    let Some(Object::Text(kept)) = put.get(&ObjectKey::Text(ProjectId::new("ankh"), spans_key))
    else {
        panic!("no spans text");
    };
    let spans: Vec<crate::variants::Span> =
        serde_json::from_str(kept.text.as_deref().unwrap_or_default()).expect("spans");
    assert!(spans.iter().any(|s| s.passage == "end"), "{spans:?}");
    assert_eq!(crate::variants::spans_refused(&task, &spans), Ok(()));
    let asked = asked.lock().expect("lock");
    let [Effect::ReadCorpus { ask }] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!(
        ask.subject,
        Subject::Agent {
            agent: AgentId::new("refiner-1")
        }
    );
    assert_eq!(ask.base.as_deref(), Some(DEFAULT_HEAD));
    assert_eq!(
        ask.env,
        vec![(
            "NIGHT_CONFIG_DIR".to_string(),
            "/home/vimes/.night-watch".to_string()
        )]
    );
}

#[test]
fn a_manifest_read_marks_its_texts_and_a_second_agent_sends_none() {
    let (mut h, _, _) = host();
    h.handle(1, synced("1")).expect("handle");
    let half = Half {
        from: "/home/vimes/.night-watch".into(),
        files: vec![corpus::CorpusFile {
            path: "NIGHT.md".into(),
            sha256: corpus::hash_of(b"Sam"),
            size: 3,
            kept: true,
        }],
        why: None,
    };
    let agent = AgentId::new("refiner-1");
    h.handle(
        2,
        Event::CorpusRead {
            subject: Subject::Agent {
                agent: agent.clone(),
            },
            side: Side::Config,
            half: half.clone(),
        },
    )
    .expect("handle");
    let kept = h.world().agents[&agent].corpus.clone().expect("a manifest");
    assert_eq!(kept.config, Some(half.clone()));
    assert_eq!(kept.work, None);
    assert!(
        corpus::unkept(h.world(), &ProjectId::new("ankh"), &half.files).is_empty(),
        "the read marked its text"
    );
}
