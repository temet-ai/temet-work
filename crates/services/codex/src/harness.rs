//! Codex sessions: `codex --approve-for-me [--model M] [-c
//! model_reasoning_effort=E] TASK` starts an interactive session with the task
//! as its first prompt. The effort is one of `minimal`, `low`, `medium`, `high`
//! and `xhigh` (decision 124).
//!
//! Agents run unattended, as Claude's do under auto mode. For `permission`
//! `auto`, the default, `--approve-for-me` keeps Codex's workspace-write sandbox
//! and routes approval requests through its automatic review, so an agent never
//! stops at a prompt nobody answers and is still not unsandboxed. The other
//! `permission` values map to Codex's sandbox and approval policy
//! ([`Codex::permission`]); `docs/settings.md` lists them.
//!
//! It is not the default runtime: a group's agent names it, such as `runtime =
//! "codex"` for reviewers. Like the other runtimes it passes on the daemon's
//! proxy variables and code-host sign-in (`::harness::PASSED_ON`). Codex's own
//! sign-in stays in `~/.codex` and is not copied.
//!
//! [`Codex::usage`] reads an agent's context and usage from its session's
//! rollout file ([`usage`]).

use std::path::Path;

use ::harness::{Brief, Harness, Program, Reading, Session, Takes};

pub mod input;
pub mod limits;
pub mod usage;

/// The models Codex takes, as patterns.
pub const MODELS: [&str; 5] = ["gpt-*", "o1*", "o3*", "o4*", "codex-*"];

/// The efforts `model_reasoning_effort` takes.
pub const EFFORTS: [&str; 5] = ["minimal", "low", "medium", "high", "xhigh"];

/// Each `permission` value and the flags it starts Codex with.
pub const PERMISSIONS: [(&str, &[&str]); 6] = [
    // Codex's own configuration decides, as Claude Code's default mode does.
    ("default", &[]),
    // Edits in the workspace go ahead; anything else is asked about.
    (
        "acceptEdits",
        &[
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "on-request",
        ],
    ),
    // Reads only, and never asks: what needs a write fails and the model is told.
    (
        "plan",
        &["--sandbox", "read-only", "--ask-for-approval", "never"],
    ),
    ("auto", &["--approve-for-me"]),
    // What the sandbox does not allow fails and the model is told; nothing is asked.
    (
        "dontAsk",
        &[
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "never",
        ],
    ),
    (
        "bypassPermissions",
        &["--dangerously-bypass-approvals-and-sandbox"],
    ),
];

/// The Codex service.
#[derive(Default)]
pub struct Codex;

impl Codex {
    /// The flags `permission` starts Codex with; `auto`'s for any other value,
    /// which the `permission` setting does not allow.
    pub fn permission(permission: &str) -> &'static [&'static str] {
        PERMISSIONS
            .iter()
            .find(|(p, _)| *p == permission)
            .or_else(|| PERMISSIONS.iter().find(|(p, _)| *p == "auto"))
            .map_or(&[], |(_, flags)| *flags)
    }

    fn argv(brief: &Brief) -> Vec<String> {
        let mut argv = vec!["codex".to_string()];
        argv.extend(
            Self::permission(&brief.permission)
                .iter()
                .map(|f| f.to_string()),
        );
        if let Some(model) = &brief.model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(effort) = &brief.effort {
            argv.push("-c".into());
            argv.push(format!("model_reasoning_effort={effort}"));
        }
        argv.push(brief.task.clone());
        argv
    }
}

impl Harness for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn takes(&self) -> Takes {
        Takes {
            models: MODELS.map(String::from).to_vec(),
            efforts: EFFORTS.map(String::from).to_vec(),
            permissions: PERMISSIONS.iter().map(|(p, _)| p.to_string()).collect(),
        }
    }

    fn program(&self, brief: &Brief) -> Program {
        Program {
            argv: Self::argv(brief),
            env: ::harness::passed_on_env(),
        }
    }

    /// What Codex's input box shows ([`input::input_box`]).
    fn input_check(&self) -> Option<::harness::InputCheck> {
        Some(::harness::InputCheck(input::input_box))
    }

    /// The context and usage in the session's rollout, under the folder
    /// `CODEX_HOME` names, else `~/.codex`.
    fn usage(&self, session: &Session) -> Option<Reading> {
        usage::read(&usage::home()?, session)
    }

    /// `temet-work agent-usage codex ...` for a session whose folder and start
    /// are known; without them its rollout cannot be told from others.
    fn usage_program(&self, session: &Session) -> Option<Program> {
        session.folder.as_ref()?;
        session.started_ms?;
        Some(::harness::usage_program(self.id(), session))
    }

    /// Codex takes no id at the start, so the id of the session is read from
    /// the rollout its reader finds ([`usage::find`]).
    fn found_session_id(&self, session: &Session) -> Option<String> {
        usage::session_id(&usage::find(&usage::home()?, session)?)
    }

    /// `codex resume <permission flags> [--model M] [-c
    /// model_reasoning_effort=E] ID MESSAGE`: the lost agent's session, carried
    /// on with the message as its next prompt.
    fn resume_program(&self, brief: &Brief, resume: &::harness::Resume) -> Option<Program> {
        let mut argv = Self::argv(&Brief {
            task: resume.message.clone(),
            ..brief.clone()
        });
        argv.insert(1, "resume".into());
        argv.insert(argv.len() - 1, resume.session_id.clone());
        Some(Program {
            argv,
            env: ::harness::passed_on_env(),
        })
    }

    /// The id is a UUID, and a rollout of it that ran in `folder` is under the
    /// folder `CODEX_HOME` names, else `~/.codex`.
    fn has_session(&self, folder: &Path, id: &str) -> Result<(), String> {
        let home = usage::home().ok_or("neither CODEX_HOME nor HOME is set")?;
        has_session(&home, folder, id)
    }

    /// `temet-work has-session codex FOLDER ID`, which runs
    /// [`Codex::has_session`] on the agent's machine.
    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        Some(::harness::has_session_program(self.id(), folder, id))
    }
}

/// Codex's accounts are asked of its app server ([`limits`]).
impl ::harness::AccountReader for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    /// The account's windows, asked of `codex app-server` ([`limits::read`]).
    fn limits(&self, _state: &Path, now_ms: u64) -> Result<Vec<::harness::RawReading>, String> {
        limits::read(now_ms)
    }
}

/// Whether session `id` can be resumed in `folder` with Codex's files under
/// `home`: the id is a UUID, and a rollout of it ran in `folder`, as the
/// folder is written or as the system resolves it.
pub fn has_session(home: &Path, folder: &Path, id: &str) -> Result<(), String> {
    if !::harness::is_uuid(id) {
        return Err(format!("{id:?} is not a Codex session id"));
    }
    let resolved = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    if usage::rollout_of(home, folder, id).is_some()
        || usage::rollout_of(home, &resolved, id).is_some()
    {
        return Ok(());
    }
    Err(format!(
        "no rollout of {id} that ran in {} under {}",
        folder.display(),
        home.join("sessions").display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::harness::{IssueId, Role, passed_on_from};

    fn brief() -> Brief {
        Brief {
            role: Role::Author,
            issue: Some(IssueId::new("a", "1")),
            task: "do it".into(),
            runtime: None,
            model: None,
            effort: None,
            permission: "auto".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
        }
    }

    #[test]
    fn argv_without_and_with_a_model() {
        let mut brief = brief();
        assert_eq!(
            Codex.program(&brief).argv,
            ["codex", "--approve-for-me", "do it"]
        );
        brief.model = Some("gpt-x".into());
        assert_eq!(
            Codex.program(&brief).argv,
            ["codex", "--approve-for-me", "--model", "gpt-x", "do it"]
        );
    }

    #[test]
    fn the_effort_reaches_the_argv_as_model_reasoning_effort() {
        let brief = Brief {
            model: Some("gpt-5-codex".into()),
            effort: Some("minimal".into()),
            ..brief()
        };
        assert_eq!(
            Codex.program(&brief).argv,
            [
                "codex",
                "--approve-for-me",
                "--model",
                "gpt-5-codex",
                "-c",
                "model_reasoning_effort=minimal",
                "do it"
            ]
        );
        let takes = Codex.takes();
        assert_eq!(takes.efforts, EFFORTS);
        assert_eq!(
            takes.check_effort("codex", "max"),
            Err(
                "max is not an effort codex takes; it takes minimal, low, medium, high, xhigh"
                    .into()
            )
        );
    }

    #[test]
    fn each_permission_maps_to_a_sandbox_and_an_approval_policy() {
        let argv = |permission: &str| {
            Codex
                .program(&Brief {
                    permission: permission.into(),
                    ..brief()
                })
                .argv
        };
        assert_eq!(argv("default"), ["codex", "do it"]);
        assert_eq!(
            argv("acceptEdits"),
            [
                "codex",
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "on-request",
                "do it"
            ]
        );
        assert_eq!(
            argv("plan"),
            [
                "codex",
                "--sandbox",
                "read-only",
                "--ask-for-approval",
                "never",
                "do it"
            ]
        );
        assert_eq!(argv("auto"), ["codex", "--approve-for-me", "do it"]);
        assert_eq!(
            argv("dontAsk"),
            [
                "codex",
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "never",
                "do it"
            ]
        );
        assert_eq!(
            argv("bypassPermissions"),
            [
                "codex",
                "--dangerously-bypass-approvals-and-sandbox",
                "do it"
            ]
        );
        assert_eq!(
            Codex.takes().permissions,
            [
                "default",
                "acceptEdits",
                "plan",
                "auto",
                "dontAsk",
                "bypassPermissions"
            ]
        );
    }

    #[test]
    fn it_takes_openai_models_and_refuses_others() {
        let takes = Codex.takes();
        for model in ["gpt-5-codex", "o3", "o4-mini", "codex-mini-latest"] {
            assert_eq!(takes.check_model("codex", model), Ok(()), "{model}");
        }
        assert!(takes.check_model("codex", "opus").is_err());
    }

    #[test]
    fn env_passes_the_shared_variables_on_and_leaves_unset_ones_out() {
        let set = passed_on_from(|k| (k == "GH_TOKEN").then(|| "t".to_string()));
        assert_eq!(set, [("GH_TOKEN".to_string(), "t".to_string())]);
        assert!(passed_on_from(|_| None).is_empty());
    }

    const SESSION: &str = "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55";

    #[test]
    fn a_resume_brief_gives_codex_resume_with_the_message() {
        let brief = Brief {
            model: Some("gpt-5-codex".into()),
            effort: Some("high".into()),
            ..brief()
        };
        let resume = ::harness::Resume {
            from: ::harness::AgentId::new("reviewer-1"),
            session_id: SESSION.into(),
            message: "carry on".into(),
        };
        assert_eq!(
            Codex
                .resume_program(&brief, &resume)
                .expect("a resume")
                .argv,
            [
                "codex",
                "resume",
                "--approve-for-me",
                "--model",
                "gpt-5-codex",
                "-c",
                "model_reasoning_effort=high",
                SESSION,
                "carry on"
            ]
        );
        assert_eq!(
            Codex
                .has_session_program(Path::new("/srv/watch/readers"), SESSION)
                .expect("a check")
                .argv,
            [
                "temet-work",
                "has-session",
                "codex",
                "/srv/watch/readers",
                SESSION
            ]
        );
    }

    /// A scratch `CODEX_HOME` with a rollout of [`SESSION`] that ran in `cwd`.
    fn home_with_rollout(name: &str, cwd: &str) -> std::path::PathBuf {
        let home = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("codex-has-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let day = home.join("sessions/2026/12/02");
        std::fs::create_dir_all(&day).expect("folder");
        std::fs::write(
            day.join(format!("rollout-2026-12-02T09-15-00-{SESSION}.jsonl")),
            format!(
                r#"{{"type":"session_meta","payload":{{"id":"{SESSION}","timestamp":"2026-12-02T07:15:00Z","cwd":"{cwd}"}}}}"#
            ) + "\n",
        )
        .expect("rollout");
        home
    }

    #[test]
    fn a_session_is_resumed_only_from_a_rollout_in_its_own_folder() {
        let folder = Path::new("/srv/watch/w1");
        let home = home_with_rollout("own", "/srv/watch/w1");
        assert_eq!(
            has_session(&home, folder, "rollout"),
            Err("\"rollout\" is not a Codex session id".into())
        );
        assert_eq!(has_session(&home, folder, SESSION), Ok(()));
        assert!(
            has_session(&home, folder, "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d56").is_err(),
            "no rollout of that id"
        );
        let other = home_with_rollout("other", "/srv/watch/w2");
        assert!(
            has_session(&other, folder, SESSION).is_err(),
            "a rollout from another folder is not resumed"
        );
        let session = Session {
            folder: Some(folder.into()),
            // 2026-12-02 05:40 UTC, before the rollout began at 07:15.
            started_ms: Some(1_796_190_000_000),
            task_sha256: None,
            session_id: None,
        };
        assert_eq!(
            usage::find(&home, &session)
                .and_then(|f| usage::session_id(&f))
                .as_deref(),
            Some(SESSION),
            "the id of a session started with none is read from its rollout"
        );
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&other);
    }
}
