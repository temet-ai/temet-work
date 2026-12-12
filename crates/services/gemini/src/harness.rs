//! Gemini CLI sessions: `gemini --approval-mode MODE --skip-trust [--model M]
//! [--session-id ID] --prompt-interactive TASK` starts an interactive session with
//! the task as its first prompt. It takes no effort, and `auto` runs as `yolo`.

use ::harness::{Brief, Harness, Program, Takes};

/// The models Gemini CLI takes: full model names and its aliases.
pub const MODELS: [&str; 5] = ["gemini-*", "auto", "pro", "flash", "flash-lite"];

/// Each `permission` value it takes and the approval mode it runs as.
pub const PERMISSIONS: [(&str, &str); 5] = [
    ("default", "default"),
    ("acceptEdits", "auto_edit"),
    ("plan", "plan"),
    ("auto", "yolo"),
    ("bypassPermissions", "yolo"),
];

/// The Gemini CLI service.
#[derive(Default)]
pub struct Gemini;

impl Gemini {
    /// The approval mode `permission` runs as: `default`, which asks, for a
    /// value it does not take.
    pub fn approval_mode(permission: &str) -> &'static str {
        PERMISSIONS
            .iter()
            .find(|(p, _)| *p == permission)
            .map_or("default", |(_, mode)| mode)
    }
}

impl Harness for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }

    fn takes(&self) -> Takes {
        Takes {
            models: MODELS.map(String::from).to_vec(),
            efforts: Vec::new(),
            permissions: PERMISSIONS.iter().map(|(p, _)| p.to_string()).collect(),
        }
    }

    fn program(&self, brief: &Brief) -> Program {
        let mut argv = vec![
            "gemini".to_string(),
            "--approval-mode".into(),
            Self::approval_mode(&brief.permission).into(),
            "--skip-trust".into(),
        ];
        if let Some(model) = &brief.model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(id) = &brief.session_id {
            argv.push("--session-id".into());
            argv.push(id.clone());
        }
        argv.push("--prompt-interactive".into());
        argv.push(brief.task.clone());
        let mut env = ::harness::passed_on_env();
        env.extend(
            ["GEMINI_API_KEY", "GOOGLE_API_KEY"]
                .into_iter()
                .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
                .filter(|(_, v)| !v.is_empty()),
        );
        Program { argv, env }
    }

    fn takes_session_id(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::harness::{IssueId, Role};

    fn brief() -> Brief {
        Brief {
            role: Role::Author,
            issue: Some(IssueId::new("ankh-morpork/watch", "12")),
            task: "Mend the clock".into(),
            runtime: Some("gemini".into()),
            model: None,
            effort: None,
            permission: "auto".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
            sandbox: None,
        }
    }

    #[test]
    fn argv_with_its_model_session_id_and_task_as_the_first_prompt() {
        assert_eq!(
            Gemini.program(&brief()).argv,
            [
                "gemini",
                "--approval-mode",
                "yolo",
                "--skip-trust",
                "--prompt-interactive",
                "Mend the clock"
            ]
        );
        let named = Brief {
            model: Some("gemini-2.5-pro".into()),
            session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
            ..brief()
        };
        assert_eq!(
            Gemini.program(&named).argv,
            [
                "gemini",
                "--approval-mode",
                "yolo",
                "--skip-trust",
                "--model",
                "gemini-2.5-pro",
                "--session-id",
                "1b4e28ba-2fa1-41d2-883f-0016d3cca427",
                "--prompt-interactive",
                "Mend the clock"
            ]
        );
        assert!(Gemini.takes_session_id());
    }

    #[test]
    fn it_takes_no_effort_and_passes_none_on() {
        let with = Brief {
            model: Some("flash".into()),
            effort: Some("high".into()),
            ..brief()
        };
        let without = Brief {
            effort: None,
            ..with.clone()
        };
        assert_eq!(Gemini.program(&with), Gemini.program(&without));
        assert_eq!(
            Gemini.takes().check_effort("gemini", "high"),
            Err("gemini takes no effort".into())
        );
    }

    #[test]
    fn each_permission_maps_to_an_approval_mode() {
        let mode = |permission: &str| {
            let argv = Gemini
                .program(&Brief {
                    permission: permission.into(),
                    ..brief()
                })
                .argv;
            argv[2].clone()
        };
        assert_eq!(mode("default"), "default");
        assert_eq!(mode("acceptEdits"), "auto_edit");
        assert_eq!(mode("plan"), "plan");
        assert_eq!(mode("auto"), "yolo");
        assert_eq!(mode("bypassPermissions"), "yolo");
        assert_eq!(mode("dontAsk"), "default", "not taken: it asks");
        let takes = Gemini.takes();
        assert_eq!(
            takes.check_permission("gemini", "dontAsk"),
            Err(
                "permission dontAsk is not one gemini takes; it takes default, acceptEdits, \
                 plan, auto, bypassPermissions"
                    .into()
            )
        );
    }

    #[test]
    fn it_takes_gemini_models_and_its_aliases_and_refuses_others() {
        let takes = Gemini.takes();
        for model in [
            "gemini-2.5-pro",
            "gemini-3-flash-preview",
            "auto",
            "flash-lite",
        ] {
            assert_eq!(takes.check_model("gemini", model), Ok(()), "{model}");
        }
        assert!(takes.check_model("gemini", "opus").is_err());
        assert!(
            takes
                .check_model("gemini", "openrouter/google/gemini-2.5-pro")
                .is_err(),
            "a model through OpenRouter runs on opencode"
        );
    }

    #[test]
    fn it_resumes_no_session_by_id() {
        let resume = ::harness::Resume {
            by_person: false,
            from: ::harness::AgentId::new("author-1"),
            session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
            message: "carry on".into(),
            messages: Vec::new(),
        };
        assert_eq!(Gemini.resume_program(&brief(), &resume), None);
    }
}
