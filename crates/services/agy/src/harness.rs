//! Antigravity CLI sessions: `agy [PERMISSION FLAGS] [--model M] [--effort E]
//! [--settings JSON]` starts an interactive session, and `--prompt-interactive TASK`
//! gives it a first prompt. The settings trust the brief's folder for that session.

use ::harness::{Brief, Harness, Program, Takes};
use std::path::Path;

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
        folder: Option<&Path>,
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
        if let Some(settings) = settings(folder) {
            argv.extend(["--settings".into(), settings]);
        }
        Program {
            argv,
            env: ::harness::passed_on_env(),
        }
    }

    fn fresh(brief: &Brief) -> Program {
        Self::base(
            &brief.permission,
            brief.model.as_deref(),
            brief.effort.as_deref(),
            brief.folder.as_deref(),
        )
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

/// The settings of one session, which agy never saves: `folder` is trusted.
fn settings(folder: Option<&Path>) -> Option<String> {
    let folder = folder.filter(|f| !f.as_os_str().is_empty())?;
    Some(serde_json::json!({ "trustedWorkspaces": [folder.to_string_lossy()] }).to_string())
}

mod endpoint;
mod input;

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

    fn schedule_program(&self, brief: &::harness::ScheduleBrief) -> Result<Program, String> {
        Ok(Self::prompted(
            Self::base(
                &brief.permission,
                brief.model.as_deref(),
                brief.effort.as_deref(),
                Some(&brief.folder),
            ),
            &brief.task,
        ))
    }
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
                vec![
                    skip,
                    "--model",
                    "gemini-4-neon",
                    "--effort",
                    "low",
                    "--settings",
                    r#"{"trustedWorkspaces":["/srv/the \"lamp\" yard"]}"#,
                ],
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
            let bare = [&["agy"][..], &args].concat();
            let prompted = [&bare[..], &["--prompt-interactive", "Mend the clock"]].concat();
            assert_eq!(Agy.interactive(&brief).unwrap().argv, bare, "{case}");
            assert_eq!(Agy.program(&brief).argv, prompted, "{case}");
            let scheduled = Agy.schedule_program(&schedule).unwrap();
            assert_eq!(scheduled.argv, prompted, "{case}");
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
