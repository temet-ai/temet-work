//! Antigravity CLI sessions: `agy [PERMISSION FLAGS] [--model M] [--effort E]
//! --settings JSON`, with `--prompt-interactive TASK` for a first prompt. The settings
//! trust the brief's folder and name the status line that keeps the conversation's id.

use ::harness::{Brief, Harness, Program, Resume, Session, Takes};
use std::path::{Path, PathBuf};

/// The efforts of a model that takes all four.
const FOUR: &[&str] = &["low", "medium", "high", "xhigh"];

/// The efforts every model takes.
const THREE: &[&str] = &["low", "medium", "high"];

/// Each model agy takes, by its exact name, and its efforts from lowest to highest.
/// agy runs another model without a word for a name or a pair it does not know.
pub const MODELS: [(&str, &[&str]); 5] = [
    ("gemini-4-neon", FOUR),
    ("gemini-4-hydrogen", FOUR),
    ("gemini-4-carbon", THREE),
    ("claude-opus-5-5", THREE),
    ("claude-sonnet-5-5", THREE),
];

/// Each `permission` value it takes and the flags it starts with.
pub const PERMISSIONS: [(&str, &[&str]); 5] = [
    ("default", &[]),
    ("acceptEdits", &["--mode", "accept-edits"]),
    ("plan", &["--mode", "plan"]),
    ("auto", &["--dangerously-skip-permissions"]),
    ("bypassPermissions", &["--dangerously-skip-permissions"]),
];

/// The Antigravity CLI service.
#[derive(Default)]
pub struct Agy;

impl Agy {
    fn base(
        permission: &str,
        model: Option<&str>,
        effort: Option<&str>,
        settings: Option<String>,
    ) -> Program {
        let flags = PERMISSIONS
            .iter()
            .find(|(p, _)| *p == permission)
            .map_or(&[][..], |(_, flags)| flags);
        let mut argv = vec!["agy".to_string()];
        argv.extend(flags.iter().map(|f| f.to_string()));
        if let Some(model) = model {
            argv.extend(["--model".into(), model.into()]);
        }
        if let Some(effort) = effort {
            argv.extend(["--effort".into(), effort_for(model, effort).into()]);
        }
        if let Some(settings) = settings {
            argv.extend(["--settings".into(), settings]);
        }
        Program {
            argv,
            env: ::harness::passed_on_env(),
        }
    }

    fn fresh(brief: &Brief) -> Program {
        let mut settings = trusted(brief.folder.as_deref());
        settings.insert("statusLine".into(), statusline::settings());
        let mut program = Self::base(
            &brief.permission,
            brief.model.as_deref(),
            brief.effort.as_deref(),
            Some(serde_json::Value::Object(settings).to_string()),
        );
        program.env.push((
            statusline::TASK_VAR.into(),
            ::harness::task_sha256(&brief.task),
        ));
        program
    }

    fn prompted(mut program: Program, task: &str) -> Program {
        program
            .argv
            .extend(["--prompt-interactive".into(), task.into()]);
        program
    }
}

/// The effort `model` runs at for `effort`: its highest for one it lacks. With no
/// model, every model's efforts count; one outside [`MODELS`] gets it as written.
fn effort_for<'a>(model: Option<&str>, effort: &'a str) -> &'a str {
    let efforts = match model {
        None => THREE,
        Some(model) => match MODELS.iter().find(|(m, _)| *m == model) {
            Some((_, efforts)) => efforts,
            None => return effort,
        },
    };
    match efforts.last() {
        Some(highest) if !efforts.contains(&effort) => highest,
        _ => effort,
    }
}

/// The settings of one session that trust `folder`, which agy never saves.
fn trusted(folder: Option<&Path>) -> serde_json::Map<String, serde_json::Value> {
    folder
        .filter(|f| !f.as_os_str().is_empty())
        .map(|f| ("trustedWorkspaces".into(), vec![f.to_string_lossy()].into()))
        .into_iter()
        .collect()
}

/// agy's own folder on this machine.
fn home() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".gemini/antigravity-cli"))
}

fn state_folder() -> Option<PathBuf> {
    statusline::state_folder(|k| std::env::var(k).ok())
}

mod endpoint;
mod input;
mod session;
mod statusline;

pub fn readiness() -> ::harness::session::Adapter {
    ::harness::session::Adapter::endpoint(endpoint::resolve)
}

impl Harness for Agy {
    fn id(&self) -> &'static str {
        "agy"
    }

    fn takes(&self) -> Takes {
        Takes {
            models: MODELS.iter().map(|(m, _)| m.to_string()).collect(),
            efforts: FOUR.iter().map(|e| e.to_string()).collect(),
            permissions: PERMISSIONS.iter().map(|(p, _)| p.to_string()).collect(),
        }
    }

    fn input_check(&self) -> Option<::harness::InputCheck> {
        Some(::harness::InputCheck(input::input_box))
    }

    fn interactive(&self, brief: &Brief) -> Option<Program> {
        Some(Self::fresh(brief))
    }

    fn program(&self, brief: &Brief) -> Program {
        Self::prompted(Self::fresh(brief), &brief.task)
    }

    /// The start's own flags, then `--conversation ID --prompt-interactive MESSAGE`.
    fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
        let mut program = Self::fresh(brief);
        program
            .argv
            .extend(["--conversation".into(), resume.session_id.clone()]);
        Some(Self::prompted(program, &resume.message))
    }

    /// The id in the record its status line kept ([`session::find`]).
    fn found_session_id(&self, session: &Session) -> Option<String> {
        session::find(&state_folder()?, session)
    }

    /// `temet-work agent-usage agy ...`, which finds the session's id, for a session
    /// whose id is not known and whose folder, start and task are.
    fn usage_program(&self, session: &Session) -> Option<Program> {
        let findable = session.session_id.is_none()
            && session.folder.is_some()
            && session.started_ms.is_some()
            && session.task_sha256.is_some();
        findable.then(|| ::harness::usage_program(self.id(), session))
    }

    /// Whether its record names `folder` and its file is there ([`session::has_session`]).
    fn has_session(&self, folder: &Path, id: &str) -> Result<(), String> {
        let (Some(home), Some(state)) = (home(), state_folder()) else {
            return Err("HOME is not set".into());
        };
        session::has_session(&home, &state, folder, id)
    }

    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        Some(::harness::has_session_program(self.id(), folder, id))
    }

    fn schedule_program(&self, brief: &::harness::ScheduleBrief) -> Result<Program, String> {
        let trusted = trusted(Some(&brief.folder));
        let settings =
            (!trusted.is_empty()).then(|| serde_json::Value::Object(trusted).to_string());
        Ok(Self::prompted(
            Self::base(
                &brief.permission,
                brief.model.as_deref(),
                brief.effort.as_deref(),
                settings,
            ),
            &brief.task,
        ))
    }
}

/// agy's status line keeps the id of each conversation ([`statusline`]).
impl ::harness::StatusLines for Agy {
    fn id(&self) -> &'static str {
        "agy"
    }

    /// Keeps the conversation's record of `input` and runs the person's own status
    /// line command ([`statusline::run`]).
    fn status_line(
        &self,
        input: &[u8],
        state: &Path,
        now_ms: u64,
    ) -> Option<::harness::StatusLine> {
        let task = std::env::var(statusline::TASK_VAR).ok();
        let at = statusline::At {
            state,
            home: &home()?,
            task: task.as_deref(),
            now_ms,
            nested: std::env::var_os(statusline::NESTED_VAR).is_some(),
        };
        Some(statusline::run(input, &at, &mut statusline::Machine))
    }
}

/// An empty folder for the test `name`, under the build folder.
#[cfg(test)]
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target/tw-test")
        .join(format!("agy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::harness::{IssueId, Role, ScheduleBrief};

    /// A permission, model, effort and folder, and the arguments they give.
    type Case<'a> = (
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        &'a str,
        Vec<&'a str>,
    );

    #[test]
    fn each_permission_model_effort_and_folder_gives_its_arguments() {
        let skip = "--dangerously-skip-permissions";
        let mut cases: Vec<Case> = vec![
            ("default", None, None, "", vec![]),
            (
                "acceptEdits",
                None,
                None,
                "",
                vec!["--mode", "accept-edits"],
            ),
            ("plan", None, None, "", vec!["--mode", "plan"]),
            ("auto", None, None, "", vec![skip]),
            ("bypassPermissions", None, None, "", vec![skip]),
            ("dontAsk", None, None, "", vec![]),
            (
                "default",
                None,
                Some("medium"),
                "",
                vec!["--effort", "medium"],
            ),
            ("default", None, Some("xhigh"), "", vec!["--effort", "high"]),
            (
                "auto",
                Some("gemini-4-neon"),
                Some("low"),
                "/srv/the \"lamp\" yard",
                vec![skip, "--model", "gemini-4-neon", "--effort", "low"],
            ),
        ];
        for (model, highest) in [
            ("gemini-4-neon", "xhigh"),
            ("gemini-4-hydrogen", "xhigh"),
            ("gemini-4-carbon", "high"),
            ("claude-opus-5-5", "high"),
            ("claude-sonnet-5-5", "high"),
        ] {
            for (asked, runs) in [
                ("low", "low"),
                ("medium", "medium"),
                ("high", "high"),
                ("xhigh", highest),
            ] {
                let args = vec!["--model", model, "--effort", runs];
                cases.push(("default", Some(model), Some(asked), "", args));
            }
        }
        for (permission, model, effort, folder, args) in cases {
            let case = format!("{permission} {model:?} {effort:?} {folder}");
            let brief = Brief {
                role: Role::Author,
                issue: Some(IssueId::new("ankh-morpork/watch", "12")),
                task: "Mend the clock".into(),
                runtime: Some("agy".into()),
                model: model.map(String::from),
                effort: effort.map(String::from),
                permission: permission.into(),
                folder: (!folder.is_empty()).then(|| folder.into()),
                session_id: None,
                compact_at: None,
                subagent_model: None,
                sandbox: None,
            };
            let schedule = ScheduleBrief {
                task: brief.task.clone(),
                folder: folder.into(),
                permission: permission.into(),
                model: brief.model.clone(),
                effort: brief.effort.clone(),
                ..Default::default()
            };
            let resume = Resume {
                by_person: false,
                from: ::harness::AgentId::new("author-1"),
                session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
                message: "Carry on with \"the clock\"\nand its 'bell'.".into(),
                messages: Vec::new(),
            };
            let trusted = match folder {
                "" => serde_json::json!({}),
                _ => serde_json::json!({"trustedWorkspaces": [folder]}),
            };
            let mut own = trusted.clone();
            own["statusLine"] = serde_json::json!({
                "type": "command",
                "command": r#""${TEMET_WORK_BIN:-temet-work}" statusline agy"#,
                "stack_with_default": true,
            });
            let start = ["--prompt-interactive", "Mend the clock"];
            let carry_on = [
                "--conversation",
                &resume.session_id,
                "--prompt-interactive",
                &resume.message,
            ];
            let programs = [
                (Agy.interactive(&brief).unwrap(), &own, &[][..]),
                (Agy.program(&brief), &own, &start),
                (
                    Agy.resume_program(&brief, &resume).unwrap(),
                    &own,
                    &carry_on,
                ),
                (Agy.schedule_program(&schedule).unwrap(), &trusted, &start),
            ];
            let digest = ::harness::task_sha256("Mend the clock");
            for (program, settings, last) in programs {
                let mut argv = program.argv;
                if let Some(at) = argv.iter().position(|a| a == "--settings") {
                    let given: Vec<String> = argv.drain(at..at + 2).collect();
                    let given: serde_json::Value = serde_json::from_str(&given[1]).unwrap();
                    assert_eq!(given, *settings, "{case}");
                } else {
                    assert_eq!(*settings, serde_json::json!({}), "{case}");
                }
                assert_eq!(argv, [&["agy"][..], &args, last].concat(), "{case}");
                let task = program.env.iter().find(|(k, _)| k == statusline::TASK_VAR);
                let kept = settings.get("statusLine").map(|_| &digest);
                assert_eq!(task.map(|(_, v)| v), kept, "{case}");
            }
        }
        let takes = Agy.takes();
        for (model, _) in MODELS {
            assert_eq!(takes.check_model("agy", model), Ok(()), "{model}");
        }
        for replaced in ["claude-sonnet-5-5-low", "gemini-4-neon-high", "gemini-*"] {
            assert!(takes.check_model("agy", replaced).is_err(), "{replaced}");
        }
        assert!(takes.check_permission("agy", "dontAsk").is_err());
    }

    #[test]
    fn the_settings_document_lists_each_model_and_its_efforts() {
        let documented: Vec<String> = include_str!("../../../../docs/settings.md")
            .lines()
            .skip_while(|l| *l != "| Model of `agy` | Efforts |")
            .skip(2)
            .take_while(|l| l.starts_with('|'))
            .map(String::from)
            .collect();
        let taken = MODELS.map(|(model, efforts)| {
            let efforts: Vec<_> = efforts.iter().map(|e| format!("`{e}`")).collect();
            format!("| `{model}` | {} |", efforts.join(", "))
        });
        assert_eq!(documented, taken);
    }
}
