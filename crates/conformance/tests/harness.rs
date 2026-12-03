//! The runtime (harness) contract against every runtime in this repository:
//! the fake, Claude Code, Codex, Gemini and opencode, and the runtimes it must
//! reject.

use std::path::Path;

use ::harness::{Brief, FakeHarness, Harness, Program, Resume, Session, Takes};
use claude::harness::Claude;
use codex::harness::Codex;
use gemini::harness::Gemini;
use opencode::harness::Opencode;
use temet_work_conformance::harness::check;

#[test]
fn every_runtime_passes_the_runtime_contract() {
    let runtimes: [&dyn Harness; 5] = [&FakeHarness, &Claude, &Codex, &Gemini, &Opencode];
    for runtime in runtimes {
        assert_eq!(check(runtime), Ok(()), "{}", runtime.id());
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
