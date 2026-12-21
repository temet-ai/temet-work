//! Codex sessions start with the task as their first prompt and a terminal title
//! showing the thread, project and run state. [`Codex::usage`] reads their
//! context and usage ([`usage`]).

use std::path::Path;

use ::harness::{Brief, Harness, Program, Reading, Session, Takes};

pub mod input;
mod transcript;
pub mod usage;

/// The models Codex takes, as patterns.
pub const MODELS: [&str; 5] = ["gpt-*", "o1*", "o3*", "o4*", "codex-*"];

/// The efforts `model_reasoning_effort` takes.
pub const EFFORTS: [&str; 5] = ["minimal", "low", "medium", "high", "xhigh"];

/// Each `permission` value and the flags it starts Codex with.
pub const PERMISSIONS: [(&str, &[&str]); 6] = [
    ("default", &[]),
    (
        "acceptEdits",
        &[
            "--sandbox",
            "workspace-write",
            "--ask-for-approval",
            "on-request",
        ],
    ),
    (
        "plan",
        &["--sandbox", "read-only", "--ask-for-approval", "never"],
    ),
    ("auto", &["--approve-for-me"]),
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
        Self::base(&brief.permission, &brief.model, &brief.effort)
    }
    fn base(permission: &str, model: &Option<String>, effort: &Option<String>) -> Vec<String> {
        let mut argv = vec!["codex".to_string()];
        argv.extend(Self::permission(permission).iter().map(|f| f.to_string()));
        if let Some(model) = model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(effort) = effort {
            argv.push("-c".into());
            argv.push(format!("model_reasoning_effort={effort}"));
        }
        argv.push("-c".into());
        argv.push(r#"tui.terminal_title=["thread-title","project-name","run-state"]"#.into());
        argv
    }

    fn fresh(brief: &Brief) -> Program {
        Program {
            argv: Self::argv(brief),
            env: ::harness::passed_on_env(),
        }
    }
}

mod endpoint;

pub fn readiness() -> ::harness::session::Adapter {
    ::harness::session::Adapter {
        checks_sign_in: true,
        ..::harness::session::Adapter::endpoint(endpoint::resolve)
    }
}

impl Harness for Codex {
    fn small_model(&self) -> Option<&str> {
        Some("gpt-5.4-mini")
    }

    fn one_shot(
        &self,
        model: &str,
        prompt: &str,
        run: &dyn ::harness::Execute,
    ) -> Result<String, ::harness::Failure> {
        use ::harness::CommandLine;
        run.execute(
            CommandLine {
                keys: &["CODEX_API_KEY", "OPENAI_API_KEY"],
                auth: Some(("CODEX_HOME", ".codex")),
                ..CommandLine::new(
                    "codex",
                    &[
                        "exec",
                        "--ephemeral",
                        "--ignore-user-config",
                        "--ignore-rules",
                        "--skip-git-repo-check",
                        "--sandbox",
                        "read-only",
                        "--disable",
                        "shell_tool",
                        "--disable",
                        "unified_exec",
                        "--disable",
                        "apps",
                        "--disable",
                        "plugins",
                        "--disable",
                        "hooks",
                        "--disable",
                        "multi_agent",
                        "-c",
                        "web_search=disabled",
                        "--model",
                        model,
                        "-",
                    ],
                )
            },
            prompt,
        )
    }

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

    fn interactive(&self, brief: &Brief) -> Option<Program> {
        Some(Self::fresh(brief))
    }

    fn schedule_program(&self, brief: &::harness::ScheduleBrief) -> Result<Program, String> {
        let mut program = Program {
            argv: Self::base(&brief.permission, &brief.model, &brief.effort),
            env: ::harness::passed_on_env(),
        };

        program.argv.push(brief.task.clone());
        Ok(program)
    }

    fn program(&self, brief: &Brief) -> Program {
        let mut program = Self::fresh(brief);
        program.argv.push(brief.task.clone());
        program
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

    /// The lost agent's session with the same launch options and the
    /// message as its next prompt.
    fn resume_program(&self, brief: &Brief, resume: &::harness::Resume) -> Option<Program> {
        let mut argv = Self::argv(brief);
        argv.insert(1, "resume".into());
        argv.extend([resume.session_id.clone(), resume.message.clone()]);
        Some(Program {
            argv,
            env: ::harness::passed_on_env(),
        })
    }

    fn project_sessions(
        &self,
        roots: &::harness::history::Roots,
    ) -> Option<Result<::harness::history::History, String>> {
        Some(
            usage::home()
                .ok_or_else(|| "runtime home unavailable".to_owned())
                .and_then(|home| usage::project_sessions(&home, roots)),
        )
    }

    fn transcript(&self) -> Option<::harness::transcript::Adapter> {
        Some(transcript::adapter())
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

    /// `[projects."ROOT"] trust_level = "trusted"` in `config.toml` under
    /// `home`, where ROOT is the folder's repository root ([`trust_folder`]).
    fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
        trust_folder(folder, &home.join("config.toml"))
    }

    /// `temet-work trust-folder codex PATH`, which runs [`Codex::trust`] on the
    /// folder's machine, with `CODEX_HOME` set to the agent's account folder.
    fn trust_program(&self, folder: &Path) -> Option<Program> {
        Some(::harness::trust_folder_program(self.id(), folder))
    }

    /// `codex login status` exits 0 when the folder `CODEX_HOME` names is
    /// signed in; its text is not read.
    fn signed_in(&self) -> Result<::harness::SignIn, String> {
        let out = std::process::Command::new("codex")
            .args(["login", "status"])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot run codex login status: {e}"))?;
        if out.status.success() {
            let home = usage::home().ok_or("missing account folder")?;
            return Ok(::harness::SignIn::yes().with_plugins(installed(&home)?));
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

fn installed(home: &Path) -> Result<Vec<String>, String> {
    let file = home.join("config.toml");
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("cannot read plugin settings: {e}")),
    };
    let config = text
        .parse::<toml::Table>()
        .map_err(|_| "invalid plugin settings")?;
    let mut names = Vec::new();
    if let Some(plugins) = config.get("plugins").and_then(toml::Value::as_table) {
        for (id, entry) in plugins {
            if entry.get("enabled").and_then(toml::Value::as_bool) != Some(true) {
                continue;
            }
            let Some((name, source)) = id.split_once('@') else {
                continue;
            };
            if [name, source]
                .iter()
                .any(|v| v.is_empty() || v.contains('/') || matches!(*v, "." | ".."))
            {
                continue;
            }
            let cache = home.join("plugins/cache").join(source).join(name);
            if std::fs::read_dir(cache).is_ok_and(|versions| {
                versions
                    .flatten()
                    .any(|v| v.path().join(".codex-plugin/plugin.json").is_file())
            }) {
                names.push(id.clone());
            }
        }
    }
    Ok(names)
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

    /// The variant's `CODEX_HOME`: `config.toml` is a copy, `auth.json` is a link to
    /// the login folder's, and `sessions` is the login folder's.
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

/// Codex's edits for a variant: a work piece on `AGENTS.md` turns off project docs and writes its
/// text into `AGENTS.override.md`. Refused: other work paths, a global-file config piece with that
/// work piece, and a config piece on `AGENTS.md` when the login's override is not empty.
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

/// Marks `folder` trusted in Codex's `config.toml` at `file` as Codex does, with
/// `[projects."ROOT"] trust_level = "trusted"` for its [`trust_root`]. An entry
/// for ROOT or the folder already trusted is kept, and one marked untrusted is refused.
pub fn trust_folder(folder: &Path, file: &Path) -> Result<(), String> {
    use toml_edit::{DocumentMut, Item, Table, value};
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let root = trust_root(&folder);
    let key = root.to_string_lossy().into_owned();
    let file = &std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e| format!("{} is not TOML: {e}", file.display()))?;
    let level = |k: &str| {
        let entry = doc.get("projects").and_then(|p| p.get(k));
        entry
            .and_then(|e| e.get("trust_level"))
            .and_then(Item::as_str)
    };
    let folder_key = folder.to_string_lossy();
    for k in [key.as_str(), folder_key.as_ref()] {
        match level(k) {
            Some("trusted") => return Ok(()),
            Some("untrusted") => {
                return Err(format!(
                    "{} marks {k} untrusted; set its trust_level to \"trusted\" there for agents to start in {}",
                    file.display(),
                    folder.display()
                ));
            }
            _ => {}
        }
    }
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

/// The folder Codex keys its trust by for `folder`: the main checkout of the
/// git repository it is in, through a linked worktree's `.git` file and
/// `commondir`, else `folder` itself.
pub fn trust_root(folder: &Path) -> std::path::PathBuf {
    for dir in folder.ancestors() {
        let dot = dir.join(".git");
        if dot.is_dir() {
            return dir.to_path_buf();
        }
        if dot.is_file() {
            return linked_checkout(dir, &dot).unwrap_or_else(|| dir.to_path_buf());
        }
    }
    folder.to_path_buf()
}

/// The main checkout behind the `.git` file `dot` of the worktree `dir`.
fn linked_checkout(dir: &Path, dot: &Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(dot).ok()?;
    let gitdir = dir.join(text.trim().strip_prefix("gitdir:")?.trim());
    let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = std::fs::canonicalize(gitdir.join(common.trim())).ok()?;
    (common.file_name()? == ".git").then(|| common.parent().map(Path::to_path_buf))?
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

    const TITLE: &str = r#"tui.terminal_title=["thread-title","project-name","run-state"]"#;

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
            ["codex", "--approve-for-me", "-c", TITLE, "do it"]
        );
        brief.model = Some("gpt-x".into());
        assert_eq!(
            Codex.program(&brief).argv,
            [
                "codex",
                "--approve-for-me",
                "--model",
                "gpt-x",
                "-c",
                TITLE,
                "do it"
            ]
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
                "-c",
                TITLE,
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
        assert_eq!(argv("default"), ["codex", "-c", TITLE, "do it"]);
        assert_eq!(
            argv("acceptEdits"),
            [
                "codex",
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "on-request",
                "-c",
                TITLE,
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
                "-c",
                TITLE,
                "do it"
            ]
        );
        assert_eq!(
            argv("auto"),
            ["codex", "--approve-for-me", "-c", TITLE, "do it"]
        );
        assert_eq!(
            argv("dontAsk"),
            [
                "codex",
                "--sandbox",
                "workspace-write",
                "--ask-for-approval",
                "never",
                "-c",
                TITLE,
                "do it"
            ]
        );
        assert_eq!(
            argv("bypassPermissions"),
            [
                "codex",
                "--dangerously-bypass-approvals-and-sandbox",
                "-c",
                TITLE,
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
            by_person: false,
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
                "-c",
                TITLE,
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
            started_ms: Some(1_796_190_000_000),
            task_sha256: None,
            launch_sha256: Some("5e".repeat(32)),
            session_id: None,
        };
        assert_eq!(
            usage::find(&home, &session)
                .and_then(|f| usage::session_id(&f))
                .as_deref(),
            Some(SESSION),
            "the id of a session started with none is read from its rollout"
        );
        let read = Codex.usage_program(&session).expect("a reader").argv;
        assert_eq!(read[..3], ["temet-work", "agent-usage", "codex"]);
        assert_eq!(
            read[3..],
            ["--folder", "/srv/watch/w1", "--started", "1796190000000"]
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

    pub(super) fn temp(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("watch")).expect("test dir");
        std::fs::create_dir_all(dir.join(".git/worktrees/1")).expect("test checkout");
        dir
    }

    fn key(dir: &Path) -> String {
        std::fs::canonicalize(dir)
            .expect("the folder")
            .to_string_lossy()
            .into_owned()
    }

    fn private_outside_git() -> PathBuf {
        use std::os::unix::fs::DirBuilderExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("tw-codex-{}-{nanos}", std::process::id()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a folder made here, private to this user");
        dir
    }

    fn worktree(checkout: &Path, at: &Path) {
        std::fs::create_dir_all(at).expect("worktree");
        let git = checkout.join(".git/worktrees/1");
        std::fs::write(git.join("commondir"), "../..\n").expect("commondir");
        let line = format!("gitdir: {}\n", git.display());
        std::fs::write(at.join(".git"), line).expect("worktree's .git");
    }

    #[test]
    fn the_entry_is_the_repository_root_codex_reads_trust_by() {
        let dir = temp("roots");
        let outside = private_outside_git();
        let readers = dir.join(".claude/worktrees/readers");
        std::fs::create_dir_all(&readers).expect("readers");
        worktree(&dir, &dir.join(".claude/worktrees/wt"));
        let state = dir.join("state");
        worktree(&dir, &state.join("rota/1"));
        std::fs::create_dir_all(state.join(".git")).expect("state's own marker");
        let cases = [
            (
                "readers folder inside the checkout",
                readers.clone(),
                key(&dir),
            ),
            (
                "worktree inside the checkout",
                dir.join(".claude/worktrees/wt"),
                key(&dir),
            ),
            (
                "worktree outside the checkout",
                state.join("rota/1"),
                key(&dir),
            ),
            ("folder outside git", outside.clone(), key(&outside)),
        ];
        for (case, folder, root) in cases {
            let file = dir.join(format!("{case}.toml"));
            trust_folder(&folder, &file).expect(case);
            let doc: toml_edit::DocumentMut = std::fs::read_to_string(&file)
                .expect(case)
                .parse()
                .expect(case);
            let keys: Vec<_> = doc["projects"]
                .as_table()
                .expect(case)
                .iter()
                .map(|(k, _)| k.to_owned())
                .collect();
            assert_eq!(keys, std::slice::from_ref(&root), "{case}");
            assert_eq!(
                super::trust_root(&std::fs::canonicalize(&folder).expect(case)).to_string_lossy(),
                root,
                "{case}"
            );
        }
        let file = dir.join("by-folder.toml");
        let before = format!(
            "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
            key(&readers)
        );
        std::fs::write(&file, &before).expect("written");
        trust_folder(&readers, &file).expect("already trusted");
        assert_eq!(std::fs::read_to_string(&file).expect("read"), before);
        let refused = before.replace("\"trusted\"", "\"untrusted\"");
        std::fs::write(&file, &refused).expect("written");
        let why = trust_folder(&readers, &file).expect_err("untrusted by the person");
        assert!(
            why.contains("untrusted") && why.contains("by-folder.toml"),
            "{why}"
        );
        assert_eq!(std::fs::read_to_string(&file).expect("read"), refused);
        let link = dir.join("linked.toml");
        std::os::unix::fs::symlink(&file, &link).expect("link");
        std::fs::write(&file, "").expect("emptied");
        trust_folder(&readers, &link).expect("through the link");
        assert!(
            std::fs::symlink_metadata(&link)
                .expect("link")
                .file_type()
                .is_symlink()
        );
        assert!(
            std::fs::read_to_string(&file)
                .expect("read")
                .contains(&key(&dir))
        );
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn a_missing_file_is_made_with_the_folders_entry() {
        let dir = temp("missing");
        let cache = dir.join("plugins/cache/watch/guild/1/.codex-plugin");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("plugin.json"), "{}").unwrap();
        std::fs::write(
            dir.join("config.toml"),
            "[plugins.'guild@watch']\nenabled=true\n[plugins.'post@watch']\nenabled=true",
        )
        .unwrap();
        assert_eq!(super::installed(&dir).unwrap(), ["guild@watch"]);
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
