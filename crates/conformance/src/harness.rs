//! The contract every harness (runtime) runs: the fake, each service in this
//! repository, and a runtime outside it through its bridge.

use ::harness::{Harness, Program, Resume, Session};
use temet_work_core::ids::IssueId;
use temet_work_core::launch::Brief;
use temet_work_core::model::Role;

fn brief(model: Option<&str>) -> Brief {
    Brief {
        role: Role::Author,
        issue: Some(IssueId::new("contract", "1")),
        task: "Add the contract-check test, then stop.".into(),
        runtime: None,
        model: model.map(String::from),
        effort: None,
        permission: "auto".into(),
        folder: None,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    }
}

/// A runtime that resumes sessions passes the session's id, the message
/// and the brief's model to the program that resumes one, and has a check
/// that names the folder and the id.
fn resumes(runtime: &dyn Harness, folder: &std::path::Path) -> Result<(), String> {
    let resume = Resume {
        from: temet_work_core::ids::AgentId::new("author-1"),
        session_id: "contract-session".into(),
        message: "Carry on with the contract-check test.".into(),
        messages: Vec::new(),
    };
    let Some(program) = runtime.resume_program(&brief(Some("contract-model")), &resume) else {
        return Ok(());
    };
    let has = |a: &str| program.argv.iter().any(|x| x == a);
    if !has("contract-session") {
        return Err("the session id reaches the program that resumes it".into());
    }
    if !program
        .argv
        .iter()
        .any(|a| a.contains("Carry on with the contract"))
    {
        return Err("the resume's message reaches the program that resumes it".into());
    }
    if !has("contract-model") {
        return Err("the brief's model reaches the program that resumes a session".into());
    }
    match runtime.has_session_program(folder, "contract-session") {
        Some(check)
            if check.argv.iter().any(|a| a == "/contract/folder")
                && check.argv.iter().any(|a| a == "contract-session") =>
        {
            Ok(())
        }
        Some(_) => Err("the check of a session to resume names its folder and id".into()),
        None => Err("a runtime that resumes sessions checks the session first".into()),
    }
}

/// Runs the contract. Returns the first step that failed, in words.
pub fn check(runtime: &dyn Harness) -> Result<(), String> {
    let program = runtime.program(&brief(None));
    if program.argv.is_empty() {
        return Err("the program has a name".into());
    }
    if !program
        .argv
        .iter()
        .any(|a| a.contains("Add the contract-check test"))
    {
        return Err("the brief's task reaches the program as its first prompt".into());
    }
    let with_model = runtime.program(&brief(Some("contract-model")));
    if !with_model.argv.iter().any(|a| a == "contract-model") {
        return Err("the brief's model reaches the program".into());
    }
    effort(runtime, &with_model)?;
    let folder = std::path::Path::new("/contract/folder");
    if let Some(trust) = runtime.trust_program(folder)
        && !trust.argv.iter().any(|a| a == "/contract/folder")
    {
        return Err("the program that trusts a folder on another machine names it".into());
    }
    if runtime.takes_session_id() {
        let named = Brief {
            session_id: Some("contract-session".into()),
            ..brief(None)
        };
        if !runtime
            .program(&named)
            .argv
            .iter()
            .any(|a| a == "contract-session")
        {
            return Err("the session id the brief names reaches the program".into());
        }
    }
    resumes(runtime, folder)?;
    let session = Session {
        folder: Some(folder.into()),
        started_ms: Some(1_795_000_000_000),
        task_sha256: None,
        session_id: Some("contract-session".into()),
    };
    if let Some(read) = runtime.usage_program(&session)
        && !(read.argv.iter().any(|a| a == runtime.id())
            && read.argv.iter().any(|a| a == "/contract/folder")
            && read.argv.iter().any(|a| a == "contract-session"))
    {
        return Err(
            "the program that reads a session names its runtime, folder and session id".into(),
        );
    }
    Ok(())
}

/// Checks effort as [`check`] checks the model (decision 124): each effort
/// the runtime takes reaches the program, beside the model, in an argument
/// the program without it lacks; a runtime that takes none starts the same
/// program with an effort as without one, so none is passed on.
fn effort(runtime: &dyn Harness, with_model: &Program) -> Result<(), String> {
    let named = |effort: &str| Brief {
        effort: Some(effort.into()),
        ..brief(Some("contract-model"))
    };
    let efforts = runtime.takes().efforts;
    if efforts.is_empty() {
        let program = runtime.program(&named("contract-effort"));
        let passed = program.argv != with_model.argv
            || program
                .env
                .iter()
                .any(|(_, v)| v.contains("contract-effort"));
        if passed {
            return Err("a runtime that takes no effort passes none on".into());
        }
        return Ok(());
    }
    for effort in &efforts {
        let program = runtime.program(&named(effort));
        if !program
            .argv
            .iter()
            .any(|a| a.contains(effort.as_str()) && !with_model.argv.contains(a))
        {
            return Err(format!("the brief's effort {effort} reaches the program"));
        }
        if !program.argv.iter().any(|a| a.contains("contract-model")) {
            return Err(format!(
                "the brief's model reaches the program beside effort {effort}"
            ));
        }
    }
    Ok(())
}
