//! Claude Code sessions: `claude --permission-mode auto [--model M] [--effort E]
//! [--session-id ID] TASK` starts an interactive session with the task as its
//! first prompt. The part gives each agent a fresh session id, which names its
//! transcript, so [`Claude::usage`] reads the agent's context and usage from it
//! ([`usage`]). The effort is one of `low`, `medium`, `high`, `xhigh` and `max`
//! (decision 124).
//!
//! The permission mode is the brief's `permission` setting, `auto` unless one is
//! set; each `permission` value is one of Claude Code's modes and is passed as
//! it is. Agents run unattended, so they run in auto mode: Claude Code's own check
//! approves what is safe and refuses what is not, where the default mode would stop
//! at a prompt nobody answers. A live run on the sandbox stopped at the first
//! shell loop and the first MCP tool without it.
//!
//! A terminal gets its terminal service's environment, not the daemon's, so what a
//! session started from the person's own shell would have is passed on from the
//! daemon when it has it: the proxy variables a capturing proxy needs
//! (`HTTPS_PROXY`, `NO_PROXY`, `NODE_EXTRA_CA_CERTS`) and the code host's sign-in
//! (`GITHUB_TOKEN`, `GH_TOKEN`), without which `gh` cannot read an issue or open a
//! pull request.
//!
//! The `provider` setting says where its model calls go: `anthropic`, the
//! default, or `bedrock`, Amazon Bedrock in the person's own AWS account
//! ([`program_from`]). Only a Bedrock session gets the AWS sign-in variables.

//! Claude Code asks whether to trust a folder the first time it starts there, and
//! has no flag or setting that skips the question, so [`Claude::trust`] answers it
//! where Claude Code keeps the answer: `hasTrustDialogAccepted` for the folder in
//! its user file, `.claude.json` in the folder `CLAUDE_CONFIG_DIR` names, else in
//! the home folder. Listing a folder in the configuration is the person's choice
//! to give agents that folder. For a folder on another machine the daemon runs
//! `temet-work trust-folder claude PATH` there, which does the same in that
//! machine's user file.

use std::path::Path;

use ::harness::{Brief, Harness, Program, Reading, Session, Takes};

pub mod usage;

/// The models Claude Code takes: its aliases, full model names, and on Amazon
/// Bedrock a model id or an inference profile id (`anthropic.claude-...`,
/// `us.anthropic.claude-...`) or an inference profile's ARN.
pub const MODELS: [&str; 9] = [
    "opus",
    "sonnet",
    "haiku",
    "fable",
    "opusplan",
    "default",
    "claude-*",
    "*anthropic.claude-*",
    "arn:*:bedrock:*",
];

/// Where it sends its model calls, each a `provider` value, its default
/// first: Anthropic's API, or Amazon Bedrock in the person's own AWS account.
pub const PROVIDERS: [&str; 2] = ["anthropic", "bedrock"];

/// The provider whose calls go to Amazon Bedrock.
pub const BEDROCK: &str = "bedrock";

/// The efforts `--effort` takes.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The `permission` values it takes: each is one of Claude Code's permission
/// modes, passed as `--permission-mode`.
pub const PERMISSIONS: [&str; 6] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
];

/// The Claude Code service.
#[derive(Default)]
pub struct Claude;

impl Harness for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn is_default(&self) -> bool {
        true
    }

    fn takes(&self) -> Takes {
        Takes {
            models: MODELS.map(String::from).to_vec(),
            efforts: EFFORTS.map(String::from).to_vec(),
            permissions: PERMISSIONS.map(String::from).to_vec(),
            providers: PROVIDERS.map(String::from).to_vec(),
        }
    }

    fn program(&self, brief: &Brief) -> Program {
        program_from(brief, |k| std::env::var(k).ok())
    }

    fn takes_session_id(&self) -> bool {
        true
    }

    /// The context and usage in the transcript of the session's id, under the
    /// folder `CLAUDE_CONFIG_DIR` names, else `~/.claude`.
    fn usage(&self, session: &Session) -> Option<Reading> {
        let file = usage::transcript(&usage::home()?, session.session_id.as_deref()?)?;
        usage::read_file(&file)
    }

    /// `temet-work agent-usage claude ...` for a session with an id; one
    /// started before agents had ids cannot be found, and is not read.
    fn usage_program(&self, session: &Session) -> Option<Program> {
        session.session_id.as_ref()?;
        Some(::harness::usage_program(self.id(), session))
    }

    fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
        trust_folder(folder, &home.join(".claude.json"))
    }

    /// `temet-work trust-folder claude PATH`, which runs [`Claude::trust`] on
    /// the folder's machine.
    fn trust_program(&self, folder: &Path) -> Option<Program> {
        Some(::harness::trust_folder_program(self.id(), folder))
    }
}

/// The program that starts an agent with `brief`, with the variables passed
/// on from the environment `get` reads, the daemon's own in a real start.
///
/// On Bedrock (`provider` bedrock) Claude Code reads its model from
/// `ANTHROPIC_MODEL`, which takes a model id, an inference profile id or an
/// ARN as written, so the model goes there and not to `--model`. The program
/// also gets `CLAUDE_CODE_USE_BEDROCK=1`, the region the settings name as
/// `AWS_REGION` (in place of the daemon's), the background model as
/// `ANTHROPIC_DEFAULT_HAIKU_MODEL`, and the AWS sign-in variables the daemon has
/// ([`::harness::AWS_PASSED_ON`]). On Anthropic, or with no provider, it gets
/// none of them and the model goes to `--model`.
pub fn program_from(brief: &Brief, get: impl Fn(&str) -> Option<String>) -> Program {
    let bedrock = brief.provider.as_deref() == Some(BEDROCK);
    let mut argv = vec![
        "claude".to_string(),
        "--permission-mode".to_string(),
        brief.permission.clone(),
    ];
    if let Some(model) = brief.model.as_ref().filter(|_| !bedrock) {
        argv.push("--model".into());
        argv.push(model.clone());
    }
    if let Some(effort) = &brief.effort {
        argv.push("--effort".into());
        argv.push(effort.clone());
    }
    if let Some(id) = &brief.session_id {
        argv.push("--session-id".into());
        argv.push(id.clone());
    }
    argv.push(brief.task.clone());
    let mut env = ::harness::passed_on_from(&get);
    if bedrock {
        let region = brief.aws_region.as_ref();
        env.extend(
            ::harness::aws_passed_on_from(&get)
                .into_iter()
                .filter(|(k, _)| !(k == "AWS_REGION" && region.is_some())),
        );
        env.push(("CLAUDE_CODE_USE_BEDROCK".into(), "1".into()));
        let mut put = |name: &str, value: Option<&String>| {
            if let Some(value) = value {
                env.push((name.into(), value.clone()));
            }
        };
        put("AWS_REGION", region);
        put("ANTHROPIC_MODEL", brief.model.as_ref());
        put(
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            brief.background_model.as_ref(),
        );
    }
    Program { argv, env }
}

/// Marks `folder` trusted in Claude Code's user file `file`. Only that folder's
/// entry is touched, a folder already trusted leaves the file as it is, and the
/// file is replaced whole (a temporary file, then a rename). A file that is not
/// a JSON object is an error and is not overwritten.
fn trust_folder(folder: &Path, file: &Path) -> Result<(), String> {
    use serde_json::{Map, Value};
    let key = std::fs::canonicalize(folder)
        .unwrap_or_else(|_| folder.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let mut root = match std::fs::read_to_string(file) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(o)) => o,
            _ => return Err(format!("{} is not a JSON object", file.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    let projects = root
        .entry("projects")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(projects) = projects.as_object_mut() else {
        return Err(format!(
            "\"projects\" in {} is not an object",
            file.display()
        ));
    };
    let entry = projects
        .entry(key)
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(entry) = entry.as_object_mut() else {
        return Err(format!(
            "the folder's entry in {} is not an object",
            file.display()
        ));
    };
    if entry.get("hasTrustDialogAccepted") == Some(&Value::Bool(true)) {
        return Ok(());
    }
    entry.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
    let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    let temp = file.with_extension(format!("json.tmp{}", std::process::id()));
    let write = std::fs::write(&temp, text).and_then(|()| {
        if let Ok(meta) = std::fs::metadata(file) {
            std::fs::set_permissions(&temp, meta.permissions())?;
        }
        std::fs::rename(&temp, file)
    });
    write.map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("cannot write {}: {e}", file.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_the_runtime_contract() {
        assert_eq!(::harness::contract::check(&Claude), Ok(()));
    }

    fn temp_home(name: &str) -> std::path::PathBuf {
        // Under the build folder, which belongs to the person running the tests,
        // not under a temp folder every user can write to.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");
        dir
    }

    fn read(home: &Path) -> serde_json::Value {
        let text = std::fs::read_to_string(home.join(".claude.json")).expect("file");
        serde_json::from_str(&text).expect("json")
    }

    #[test]
    fn a_missing_file_is_created_with_only_that_folder_trusted() {
        let home = temp_home("new");
        Claude.trust(Path::new("/work/a"), &home).expect("trust");
        assert_eq!(
            read(&home),
            serde_json::json!({"projects": {"/work/a": {"hasTrustDialogAccepted": true}}})
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_existing_file_keeps_its_other_projects_and_keys() {
        let home = temp_home("keep");
        std::fs::write(
            home.join(".claude.json"),
            r#"{"theme":"dark","projects":{"/other":{"hasTrustDialogAccepted":false,"allowedTools":["x"]},"/work/a":{"history":[1]}}}"#,
        )
        .expect("write");
        Claude.trust(Path::new("/work/a"), &home).expect("trust");
        assert_eq!(
            read(&home),
            serde_json::json!({"theme":"dark","projects":{
                "/other":{"hasTrustDialogAccepted":false,"allowedTools":["x"]},
                "/work/a":{"history":[1],"hasTrustDialogAccepted":true}}})
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_second_call_changes_nothing() {
        let home = temp_home("twice");
        Claude.trust(Path::new("/work/a"), &home).expect("trust");
        let file = home.join(".claude.json");
        let before = std::fs::read(&file).expect("read");
        let mtime = std::fs::metadata(&file)
            .and_then(|m| m.modified())
            .expect("mtime");
        Claude
            .trust(Path::new("/work/a"), &home)
            .expect("trust again");
        assert_eq!(std::fs::read(&file).expect("read"), before);
        assert_eq!(
            std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .expect("mtime"),
            mtime,
            "a trusted folder is not written again"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_malformed_file_is_an_error_and_is_not_overwritten() {
        let home = temp_home("bad");
        std::fs::write(home.join(".claude.json"), "{ not json").expect("write");
        let why = Claude
            .trust(Path::new("/work/a"), &home)
            .expect_err("error");
        assert!(why.contains(".claude.json"), "{why}");
        assert_eq!(
            std::fs::read_to_string(home.join(".claude.json")).expect("read"),
            "{ not json"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_folder_on_another_machine_is_trusted_by_the_command_line_there() {
        let program = Claude
            .trust_program(Path::new("/Users/vimes/watch"))
            .expect("a program");
        assert_eq!(
            program.argv,
            ["temet-work", "trust-folder", "claude", "/Users/vimes/watch"]
        );
    }

    fn brief() -> Brief {
        use ::harness::{IssueId, Role};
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
            provider: None,
            aws_region: None,
            background_model: None,
        }
    }

    #[test]
    fn the_brief_permission_is_the_permission_mode() {
        for permission in PERMISSIONS {
            let brief = Brief {
                permission: permission.into(),
                ..brief()
            };
            assert_eq!(
                Claude.program(&brief).argv,
                ["claude", "--permission-mode", permission, "do it"]
            );
        }
    }

    #[test]
    fn the_effort_reaches_the_argv_as_effort() {
        let brief = Brief {
            model: Some("opus".into()),
            effort: Some("xhigh".into()),
            ..brief()
        };
        assert_eq!(
            Claude.program(&brief).argv,
            [
                "claude",
                "--permission-mode",
                "auto",
                "--model",
                "opus",
                "--effort",
                "xhigh",
                "do it"
            ]
        );
        assert_eq!(Claude.takes().efforts, EFFORTS);
    }

    #[test]
    fn it_takes_its_aliases_and_claude_models_and_refuses_others() {
        let takes = Claude.takes();
        for model in ["opus", "fable", "opusplan", "claude-sonnet-4-6"] {
            assert_eq!(takes.check_model("claude", model), Ok(()), "{model}");
        }
        for model in [
            "anthropic.claude-sonnet-4-6",
            "us.anthropic.claude-sonnet-4-6",
            "eu.anthropic.claude-haiku-4-5-20251001-v1:0",
            "arn:aws:bedrock:us-east-2:123456789012:application-inference-profile/watch",
        ] {
            assert_eq!(takes.check_model("claude", model), Ok(()), "{model}");
        }
        assert_eq!(
            takes.check_model("claude", "gpt-5-codex"),
            Err(
                "gpt-5-codex is not a model claude takes; it takes opus, sonnet, haiku, fable, \
                 opusplan, default, claude-*, *anthropic.claude-*, arn:*:bedrock:*"
                    .into()
            )
        );
        assert_eq!(takes.providers, ["anthropic", "bedrock"]);
        assert_eq!(takes.check_provider("claude", "bedrock"), Ok(()));
        assert_eq!(
            takes.check_provider("claude", "vertex"),
            Err("provider vertex is not one claude takes; it takes anthropic, bedrock".into())
        );
        assert!(takes.check_effort("claude", "minimal").is_err());
        assert_eq!(takes.check_permission("claude", "dontAsk"), Ok(()));
    }

    /// The variables Bedrock adds, which an Anthropic agent never has.
    const BEDROCK_VARS: [&str; 4] = [
        "CLAUDE_CODE_USE_BEDROCK",
        "AWS_REGION",
        "ANTHROPIC_MODEL",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    ];

    /// A daemon's environment with the code host's sign-in and an AWS profile,
    /// region and session's keys.
    fn daemon(k: &str) -> Option<String> {
        Some(
            match k {
                "GITHUB_TOKEN" => "gh-vimes",
                "AWS_PROFILE" => "night-watch",
                "AWS_REGION" => "eu-west-2",
                "AWS_ACCESS_KEY_ID" => "AKIAVIMES",
                "AWS_SECRET_ACCESS_KEY" => "secret-of-the-watch",
                "AWS_SESSION_TOKEN" => "session-of-the-watch",
                "AWS_BEARER_TOKEN_BEDROCK" => "bearer-of-the-watch",
                "AWS_CONTAINER_AUTHORIZATION_TOKEN" => "container-of-the-watch",
                // Empty: not passed on.
                "AWS_DEFAULT_REGION" => "",
                _ => return None,
            }
            .to_string(),
        )
    }

    fn pairs(env: &[(String, String)]) -> Vec<(&str, &str)> {
        env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    fn on(provider: Option<&str>, model: &str) -> Brief {
        Brief {
            provider: provider.map(String::from),
            model: Some(model.into()),
            ..brief()
        }
    }

    #[test]
    fn on_bedrock_the_model_goes_to_anthropic_model_as_written_with_no_model_flag() {
        for model in [
            "anthropic.claude-sonnet-4-6",
            "us.anthropic.claude-sonnet-4-6",
            "arn:aws:bedrock:us-east-2:123456789012:application-inference-profile/watch",
        ] {
            let program = program_from(&on(Some("bedrock"), model), |_| None);
            assert_eq!(
                program.argv,
                ["claude", "--permission-mode", "auto", "do it"],
                "{model}"
            );
            assert_eq!(
                pairs(&program.env),
                [("CLAUDE_CODE_USE_BEDROCK", "1"), ("ANTHROPIC_MODEL", model)],
                "{model}"
            );
        }
    }

    #[test]
    fn on_bedrock_the_region_and_background_model_are_passed_when_named() {
        let brief = Brief {
            aws_region: Some("us-east-1".into()),
            background_model: Some("us.anthropic.claude-haiku-4-5-20251001-v1:0".into()),
            effort: Some("high".into()),
            ..on(Some("bedrock"), "us.anthropic.claude-sonnet-4-6")
        };
        let program = program_from(&brief, |_| None);
        assert_eq!(
            program.argv,
            [
                "claude",
                "--permission-mode",
                "auto",
                "--effort",
                "high",
                "do it"
            ]
        );
        assert_eq!(
            pairs(&program.env),
            [
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("AWS_REGION", "us-east-1"),
                ("ANTHROPIC_MODEL", "us.anthropic.claude-sonnet-4-6"),
                (
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                    "us.anthropic.claude-haiku-4-5-20251001-v1:0"
                ),
            ]
        );
    }

    #[test]
    fn on_bedrock_the_daemons_aws_sign_in_is_passed_on_and_a_named_region_replaces_its_own() {
        let bedrock = on(Some("bedrock"), "us.anthropic.claude-sonnet-4-6");
        assert_eq!(
            pairs(&program_from(&bedrock, daemon).env),
            [
                ("GITHUB_TOKEN", "gh-vimes"),
                ("AWS_PROFILE", "night-watch"),
                ("AWS_REGION", "eu-west-2"),
                ("AWS_ACCESS_KEY_ID", "AKIAVIMES"),
                ("AWS_SECRET_ACCESS_KEY", "secret-of-the-watch"),
                ("AWS_SESSION_TOKEN", "session-of-the-watch"),
                ("AWS_BEARER_TOKEN_BEDROCK", "bearer-of-the-watch"),
                (
                    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
                    "container-of-the-watch"
                ),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("ANTHROPIC_MODEL", "us.anthropic.claude-sonnet-4-6"),
            ]
        );
        let named = Brief {
            aws_region: Some("us-east-1".into()),
            ..bedrock
        };
        let env = program_from(&named, daemon).env;
        let regions: Vec<&str> = env
            .iter()
            .filter(|(k, _)| k == "AWS_REGION")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(regions, ["us-east-1"], "the config's region, once");
    }

    #[test]
    fn an_anthropic_agent_gets_its_model_as_a_flag_and_no_bedrock_or_aws_variable() {
        for provider in [None, Some("anthropic")] {
            let brief = Brief {
                aws_region: Some("us-east-1".into()),
                background_model: Some("haiku".into()),
                ..on(provider, "opus")
            };
            let program = program_from(&brief, daemon);
            assert_eq!(
                program.argv,
                [
                    "claude",
                    "--permission-mode",
                    "auto",
                    "--model",
                    "opus",
                    "do it"
                ],
                "{provider:?}"
            );
            assert_eq!(
                pairs(&program.env),
                [("GITHUB_TOKEN", "gh-vimes")],
                "{provider:?}"
            );
            assert!(
                program
                    .env
                    .iter()
                    .all(|(k, _)| !BEDROCK_VARS.contains(&k.as_str()) && !k.starts_with("AWS_")),
                "{provider:?}"
            );
        }
    }

    #[test]
    fn a_programs_debug_form_holds_no_secret_value() {
        let program = program_from(
            &on(Some("bedrock"), "us.anthropic.claude-sonnet-4-6"),
            daemon,
        );
        let shown = format!("{program:?}");
        for secret in [
            "secret-of-the-watch",
            "session-of-the-watch",
            "bearer-of-the-watch",
            "container-of-the-watch",
            "gh-vimes",
        ] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(
            shown.contains("night-watch"),
            "a profile's name is shown: {shown}"
        );
    }

    #[test]
    fn the_session_id_the_brief_names_reaches_the_argv() {
        let brief = Brief {
            model: Some("opus".into()),
            session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
            ..brief()
        };
        assert_eq!(
            Claude.program(&brief).argv,
            [
                "claude",
                "--permission-mode",
                "auto",
                "--model",
                "opus",
                "--session-id",
                "1b4e28ba-2fa1-41d2-883f-0016d3cca427",
                "do it"
            ]
        );
        assert!(Claude.takes_session_id());
    }

    #[test]
    fn a_session_is_read_by_the_command_line_on_its_machine_and_only_with_an_id() {
        let mut session = Session {
            folder: Some("/srv/pseudopolis-yard/watch".into()),
            started_ms: Some(1_795_000_000_000),
            task_sha256: None,
            session_id: None,
        };
        assert_eq!(Claude.usage_program(&session), None);
        session.session_id = Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into());
        let program = Claude.usage_program(&session).expect("a program");
        assert_eq!(
            program.argv,
            [
                "temet-work",
                "agent-usage",
                "claude",
                "--folder",
                "/srv/pseudopolis-yard/watch",
                "--started",
                "1795000000000",
                "--session-id",
                "1b4e28ba-2fa1-41d2-883f-0016d3cca427"
            ]
        );
    }
}
