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
//! An agent under an account the machine file declares runs with `CODEX_HOME`
//! set to the account's folder, where the person signed in with `CODEX_HOME`
//! set ([`Codex::account_var`]). Codex asks whether to trust a folder the
//! first time it runs there, so for such an agent [`Codex::trust`] writes
//! `[projects."PATH"] trust_level = "trusted"` into `config.toml` in that
//! folder. An agent on the daemon's own sign-in is not trusted that way:
//! `~/.codex/config.toml` is the person's own file, which temet-work does not
//! write. `codex login status` says whether the folder is signed in
//! ([`Codex::signed_in`]).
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

    /// The files Codex loads: its config folder (`CODEX_HOME` in the start's
    /// environment, else `~/.codex`) and the work folder's `AGENTS.md` and
    /// `.codex` folder ([`corpus`]).
    fn corpus(&self, ask: &::harness::Ask) -> ::harness::Spec {
        corpus(ask)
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

    /// Codex keeps its sign-in in the folder `CODEX_HOME` names.
    fn account_var(&self) -> Option<String> {
        Some(ACCOUNT_VAR.into())
    }

    /// The folder `CODEX_HOME` names, else `~/.codex`.
    fn home(&self) -> Option<std::path::PathBuf> {
        usage::home()
    }

    /// Only an account's folder: `~/.codex/config.toml` is the person's own.
    fn trusts_only_accounts(&self) -> bool {
        true
    }

    /// `[projects."FOLDER"] trust_level = "trusted"` in `config.toml` under
    /// `home` ([`trust_folder`]).
    fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
        trust_folder(folder, &home.join("config.toml"))
    }

    /// `temet-work trust-folder codex PATH`, which runs [`Codex::trust`] on the
    /// folder's machine, with `CODEX_HOME` set to the agent's account folder.
    fn trust_program(&self, folder: &Path) -> Option<Program> {
        Some(::harness::trust_folder_program(self.id(), folder))
    }

    /// `codex login status` exits 0 when the folder `CODEX_HOME` names is
    /// signed in; its text is not read, since only the exit is documented.
    fn signed_in(&self) -> Result<::harness::SignIn, String> {
        let out = std::process::Command::new("codex")
            .args(["login", "status"])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot run codex login status: {e}"))?;
        if out.status.success() {
            return Ok(::harness::SignIn::yes());
        }
        let said = [&out.stdout, &out.stderr]
            .iter()
            .flat_map(|b| {
                String::from_utf8_lossy(b)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .collect::<Vec<_>>()
            })
            .find(|l| !l.is_empty());
        Ok(::harness::SignIn::no(format!(
            "codex login status exited {}{}",
            out.status
                .code()
                .map_or_else(|| "on a signal".into(), |c| c.to_string()),
            said.map_or_else(String::new, |s| format!(": {s}"))
        )))
    }
}

/// The variable that names the folder Codex keeps its sign-in in.
pub const ACCOUNT_VAR: &str = "CODEX_HOME";

/// What Codex loads, for the manifest of the corpus an agent or a step ran
/// under. The config folder is the one `CODEX_HOME` names in the start's
/// environment, else `~/.codex`.
pub fn corpus(ask: &::harness::Ask) -> ::harness::Spec {
    use ::harness::{Dir, Rule};
    let dir = ask
        .env
        .iter()
        .find(|(k, v)| k == ACCOUNT_VAR && !v.is_empty())
        .map_or_else(|| Dir::Home(".codex".into()), |(_, v)| Dir::Path(v.clone()));
    ::harness::Spec {
        dir: Some(dir),
        config: vec![
            Rule::at("", "AGENTS.md"),
            Rule::at("", "config.toml"),
            Rule::below("prompts", "*.md"),
            Rule::below("skills", "SKILL.md"),
        ],
        work: vec![
            Rule::at("", "AGENTS.md"),
            Rule::at(".codex", "config.toml"),
            Rule::below(".codex/prompts", "*.md"),
            Rule::below(".codex/skills", "SKILL.md"),
        ],
    }
}

/// A session of Codex that runs a corpus variant takes its config and work
/// pieces ([`variant_edits`]).
impl ::harness::Corpus for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }

    /// The variant's `CODEX_HOME`: `config.toml` is a copy, so the trust step
    /// and Codex write into the copy; `auth.json` is a link to the login
    /// folder's, which Codex resolves when it refreshes the token; `sessions`
    /// is the login folder's. The login folder is `CODEX_HOME` for an account,
    /// else `~/.codex`.
    fn corpus_layout(
        &self,
        base: &::harness::corpus::Base,
    ) -> Result<::harness::corpus::Layout, String> {
        let folder = base.folder_or(".codex");
        Ok(::harness::corpus::Layout {
            copy: vec![("config.toml".into(), folder.join("config.toml"))],
            credentials: vec!["auth.json".into()],
            credentials_missing: format!(
                "the login folder {} has no auth.json: Codex keeps this login in the system \
                 keyring, and a variant session needs it in a file; sign in again with \
                 cli_auth_credentials_store = \"file\" in that folder's config.toml",
                folder.display()
            ),
            sessions: vec!["sessions".into()],
            base: folder,
            ..::harness::corpus::Layout::default()
        })
    }

    fn variant_edits(
        &self,
        layout: &::harness::corpus::Layout,
        work_folder: Option<&Path>,
        pieces: &[::harness::Piece],
    ) -> Result<Vec<::harness::corpus::Edit>, String> {
        variant_edits(layout, work_folder, pieces)
    }
}

/// The edits a variant's pieces come to for Codex.
///
/// Config pieces are plain edits of the folder. Codex loads one global file
/// from `CODEX_HOME`, the first of `AGENTS.override.md` and `AGENTS.md` that
/// is not empty, and the project's `AGENTS.md` files from the work folder.
/// A work piece on `AGENTS.md` therefore never changes the work folder:
/// withholding or replacing it sets `project_doc_max_bytes = 0` in the variant's
/// `config.toml`, which turns off every project doc (nested files, project
/// overrides and fallback names too), and replacing or adding writes the
/// replacement into the variant's `AGENTS.override.md`, after the global text
/// the login folder gives, so it is loaded whichever file the login folder
/// uses. `cli_auth_credentials_store = "file"` is set always, so Codex reads
/// the linked `auth.json`, never a keyring entry keyed by the variant's folder.
///
/// A variant that changes the global file itself (a config piece on `AGENTS.md`
/// or `AGENTS.override.md`) together with a work piece on `AGENTS.md` is
/// refused: Codex loads only one of them, and a variant that needs both is two
/// variants. So is a config piece that adds to or replaces `AGENTS.md` where
/// the login folder's `AGENTS.override.md` is not empty, since Codex would never
/// load it. Every other work path is refused.
pub fn variant_edits(
    layout: &::harness::corpus::Layout,
    work_folder: Option<&Path>,
    pieces: &[::harness::Piece],
) -> Result<Vec<::harness::corpus::Edit>, String> {
    use ::harness::corpus::{Edit, config_edits, read_optional};
    use ::harness::{Do, Place};
    let mut edits = config_edits(layout, pieces)?;
    let global = |name: &str| read_optional(&layout.base.join(name));
    let work: Vec<&::harness::Piece> = pieces.iter().filter(|p| p.place == Place::Work).collect();
    let config_global = pieces.iter().find(|p| {
        p.place == Place::Config && matches!(p.path.as_str(), "AGENTS.md" | "AGENTS.override.md")
    });
    if let Some(bad) = work.iter().find(|p| p.path != "AGENTS.md") {
        return Err(format!(
            "work piece {} {}: Codex reads only AGENTS.md from the work folder, and a variant \
             carries no other path",
            bad.action.word(),
            bad.path
        ));
    }
    if let (Some(work), Some(config)) = (work.first(), config_global) {
        return Err(format!(
            "work piece {} AGENTS.md and config piece {} {} cannot be in one variant: Codex loads \
             only the first of AGENTS.override.md and AGENTS.md that is not empty from its \
             home, and a variant that needs both is two variants",
            work.action.word(),
            config.action.word(),
            config.path
        ));
    }
    if let Some(config) = pieces
        .iter()
        .find(|p| p.place == Place::Config && p.path == "AGENTS.md" && p.action != Do::Withhold)
        && !global("AGENTS.override.md")?.trim().is_empty()
    {
        return Err(format!(
            "config piece {} AGENTS.md would never be loaded: the login folder's \
             AGENTS.override.md is not empty, and Codex loads it first",
            config.action.word()
        ));
    }
    let mut no_project_docs = false;
    for piece in &work {
        if work_folder.is_none() {
            return Err(format!(
                "work piece {} AGENTS.md needs a work folder, and this agent has none",
                piece.action.word()
            ));
        }
        if piece.action != Do::Add {
            no_project_docs = true;
        }
        if piece.action != Do::Withhold {
            let held = if global("AGENTS.override.md")?.trim().is_empty() {
                global("AGENTS.md")?
            } else {
                global("AGENTS.override.md")?
            };
            let text = piece.text.clone().unwrap_or_default();
            let text = if held.trim().is_empty() {
                text
            } else {
                format!("{}\n\n{text}", held.trim_end())
            };
            edits.push(Edit::Write {
                path: "AGENTS.override.md".into(),
                text,
            });
        }
    }
    let held = edits.iter().rev().find_map(|e| match e {
        Edit::Write { path, text } if path == "config.toml" => Some(text.clone()),
        Edit::Withhold { path } if path == "config.toml" => Some(String::new()),
        _ => None,
    });
    let config = match held {
        Some(text) => text,
        None => layout
            .copy
            .iter()
            .find(|(name, _)| name == "config.toml")
            .map(|(_, from)| read_optional(from))
            .transpose()?
            .unwrap_or_default(),
    };
    edits.retain(|e| e.path() != "config.toml");
    edits.push(Edit::Write {
        path: "config.toml".into(),
        text: with_corpus_config(&config, no_project_docs)?,
    });
    Ok(edits)
}

/// `config` with the keys a variant folder needs: Codex reads its sign-in from
/// the file, and no project docs when `no_project_docs`. The file's comments
/// and other keys stay.
fn with_corpus_config(config: &str, no_project_docs: bool) -> Result<String, String> {
    use toml_edit::{DocumentMut, value};
    let mut doc: DocumentMut = config
        .parse()
        .map_err(|e| format!("config.toml is not TOML: {e}"))?;
    doc["cli_auth_credentials_store"] = value("file");
    if no_project_docs {
        doc["project_doc_max_bytes"] = value(0);
    }
    Ok(doc.to_string())
}

/// Marks `folder` trusted in Codex's `config.toml` at `file`:
/// `[projects."PATH"] trust_level = "trusted"`, with the folder as the system
/// resolves it. Only that entry is touched: the file's comments and other keys
/// stay, a folder already trusted leaves the file as it is, and the file is
/// replaced whole (a temporary file, then a rename). A file that is not TOML is
/// an error and is not overwritten.
pub fn trust_folder(folder: &Path, file: &Path) -> Result<(), String> {
    use toml_edit::{DocumentMut, Item, Table, value};
    let key = std::fs::canonicalize(folder)
        .unwrap_or_else(|_| folder.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| format!("{} is not TOML: {e}", file.display()))?;
    let projects = doc
        .entry("projects")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_mut()
        .ok_or_else(|| format!("\"projects\" in {} is not a table", file.display()))?;
    let entry = projects
        .entry(&key)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| format!("the folder's entry in {} is not a table", file.display()))?;
    if entry.get("trust_level").and_then(Item::as_str) == Some("trusted") {
        return Ok(());
    }
    entry.insert("trust_level", value("trusted"));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    let temp = file.with_extension(format!("toml.tmp{}", std::process::id()));
    let write = std::fs::write(&temp, doc.to_string()).and_then(|()| {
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
            sandbox: None,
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
            messages: Vec::new(),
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

#[cfg(test)]
mod corpus_tests {
    use super::corpus;
    use ::harness::{AgentId, Ask, Dir, MachineId, ProjectId, Rule, Subject};

    fn ask(env: &[(&str, &str)]) -> Ask {
        Ask {
            subject: Subject::Agent {
                agent: AgentId::new("agent-1"),
            },
            project: ProjectId::new("ankh-morpork/watch"),
            runtime: "codex".into(),
            machine: MachineId::new("pseudopolis"),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            folder: Some("/work/watch".into()),
            base: Some("abc123".into()),
        }
    }

    #[test]
    fn without_codex_home_the_home_folder_is_read() {
        let spec = corpus(&ask(&[]));
        assert_eq!(spec.dir, Some(Dir::Home(".codex".into())));
        assert_eq!(
            spec.config,
            vec![
                Rule::at("", "AGENTS.md"),
                Rule::at("", "config.toml"),
                Rule::below("prompts", "*.md"),
                Rule::below("skills", "SKILL.md"),
            ]
        );
        assert_eq!(
            spec.work,
            vec![
                Rule::at("", "AGENTS.md"),
                Rule::at(".codex", "config.toml"),
                Rule::below(".codex/prompts", "*.md"),
                Rule::below(".codex/skills", "SKILL.md"),
            ]
        );
    }

    #[test]
    fn the_codex_home_the_start_names_is_read_and_an_empty_one_is_not() {
        let named = corpus(&ask(&[("CODEX_HOME", "/home/vimes/.codex-watch")]));
        assert_eq!(
            named.dir,
            Some(Dir::Path("/home/vimes/.codex-watch".into()))
        );
        let empty = corpus(&ask(&[("CODEX_HOME", "")]));
        assert_eq!(empty.dir, Some(Dir::Home(".codex".into())));
    }

    #[test]
    fn the_agents_secret_is_not_needed_and_no_other_variable_changes_the_spec() {
        let noisy = corpus(&ask(&[
            ("GITHUB_TOKEN", "secret"),
            ("HTTPS_PROXY", "http://p"),
        ]));
        assert_eq!(corpus(&ask(&[])), noisy);
    }
}

#[cfg(test)]
mod trust_tests {
    use std::path::{Path, PathBuf};

    use super::trust_folder;

    fn temp(name: &str) -> PathBuf {
        // Under the build folder, which belongs to the person running the tests.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("watch")).expect("test dir");
        dir
    }

    fn key(dir: &Path) -> String {
        std::fs::canonicalize(dir.join("watch"))
            .expect("the folder")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn a_missing_file_is_made_with_the_folders_entry() {
        let dir = temp("missing");
        let file = dir.join("home/config.toml");
        trust_folder(&dir.join("watch"), &file).expect("trusted");
        let doc: toml_edit::DocumentMut = std::fs::read_to_string(&file)
            .expect("written")
            .parse()
            .expect("toml");
        assert_eq!(
            doc["projects"][key(&dir).as_str()]["trust_level"].as_str(),
            Some("trusted")
        );
    }

    #[test]
    fn the_persons_comments_and_other_keys_stay_and_a_trusted_folder_is_left_alone() {
        let dir = temp("kept");
        let file = dir.join("config.toml");
        let before = "# Sam's own settings\nmodel = \"gpt-5\"\n\n[projects.\"/home/vimes/rota\"]\ntrust_level = \"untrusted\"\n";
        std::fs::write(&file, before).expect("written");
        trust_folder(&dir.join("watch"), &file).expect("trusted");
        let after = std::fs::read_to_string(&file).expect("read");
        assert!(after.starts_with(before), "{after}");
        assert!(
            after.contains(&format!("[projects.\"{}\"]", key(&dir))),
            "{after}"
        );
        trust_folder(&dir.join("watch"), &file).expect("trusted again");
        assert_eq!(std::fs::read_to_string(&file).expect("read"), after);
    }

    #[test]
    fn a_file_that_is_not_toml_is_refused_and_left_as_it_was() {
        let dir = temp("broken");
        let file = dir.join("config.toml");
        std::fs::write(&file, "model = = \"gpt-5\"\n").expect("written");
        let why = trust_folder(&dir.join("watch"), &file).expect_err("refused");
        assert!(why.contains("is not TOML"), "{why}");
        assert_eq!(
            std::fs::read_to_string(&file).expect("read"),
            "model = = \"gpt-5\"\n"
        );
    }
}

#[cfg(test)]
mod variant_tests;
