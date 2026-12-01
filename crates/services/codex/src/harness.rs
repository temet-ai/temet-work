//! Codex sessions: `codex --approve-for-me [--model M] TASK` starts an
//! interactive session with the task as its first prompt.
//!
//! Agents run unattended, as Claude's do under auto mode. `--approve-for-me`
//! keeps Codex's workspace-write sandbox and routes approval requests through its
//! automatic review, so an agent never stops at a prompt nobody answers and is
//! still not unsandboxed (`--dangerously-bypass-approvals-and-sandbox` would be).
//! The brief's `permission` setting is Claude's permission mode and is not used here.
//!
//! It is not the default runtime: a setting names it, such as `runtime = "codex"`
//! for reviewers. Like the other runtimes it passes on the daemon's proxy
//! variables and code-host sign-in (`::harness::PASSED_ON`). Codex's own
//! sign-in stays in `~/.codex` and is not copied.
//!
//! [`Codex::usage`] reads an agent's context and usage from its session's
//! rollout file ([`usage`]).

use ::harness::{Brief, Harness, Program, Reading, Session};

pub mod usage;

/// The Codex service.
#[derive(Default)]
pub struct Codex;

impl Codex {
    fn argv(brief: &Brief) -> Vec<String> {
        let mut argv = vec!["codex".to_string(), "--approve-for-me".to_string()];
        if let Some(model) = &brief.model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        argv.push(brief.task.clone());
        argv
    }
}

impl Harness for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn program(&self, brief: &Brief) -> Program {
        Program {
            argv: Self::argv(brief),
            env: ::harness::passed_on_env(),
        }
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
            model: None,
            permission: "auto".into(),
            folder: None,
            session_id: None,
        }
    }

    #[test]
    fn passes_the_runtime_contract() {
        assert_eq!(::harness::contract::check(&Codex), Ok(()));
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
    fn env_passes_the_shared_variables_on_and_leaves_unset_ones_out() {
        let set = passed_on_from(|k| (k == "GH_TOKEN").then(|| "t".to_string()));
        assert_eq!(set, [("GH_TOKEN".to_string(), "t".to_string())]);
        assert!(passed_on_from(|_| None).is_empty());
    }
}
