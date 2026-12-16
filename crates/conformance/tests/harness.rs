//! The runtime (harness) contract against every runtime in this repository:
//! the fake, Claude Code, Codex, Gemini, opencode and agy, and the runtimes it
//! must reject.

use std::path::Path;

use ::harness::{Brief, FakeHarness, Harness, Program, Resume, Session, Takes};
use agy::harness::Agy;
use claude::harness::Claude;
use codex::harness::Codex;
use gemini::harness::Gemini;
use opencode::harness::Opencode;
use temet_work_conformance::harness::check;

struct Print<'a> {
    runtime: &'a str,
    calls: std::cell::Cell<usize>,
}

impl harness::Execute for Print<'_> {
    fn execute(
        &self,
        call: harness::CommandLine<'_>,
        prompt: &str,
    ) -> Result<String, harness::Failure> {
        self.calls.set(self.calls.get() + 1);
        assert_eq!(call.program, self.runtime);
        assert_eq!(prompt, "Who winds the clock?");
        assert!(call.args.windows(2).any(|p| p == ["--model", "watch/imp"]));
        for key in ["HOME", "USER"] {
            let named = call.keys.contains(&key);
            assert_eq!(named, self.runtime == "claude", "{}: {key}", self.runtime);
        }
        let flag = match self.runtime {
            "claude" => {
                assert!(call.args.contains(&"--safe-mode"));
                assert!(!call.args.contains(&"--bare"));
                assert!(call.args.windows(2).any(|p| p == ["--tools", ""]));
                "--print"
            }
            "codex" => {
                assert!(call.args.contains(&"--ephemeral"));
                assert!(call.args.contains(&"--ignore-user-config"));
                "exec"
            }
            "gemini" => {
                assert!(call.files.iter().any(|(_, body)| body.contains("deny")));
                "--prompt"
            }
            "opencode" => {
                assert!(call.env.iter().any(|(_, body)| body.contains("deny")));
                "run"
            }
            "fake" => "print",
            _ => panic!("unknown runtime"),
        };
        assert_eq!(call.args[0], flag);
        if self.runtime == "opencode" {
            Ok(r#"{"type":"step_start"}
{"type":"text","part":{"text":"Sam Vimes."}}
{"type":"step_finish"}"#
                .into())
        } else {
            Ok("Sam Vimes.".into())
        }
    }
}

#[test]
fn every_runtime_passes_the_runtime_contract() {
    use temet_work_core::Part;
    let mut providers = harness::Harnesses::default();
    providers.add_checked(Box::new(Claude), claude::harness::readiness());
    providers.add(Box::new(Codex));
    providers.add(Box::new(Opencode));
    let builders = providers.schedule_builders();
    let mut selection = harness::ScheduleBrief {
        folder: "/watch".into(),
        task: "/lanterns\nWatch 12".into(),
        permission: "auto".into(),
        account: Some(harness::AgentAccount {
            name: "vimes".into(),
            folder: "/work/vimes".into(),
        }),
        agent: Some("lamplighter".into()),
        model: Some("sonnet".into()),
        effort: Some("high".into()),
    };
    let built = builders["claude"](&selection).unwrap();
    assert!(
        built
            .program
            .argv
            .windows(2)
            .any(|a| a == ["--agent", "lamplighter"])
    );
    assert!(!built.program.argv.iter().any(|a| a == "--settings"));
    for program in [
        &built.program,
        built.trust.as_ref().unwrap(),
        built.readiness.as_ref().unwrap(),
    ] {
        assert!(
            program
                .env
                .iter()
                .any(|(k, v)| k == "CLAUDE_CONFIG_DIR" && v == "/work/vimes")
        );
    }
    assert!(
        built
            .readiness
            .unwrap()
            .env
            .iter()
            .any(|(k, v)| k == "TEMET_WORK_CHECK_CWD" && v == "/watch")
    );
    selection.model = None;
    selection.account = None;
    assert!(
        builders["codex"](&selection)
            .unwrap_err()
            .contains("agent file")
    );
    selection.agent = None;
    assert!(
        builders["opencode"](&selection)
            .unwrap_err()
            .contains("requires a model")
    );
    selection.model = Some("openrouter/google/gemini-2.5-pro".into());
    let program = builders["opencode"](&selection).unwrap().program;
    assert!(
        program
            .argv
            .windows(2)
            .any(|a| a == ["--model", "openrouter/google/gemini-2.5-pro#high"])
    );
    selection.model = None;
    selection.effort = Some("tower".into());
    assert!(builders["codex"](&selection).unwrap_err().contains("tower"));
    assert_eq!(check(&Agy), Ok(()));
    assert!(Agy.resumes());
    let runtimes: [&dyn Harness; 5] = [&FakeHarness, &Claude, &Codex, &Gemini, &Opencode];
    for runtime in runtimes {
        assert_eq!(check(runtime), Ok(()), "{}", runtime.id());
        let stand = Print {
            runtime: runtime.id(),
            calls: Default::default(),
        };
        let small = runtime.small_model().expect("offers one-shot prompts");
        runtime.takes().check_model(runtime.id(), small).unwrap();
        assert_eq!(
            runtime.one_shot("watch/imp", "Who winds the clock?", &stand),
            Ok("Sam Vimes.".into()),
            "{}",
            runtime.id()
        );
        assert_eq!(stand.calls.get(), 1, "{}", runtime.id());
        let brief = harness::ScheduleBrief {
            task: "/lanterns\nWatch 12".into(),
            permission: "auto".into(),
            model: Some("hex".into()),
            ..Default::default()
        };
        let ask = harness::wire::Request::ScheduleProgram {
            brief: brief.clone(),
        };
        let packed = serde_json::to_string(&ask).unwrap();
        assert!(!packed.contains("role") && !packed.contains("issue"));
        let harness::wire::Reply::ScheduleProgram(p) =
            harness::wire::answer(runtime, serde_json::from_str(&packed).unwrap()).unwrap()
        else {
            panic!("missing schedule program")
        };
        assert_eq!(p.argv.last(), Some(&brief.task));
        assert!(!p.argv.iter().any(|arg| arg.contains("temet-work hook")));
        assert!(!p.env.iter().any(|(k, _)| k == "TEMET_WORK_AGENT"));
        if runtime.id() != FakeHarness.id() {
            assert!(p.argv.iter().any(|a| a == "hex"), "{}", runtime.id());
        }
    }
}

/// A runtime that takes a session id and has a reader, as Claude's does.
struct Reads;

impl Harness for Reads {
    fn id(&self) -> &'static str {
        "reads"
    }
    fn is_default(&self) -> bool {
        true
    }
    fn program(&self, brief: &Brief) -> Program {
        let mut argv = vec!["reads-agent".to_string()];
        if let Some(model) = &brief.model {
            argv.extend(["--model".to_string(), model.clone()]);
        }
        if let Some(id) = &brief.session_id {
            argv.extend(["--session-id".to_string(), id.clone()]);
        }
        argv.push(brief.task.clone());
        Program {
            argv,
            env: Vec::new(),
        }
    }
    fn takes_session_id(&self) -> bool {
        true
    }
    fn usage_program(&self, session: &Session) -> Option<Program> {
        Some(::harness::usage_program(self.id(), session))
    }
}

/// A runtime that takes neither efforts nor a session id.
struct Other;

impl Harness for Other {
    fn id(&self) -> &'static str {
        "other"
    }
    fn program(&self, brief: &Brief) -> Program {
        Program {
            argv: vec!["other-agent".into(), brief.task.clone()],
            env: Vec::new(),
        }
    }
}

#[test]
fn the_contract_rejects_a_runtime_that_drops_its_session_id() {
    struct Drops;
    impl Harness for Drops {
        fn id(&self) -> &'static str {
            "drops"
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["drops".into(), brief.task.clone(), "contract-model".into()],
                env: Vec::new(),
            }
        }
        fn takes_session_id(&self) -> bool {
            true
        }
    }
    assert_eq!(
        check(&Drops),
        Err("the session id the brief names reaches the program".into())
    );
    assert_eq!(check(&Reads), Ok(()));
}

/// A runtime that resumes sessions, as Claude's does: `resumes-agent
/// --resume ID [--model M] MESSAGE`, checked by `resumes-check FOLDER ID`.
struct Resumes {
    drops_id: bool,
}

impl Harness for Resumes {
    fn id(&self) -> &'static str {
        "resumes"
    }
    fn is_default(&self) -> bool {
        true
    }
    fn program(&self, brief: &Brief) -> Program {
        Reads.program(brief)
    }
    fn takes_session_id(&self) -> bool {
        true
    }
    fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
        let mut argv = vec!["resumes-agent".to_string()];
        if !self.drops_id {
            argv.extend(["--resume".to_string(), resume.session_id.clone()]);
        }
        if let Some(model) = &brief.model {
            argv.extend(["--model".to_string(), model.clone()]);
        }
        argv.push(resume.message.clone());
        Some(Program {
            argv,
            env: Vec::new(),
        })
    }
    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        Some(Program {
            argv: vec![
                "resumes-check".into(),
                folder.to_string_lossy().into_owned(),
                id.into(),
            ],
            env: Vec::new(),
        })
    }
}

#[test]
fn the_contract_rejects_a_resume_that_drops_its_session_id() {
    assert_eq!(
        check(&Resumes { drops_id: true }),
        Err("the session id reaches the program that resumes it".into())
    );
    assert_eq!(check(&Resumes { drops_id: false }), Ok(()));
}

#[test]
fn the_contract_checks_effort_as_it_checks_the_model() {
    /// Takes efforts and drops them.
    struct DropsTheEffort;
    impl Harness for DropsTheEffort {
        fn id(&self) -> &'static str {
            "drops-the-effort"
        }
        fn takes(&self) -> Takes {
            FakeHarness.takes()
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(&Brief {
                effort: None,
                ..brief.clone()
            })
        }
    }
    assert_eq!(
        check(&DropsTheEffort),
        Err("the brief's effort low reaches the program".into())
    );
    /// Takes none and passes one on all the same.
    struct PassesOne;
    impl Harness for PassesOne {
        fn id(&self) -> &'static str {
            "passes-one"
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(brief)
        }
    }
    assert_eq!(
        check(&PassesOne),
        Err("a runtime that takes no effort passes none on".into())
    );
    /// Takes none and passes one on in its environment.
    struct InItsEnvironment;
    impl Harness for InItsEnvironment {
        fn id(&self) -> &'static str {
            "in-its-environment"
        }
        fn program(&self, brief: &Brief) -> Program {
            let mut program = Other.program(&Brief {
                effort: None,
                ..brief.clone()
            });
            program.argv.push(brief.model.clone().unwrap_or_default());
            program.env = brief
                .effort
                .iter()
                .map(|e| ("EFFORT".to_string(), e.clone()))
                .collect();
            program
        }
    }
    assert_eq!(
        check(&InItsEnvironment),
        Err("a runtime that takes no effort passes none on".into())
    );
    /// Puts the effort in place of the model.
    struct InPlaceOfTheModel;
    impl Harness for InPlaceOfTheModel {
        fn id(&self) -> &'static str {
            "in-place-of-the-model"
        }
        fn takes(&self) -> Takes {
            FakeHarness.takes()
        }
        fn program(&self, brief: &Brief) -> Program {
            let model = brief.effort.clone().or_else(|| brief.model.clone());
            FakeHarness.program(&Brief {
                model,
                effort: None,
                ..brief.clone()
            })
        }
    }
    assert_eq!(
        check(&InPlaceOfTheModel),
        Err("the brief's model reaches the program beside effort low".into())
    );
}

#[test]
fn the_contract_rejects_a_runtime_that_drops_the_model() {
    struct DropsTheModel;
    impl Harness for DropsTheModel {
        fn id(&self) -> &'static str {
            "drops-the-model"
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["agent".into(), brief.task.clone()],
                env: Vec::new(),
            }
        }
    }
    assert_eq!(
        check(&DropsTheModel),
        Err("the brief's model reaches the program".into())
    );
}

#[test]
fn the_contract_rejects_a_trust_program_that_drops_the_folder() {
    struct Drops;
    impl Harness for Drops {
        fn id(&self) -> &'static str {
            "drops"
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(brief)
        }
        fn takes(&self) -> Takes {
            FakeHarness.takes()
        }
        fn trust_program(&self, _folder: &Path) -> Option<Program> {
            Some(Program {
                argv: vec!["trust".into()],
                env: Vec::new(),
            })
        }
    }
    assert_eq!(
        check(&Drops),
        Err("the program that trusts a folder on another machine names it".into())
    );
}

/// A request as it arrives, answered by the fake, as it leaves.
#[test]
fn a_harness_request_in_json_is_answered_by_the_fake_in_json() {
    use ::harness::wire::{Request, answer};
    let request: Request =
        serde_json::from_str(r#"{"method": "takes_session_id"}"#).expect("a request");
    let reply = answer(&FakeHarness, request).expect("an answer");
    assert_eq!(
        serde_json::to_value(reply).expect("a reply"),
        serde_json::json!({"method": "takes_session_id", "result": false})
    );
}

mod daemon {
    use super::*;
    use harness::{Harnesses, Role};
    use runner::{
        Delivery, Feed, Runner, RunnerError, Runners, Start, TerminalId, fake::FakeRunner,
    };
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use temet_work_core::host::{carry_out_here, due_here};
    use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
    use temet_work_core::model::{AgentState, FolderKind};
    use temet_work_core::settings::{Scope, Value};
    use temet_work_core::{Effect, Event, Outcome, Part, World};

    struct Pane {
        fake: FakeRunner,
        spool: PathBuf,
        screen: &'static str,
        lookups: Arc<AtomicUsize>,
    }

    impl Runner for Pane {
        fn id(&self) -> &'static str {
            "watch"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            assert!(
                !format!("{start:?}").contains("clacks-secret"),
                "brief in terminal start"
            );
            assert_eq!(
                fs::metadata(&self.spool).unwrap().permissions().mode() & 0o777,
                0o700
            );
            let files: Vec<_> = fs::read_dir(&self.spool).unwrap().collect();
            assert_eq!(files.len(), 1);
            let file = files[0].as_ref().unwrap().path();
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert!(fs::read_to_string(file).unwrap().contains("clacks-secret"));
            self.fake.start(start)
        }
        fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
            if !program.argv.get(3).is_some_and(|s| s == "role-file") {
                return self.fake.exec(machine, program);
            }
            assert_eq!(machine, Some("morpork"));
            self.lookups.fetch_add(1, Ordering::SeqCst);
            assert_eq!(program.argv.len(), 6);
            let output = std::process::Command::new(&program.argv[0])
                .args(&program.argv[1..])
                .output()
                .unwrap();
            assert!(output.status.success());
            Ok(String::from_utf8(output.stdout).unwrap())
        }
        fn screen(&self, _: &TerminalId) -> Result<String, RunnerError> {
            Ok(self.screen.into())
        }
        fn send(
            &self,
            terminal: &TerminalId,
            text: &str,
            idle: bool,
        ) -> Result<Delivery, RunnerError> {
            assert!(idle);
            assert_eq!(fs::read_dir(&self.spool).unwrap().count(), 0);
            self.fake.send(terminal, text, idle)
        }
        fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
            self.fake.stop(terminal)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            self.fake.feed()
        }
    }

    struct Fixture {
        root: PathBuf,
        fake: FakeRunner,
        lookups: Arc<AtomicUsize>,
        part: Runners,
        world: World,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl Fixture {
        fn new(screen: &'static str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
                "watch-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            let mut world = World::default();
            let log = root.join("events");
            world.log = Some(log.display().to_string());
            world.daemon_host = Some("ankh.invalid".into());
            let mut part = Runners::default().pauses(runner::deliver::Pauses::none());
            let fake = FakeRunner::default();
            let lookups = Arc::new(AtomicUsize::new(0));
            part.add(Box::new(Pane {
                fake: fake.clone(),
                spool: log.with_added_extension("prompts"),
                screen,
                lookups: lookups.clone(),
            }));
            Self {
                root,
                fake,
                lookups,
                part,
                world,
            }
        }

        fn launch(
            &mut self,
            runtime: Box<dyn Harness>,
            role: Role,
            title: &str,
        ) -> (String, Vec<Event>) {
            let mut harnesses = Harnesses::default();
            let id = runtime.id();
            harnesses.add(runtime);
            let world = &mut self.world;
            world.catalog = harnesses
                .choices()
                .into_iter()
                .map(|c| (c.key.clone(), c))
                .collect();
            let project = ProjectId::new("ankh");
            let issue = IssueId::new("ankh", "1");
            let folder = FolderId::new("watch");
            world.apply(&Event::ProjectAdded {
                project: project.clone(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            });
            world.apply(&Event::ProjectFileRead {
                project: project.clone(),
                commit: "c0ffee".into(),
                text: None,
                briefs: [
                    (
                        ".temet/flow.toml".into(),
                        include_str!("../../../tests/fixtures/stage-files/review/.temet/flow.toml")
                            .into(),
                    ),
                    (".claude/agents/vimes.md".into(), "Review the Watch.".into()),
                    (
                        ".claude/agents/vetinari.md".into(),
                        "Rule for the Watch.".into(),
                    ),
                ]
                .into(),
            });
            world.apply(&Event::FolderAdded {
                folder: folder.clone(),
                project,
                machine: MachineId::new("morpork"),
                path: self.root.join("work").display().to_string(),
                kind: FolderKind::Worktree {
                    checkout: self.root.join("source").display().to_string(),
                },
            });
            world.apply(&Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: title.lines().next().unwrap().into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            world.apply(&Event::SettingSet {
                scope: Scope::Task(issue.clone()),
                role: Some(role),
                key: "runtime".into(),
                value: Value::Text(id.into()),
                by: "person".into(),
            });
            let start = Effect::StartAgent {
                group: GroupId::new("watch"),
                role,
                issue,
                folder: Some(folder),
            };
            let Outcome::Done { mut effects, .. } = harnesses.carry_out(&start, world, 0) else {
                panic!("no {id} program")
            };
            let run = effects.first_mut().unwrap();
            let Effect::Run {
                launch, program, ..
            } = run
            else {
                panic!("no run")
            };
            assert!(
                !program.argv.iter().any(|s| s.contains("clacks-secret")),
                "{id}: brief in argv"
            );
            assert!(
                !program.env.iter().any(|(_, s)| s.contains("clacks-secret")),
                "{id}: brief in environment"
            );
            if title.len() > 131_072 {
                launch.brief.task.push_str(title);
            }
            launch.brief.task.push_str("\n\n");
            let text = launch.brief.task.clone();
            let Outcome::Done { events, .. } = carry_out_here(&mut self.part, run, world, 0) else {
                panic!("no {id} start")
            };
            for event in &events {
                world.apply(event);
            }
            (text, events)
        }

        /// Runs one pass of the runner part and applies its events to the world.
        fn due(&mut self) -> Vec<Event> {
            let events = due_here(&mut self.part, &self.world, 0).events;
            for event in &events {
                self.world.apply(event);
            }
            events
        }

        /// The state of the one agent in the world.
        fn state(&self) -> AgentState {
            let agents: Vec<_> = self.world.agents.values().collect();
            assert_eq!(agents.len(), 1);
            agents[0].state.clone()
        }
    }

    #[test]
    fn daemon_starts_use_private_prompt_files() {
        let cases: [(Box<dyn Harness>, &str); 5] = [
            (Box::new(Claude), "──────\n❯\n──────"),
            (Box::new(Codex), "› Ask Codex to do anything"),
            (
                Box::new(Gemini),
                "╭────────────────────────╮\n│ > Type your message or @path/to/file │\n╰────────────────────────╯",
            ),
            (
                Box::new(Opencode),
                "┃ Ask anything, / for commands, @ for context…",
            ),
            (Box::new(Agy), "──────\n>\n──────\n? for shortcuts"),
        ];
        for (runtime, screen) in cases {
            let id = runtime.id();
            let mut f = Fixture::new(screen);
            let title = format!("clacks-secret $HOME `echo` ' \"\n{}", "Æ".repeat(70_000));
            let (text, _) = f.launch(runtime, Role::Author, &title);
            assert!(text.contains(&title), "{id}");
            let starts = f.fake.starts();
            let starts = starts.lock().unwrap();
            assert_eq!(starts.len(), 1, "{id}");
            let start = &starts[0];
            assert_eq!(start.program.argv[0], id);
            assert!(
                !start
                    .program
                    .argv
                    .iter()
                    .any(|s| matches!(s.as_str(), "--prompt" | "--prompt-interactive")),
                "{id}"
            );
            let settled = f.due();
            assert!(
                settled
                    .iter()
                    .any(|e| matches!(e, Event::LaunchSettled { .. })),
                "{id}"
            );
            assert_eq!(
                *f.fake.typed().lock().unwrap(),
                [runner::fake::Keyed::Send(
                    TerminalId("morpork/t1".into()),
                    text
                )],
                "{id}"
            );
            assert_eq!(f.lookups.load(Ordering::SeqCst), 0);
            let terminal = TerminalId("morpork/t1".into());
            f.fake.work(&terminal);
            f.due();
            let state = f.state();
            assert!(
                matches!(state, AgentState::Working { .. }),
                "{id}: {state:?}"
            );
            f.fake.unblock(&terminal);
            f.due();
            assert_eq!(f.state(), AgentState::Idle, "{id}");
        }
    }

    #[test]
    fn daemon_starts_pick_the_stage_agent_file() {
        for (role, location, file, expected) in [
            (Role::Reviewer, "work", "vimes", "captain"),
            (Role::Arbiter, "source", "vetinari", "patrician"),
            (Role::Reviewer, "missing", "vimes", ""),
            (Role::Reviewer, "unsupported", "vimes", ""),
            (Role::Author, "unnamed", "vimes", ""),
        ] {
            let mut f = Fixture::new("──────\n❯\n──────");
            if !expected.is_empty() {
                let dir = f.root.join(location).join(".claude/agents");
                fs::create_dir_all(&dir).unwrap();
                fs::write(
                    dir.join(format!("{file}.md")),
                    format!("---\nname: {expected}\n---\nWatch"),
                )
                .unwrap();
            }
            let runtime: Box<dyn Harness> = if location == "unsupported" {
                Box::new(Codex)
            } else {
                Box::new(Claude)
            };
            let (_, events) = f.launch(runtime, role, "clacks-secret");
            let starts = f.fake.starts();
            let starts = starts.lock().unwrap();
            assert_eq!(
                f.lookups.load(Ordering::SeqCst),
                usize::from(!matches!(location, "unsupported" | "unnamed")),
                "{location}"
            );
            if location == "missing" {
                assert!(starts.is_empty());
                assert!(events.iter().any(|e| matches!(e, Event::AgentNotStarted {why,..} if why.contains("reviewer") && why.contains("vimes.md") && why.contains("morpork"))));
                continue;
            }
            assert_eq!(starts.len(), 1, "{location}: {events:?}");
            assert_eq!(starts[0].cwd, f.root.join("work"));
            let argv = &starts[0].program.argv;
            if expected.is_empty() {
                assert!(!argv.iter().any(|a| a == "--agent"));
            } else {
                assert_eq!(argv[1..3], ["--agent", expected]);
            }
            if location == "source" {
                assert_eq!(
                    argv[3..5],
                    ["--add-dir", f.root.join("source").to_str().unwrap()]
                );
            } else {
                assert!(!argv.iter().any(|a| a == "--add-dir"));
            }
        }
    }
}
