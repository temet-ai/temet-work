//! opencode sessions: `opencode mini --standalone [--agent plan] [--model
//! PROVIDER/MODEL[#EFFORT]] --prompt TASK` starts opencode's interactive terminal
//! with its model and the task as its first prompt ([`PERMISSIONS`]).

use ::harness::{Brief, Harness, Program, Takes};

/// The models opencode takes: `provider/model`.
pub const MODELS: [&str; 1] = ["*/*"];

/// The efforts it takes, as its models' variants.
pub const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The configuration that allows every tool use.
const ALLOW_ALL: &str = r#"{"permissions":[{"action":"*","resource":"*","effect":"allow"}]}"#;

/// Each `permission` value it takes, with the flags it adds and the
/// `OPENCODE_CONFIG_CONTENT` it starts with.
pub const PERMISSIONS: [(&str, &[&str], Option<&str>); 4] = [
    ("default", &[], None),
    ("plan", &["--agent", "plan"], None),
    ("auto", &[], Some(ALLOW_ALL)),
    ("bypassPermissions", &[], Some(ALLOW_ALL)),
];

/// The variable opencode reads one more configuration file from.
pub const CONFIG_VAR: &str = "OPENCODE_CONFIG_CONTENT";

/// The opencode service.
#[derive(Default)]
pub struct Opencode;

impl Opencode {
    /// The flags and configuration `permission` starts opencode with:
    /// `default`'s for a value it does not take.
    pub fn permission(permission: &str) -> (&'static [&'static str], Option<&'static str>) {
        PERMISSIONS
            .iter()
            .find(|(p, ..)| *p == permission)
            .map_or((&[], None), |(_, flags, config)| (*flags, *config))
    }

    fn fresh(brief: &Brief) -> Program {
        Self::base(&brief.permission, &brief.model, &brief.effort)
    }
    fn base(permission: &str, model: &Option<String>, effort: &Option<String>) -> Program {
        let (flags, config) = Self::permission(permission);
        let mut argv = vec!["opencode".to_string(), "mini".into(), "--standalone".into()];
        argv.extend(flags.iter().map(|f| f.to_string()));
        if let Some(model) = model {
            argv.push("--model".into());
            argv.push(match effort {
                Some(effort) => format!("{model}#{effort}"),
                None => model.clone(),
            });
        }
        let mut env = ::harness::passed_on_env();
        env.extend(provider_key(model.as_deref(), |k| std::env::var(k).ok()));
        if let Some(config) = config {
            env.push((CONFIG_VAR.into(), config.into()));
        }
        Program { argv, env }
    }
}

mod endpoint;

pub fn readiness() -> ::harness::session::Adapter {
    ::harness::session::Adapter::endpoint(endpoint::resolve)
}

impl Harness for Opencode {
    fn small_model(&self) -> Option<&str> {
        Some("opencode/gpt-5.4-nano")
    }

    fn one_shot(
        &self,
        model: &str,
        prompt: &str,
        run: &dyn ::harness::Execute,
    ) -> Result<String, ::harness::Failure> {
        use ::harness::CommandLine;
        let key = provider_variable(model).ok_or(::harness::Failure::Invalid)?;
        let events = run.execute(
            CommandLine {
                keys: &[&key],
                env: &[
                    (
                        CONFIG_VAR,
                        r#"{"permissions":[{"action":"*","resource":"*","effect":"deny"}]}"#,
                    ),
                    ("OPENCODE_DISABLE_DEFAULT_PLUGINS", "true"),
                ],
                ..CommandLine::new("opencode", &["run", "--format", "json", "--model", model])
            },
            prompt,
        )?;
        let mut text = String::new();
        for line in events.lines() {
            let event = ::harness::oneshot::json(line)?;
            match event["type"].as_str() {
                Some("text") => text.push_str(
                    event["part"]["text"]
                        .as_str()
                        .ok_or(::harness::Failure::Invalid)?,
                ),
                Some("error") => return Err(::harness::Failure::Exit),
                _ => {}
            }
        }
        if text.is_empty() {
            return Err(::harness::Failure::Invalid);
        }
        Ok(text)
    }

    fn id(&self) -> &'static str {
        "opencode"
    }

    fn signed_in(&self) -> Result<::harness::SignIn, String> {
        let dir = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
            })
            .map(|d| d.join("opencode/plugins"))
            .ok_or("missing account folder")?;
        installed(&dir)
    }

    fn takes(&self) -> Takes {
        Takes {
            models: MODELS.map(String::from).to_vec(),
            efforts: EFFORTS.map(String::from).to_vec(),
            permissions: PERMISSIONS.iter().map(|(p, ..)| p.to_string()).collect(),
        }
    }

    fn input_check(&self) -> Option<::harness::InputCheck> {
        Some(::harness::InputCheck(input_box))
    }

    fn interactive(&self, brief: &Brief) -> Option<Program> {
        Some(Self::fresh(brief))
    }

    fn schedule_program(&self, brief: &::harness::ScheduleBrief) -> Result<Program, String> {
        if brief.effort.is_some() && brief.model.is_none() {
            return Err("opencode scheduled effort requires a model".into());
        }
        let mut program = Self::base(&brief.permission, &brief.model, &brief.effort);
        program.argv.push("--prompt".into());
        program.argv.push(brief.task.clone());
        Ok(program)
    }

    fn program(&self, brief: &Brief) -> Program {
        let mut program = Self::fresh(brief);
        program.argv.push("--prompt".into());
        program.argv.push(brief.task.clone());
        program
    }
}

fn provider_variable(model: &str) -> Option<String> {
    let provider = model.split_once('/')?.0;
    Some(format!(
        "{}_API_KEY",
        provider.to_ascii_uppercase().replace(['-', '.'], "_")
    ))
}

/// The sign-in of the provider a model names (`openrouter/...` reads
/// `OPENROUTER_API_KEY`), passed on when the daemon has it. Only that provider's
/// key is passed on.
pub fn provider_key(
    model: Option<&str>,
    get: impl Fn(&str) -> Option<String>,
) -> Option<(String, String)> {
    let var = provider_variable(model?)?;
    let value = get(&var).filter(|v| !v.is_empty())?;
    Some((var, value))
}

fn installed(dir: &std::path::Path) -> Result<::harness::SignIn, String> {
    Ok(
        ::harness::SignIn::yes().with_plugins(::harness::plugin_files(dir, |p| {
            (p.is_file() && matches!(p.extension()?.to_str()?, "js" | "ts"))
                .then(|| p.file_stem()?.to_str().map(str::to_owned))
                .flatten()
        })?),
    )
}

fn input_box(screen: &str) -> ::harness::InputBox {
    use ::harness::input::{InputBox, bottom, lines, shows_any};
    let all = lines(screen);
    let bottom = bottom(&all);
    if shows_any(bottom, &["esc interrupt"]) {
        return InputBox::Working;
    }
    if shows_any(
        bottom,
        &[
            "do you trust",
            "allow once",
            "enter to select",
            "esc to cancel",
            "permission required",
            "enter to confirm",
        ],
    ) {
        return InputBox::Dialog("a dialog is open".into());
    }
    let Some(at) = bottom.iter().rposition(|line| line.starts_with(['┃', '|'])) else {
        return InputBox::Unrecognised;
    };
    let text = bottom[at].trim_start_matches(['┃', '|']).trim();
    match text {
        "Ask anything, / for commands, @ for context…"
        | "Ask anything, / for commands, @ for context..." => InputBox::Empty,
        "" => InputBox::Unrecognised,
        _ => InputBox::Draft {
            pasted: text.contains("[Pasted"),
            text: text.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_installed_plugins_are_reported() {
        let home = std::env::temp_dir().join(format!("watch-opencode-{}", std::process::id()));
        let dir = home.join("plugins");
        assert_eq!(super::installed(&dir).unwrap().plugins, Some(vec![]));
        let item = dir.join("guild.js");
        std::fs::create_dir_all(item.parent().unwrap()).unwrap();
        std::fs::write(item, "{}").unwrap();
        std::fs::write(dir.join("readme"), "").unwrap();
        assert_eq!(
            super::installed(&dir).unwrap().plugins,
            Some(vec!["guild".into()])
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn first_input_requires_the_composer() {
        use ::harness::InputBox;
        let ready = "┃ Ask anything, / for commands, @ for context…";
        assert_eq!(super::input_box(ready), InputBox::Empty);
        assert_eq!(
            super::input_box(&format!("{ready}\nesc interrupt")),
            InputBox::Working
        );
        assert!(matches!(
            super::input_box(
                &ready.replace("Ask anything, / for commands, @ for context…", "Vimes")
            ),
            InputBox::Draft { .. }
        ));
        assert!(matches!(
            super::input_box(&format!("{ready}\nEnter to confirm")),
            InputBox::Dialog(_)
        ));
        assert_eq!(super::input_box("watch$"), InputBox::Unrecognised);
    }

    use super::*;
    use ::harness::{IssueId, Role};

    fn brief() -> Brief {
        Brief {
            role: Role::Author,
            issue: Some(IssueId::new("ankh-morpork/watch", "12")),
            task: "Mend the clock".into(),
            runtime: Some("opencode".into()),
            model: Some("openrouter/google/gemini-2.5-pro".into()),
            effort: None,
            permission: "auto".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
            sandbox: None,
        }
    }

    fn config(program: &Program) -> Option<&str> {
        program
            .env
            .iter()
            .find(|(k, _)| k == CONFIG_VAR)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn argv_starts_mini_with_its_model_and_the_task_as_the_first_prompt() {
        let program = Opencode.program(&brief());
        assert_eq!(
            program.argv,
            [
                "opencode",
                "mini",
                "--standalone",
                "--model",
                "openrouter/google/gemini-2.5-pro",
                "--prompt",
                "Mend the clock"
            ]
        );
        assert_eq!(config(&program), Some(ALLOW_ALL));
        assert!(!Opencode.takes_session_id());
    }

    #[test]
    fn the_effort_reaches_the_argv_as_the_models_variant() {
        let with = Brief {
            effort: Some("high".into()),
            ..brief()
        };
        assert_eq!(
            Opencode.program(&with).argv[3..5],
            ["--model", "openrouter/google/gemini-2.5-pro#high"]
        );
        let alone = Brief {
            model: None,
            ..with
        };
        assert_eq!(
            Opencode.program(&alone).argv,
            [
                "opencode",
                "mini",
                "--standalone",
                "--prompt",
                "Mend the clock"
            ]
        );
        assert_eq!(
            Opencode.takes().check_effort("opencode", "extreme"),
            Err(
                "extreme is not an effort opencode takes; it takes none, minimal, low, medium, \
                 high, xhigh, max"
                    .into()
            )
        );
    }

    #[test]
    fn each_permission_it_takes_maps_to_flags_or_configuration() {
        let program = |permission: &str| {
            Opencode.program(&Brief {
                permission: permission.into(),
                model: None,
                ..brief()
            })
        };
        let plain = [
            "opencode",
            "mini",
            "--standalone",
            "--prompt",
            "Mend the clock",
        ];
        let default = program("default");
        assert_eq!(default.argv, plain);
        assert_eq!(config(&default), None);
        let plan = program("plan");
        assert_eq!(
            plan.argv,
            [
                "opencode",
                "mini",
                "--standalone",
                "--agent",
                "plan",
                "--prompt",
                "Mend the clock"
            ]
        );
        assert_eq!(config(&plan), None);
        for allows in ["auto", "bypassPermissions"] {
            let p = program(allows);
            assert_eq!(p.argv, plain, "{allows}");
            assert_eq!(config(&p), Some(ALLOW_ALL), "{allows}");
        }
        for asks in ["acceptEdits", "dontAsk"] {
            let p = program(asks);
            assert_eq!(p.argv, plain, "{asks} is not taken: it runs as default");
            assert_eq!(config(&p), None, "{asks}");
            assert!(Opencode.takes().check_permission("opencode", asks).is_err());
        }
    }

    #[test]
    fn it_takes_provider_slash_model_and_refuses_a_bare_name() {
        let takes = Opencode.takes();
        for model in [
            "openrouter/google/gemini-2.5-pro",
            "anthropic/claude-sonnet-4-6",
            "openai/gpt-5-codex",
        ] {
            assert_eq!(takes.check_model("opencode", model), Ok(()), "{model}");
        }
        assert_eq!(
            takes.check_model("opencode", "gemini-2.5-pro"),
            Err("gemini-2.5-pro is not a model opencode takes; it takes */*".into())
        );
    }

    #[test]
    fn only_the_sign_in_of_the_models_provider_is_passed_on() {
        let get = |k: &str| match k {
            "OPENROUTER_API_KEY" => Some("sk-or-vimes".to_string()),
            "OPENAI_API_KEY" => Some("sk-openai".to_string()),
            _ => None,
        };
        assert_eq!(
            super::provider_key(Some("openrouter/~google/gemini-pro-latest"), get),
            Some(("OPENROUTER_API_KEY".into(), "sk-or-vimes".into()))
        );
        assert_eq!(
            super::provider_key(Some("anthropic/claude-opus"), get),
            None
        );
        assert_eq!(super::provider_key(None, get), None);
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
        assert_eq!(Opencode.resume_program(&brief(), &resume), None);
    }
}
