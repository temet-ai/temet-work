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

//! Claude Code asks whether to trust a folder the first time it starts there, and
//! has no flag or setting that skips the question, so [`Claude::trust`] answers it
//! where Claude Code keeps the answer: `hasTrustDialogAccepted` for the folder in
//! its user file, `.claude.json` in the folder `CLAUDE_CONFIG_DIR` names, else in
//! the home folder. Listing a folder in the configuration is the person's choice
//! to give agents that folder. For a folder on another machine the daemon runs
//! `temet-work trust-folder claude PATH` there, which does the same in that
//! machine's user file.
//!
//! An agent under an account the machine file declares runs with
//! `CLAUDE_CONFIG_DIR` set to the account's folder, in place of the daemon's
//! own ([`Claude::account_var`]), so its sign-in, settings and transcripts are
//! that folder's, and its folder is trusted in that folder's `.claude.json`.
//! `claude auth status --json` says whether the folder is signed in
//! ([`judge_auth_status`]).
//!
//! When the `sandbox` setting is on, the brief names a sandbox, and the
//! `--settings` an agent starts or resumes with turn on Claude Code's own
//! sandbox around its shell commands ([`sandbox_settings`]): they write only
//! the brief's folders and reach only its hosts and the model provider's. The
//! Read, Edit and Write tools are not in it; they follow the permission mode.
//! `temet-work` runs outside it, and the agent is told how to call it so that
//! it does ([`SANDBOX_NOTE`]). On Linux the sandbox needs bubblewrap and socat
//! ([`Claude::sandbox_programs`]).

use std::path::Path;

use ::harness::{Brief, Harness, Program, Reading, Session, Takes};

pub mod input;
pub mod statusline;
pub mod usage;

/// The models Claude Code takes: its aliases, and full model names.
pub const MODELS: [&str; 7] = [
    "opus", "sonnet", "haiku", "fable", "opusplan", "default", "claude-*",
];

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
        }
    }

    fn program(&self, brief: &Brief) -> Program {
        let mut argv = vec![
            "claude".to_string(),
            "--permission-mode".to_string(),
            brief.permission.clone(),
        ];
        if let Some(model) = &brief.model {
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
        // Its status line keeps the account's usage windows, then runs the
        // person's own ([`statusline`]); a reader's denies its checkouts.
        argv.push("--settings".into());
        argv.push(settings_arg(brief));
        argv.push(sandboxed_text(brief, &brief.task));
        let mut env = ::harness::passed_on_env();
        env.extend(own_env(brief));
        Program { argv, env }
    }

    fn takes_session_id(&self) -> bool {
        true
    }

    /// Claude Code's sandbox runs on bubblewrap and socat on Linux; on macOS
    /// it uses Seatbelt, which the system has.
    fn sandbox_programs(&self, os: &str) -> Vec<String> {
        if os == "linux" {
            vec!["bwrap".into(), "socat".into()]
        } else {
            Vec::new()
        }
    }

    /// The files Claude Code loads: its config folder (`CLAUDE_CONFIG_DIR` in
    /// the start's environment, else `~/.claude`) and the work folder's own
    /// `CLAUDE.md`, `AGENTS.md` and `.claude` folder ([`corpus`]).
    fn corpus(&self, ask: &::harness::Ask) -> ::harness::Spec {
        corpus(ask)
    }

    /// What Claude Code's input box shows ([`input::input_box`]).
    fn input_check(&self) -> Option<::harness::InputCheck> {
        Some(::harness::InputCheck(input::input_box))
    }

    /// `claude --resume ID --permission-mode P [--model M] [--effort E]
    /// MESSAGE`: the lost agent's session, carried on with the message as its
    /// next prompt. The permission mode is passed, so the session's own is not
    /// restored over the setting.
    fn resume_program(&self, brief: &Brief, resume: &::harness::Resume) -> Option<Program> {
        let mut argv = vec![
            "claude".to_string(),
            "--resume".to_string(),
            resume.session_id.clone(),
            "--permission-mode".to_string(),
            brief.permission.clone(),
        ];
        if let Some(model) = &brief.model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(effort) = &brief.effort {
            argv.push("--effort".into());
            argv.push(effort.clone());
        }
        argv.push("--settings".into());
        argv.push(settings_arg(brief));
        argv.push(sandboxed_text(brief, &resume.message));
        let mut env = ::harness::passed_on_env();
        env.extend(own_env(brief));
        Some(Program { argv, env })
    }

    /// The id is a UUID, and its transcript is in `folder`'s own project under
    /// the folder `CLAUDE_CONFIG_DIR` names, else `~/.claude`.
    fn has_session(&self, folder: &Path, id: &str) -> Result<(), String> {
        let home = usage::home().ok_or("neither CLAUDE_CONFIG_DIR nor HOME is set")?;
        has_session(&home, folder, id)
    }

    /// `temet-work has-session claude FOLDER ID`, which runs
    /// [`Claude::has_session`] on the agent's machine.
    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        Some(::harness::has_session_program(self.id(), folder, id))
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

    /// Claude Code keeps an account's sign-in, settings and sessions in the
    /// folder `CLAUDE_CONFIG_DIR` names.
    fn account_var(&self) -> Option<String> {
        Some(ACCOUNT_VAR.into())
    }

    /// `claude auth status --json` with the folder `CLAUDE_CONFIG_DIR` names
    /// ([`judge_auth_status`]).
    fn signed_in(&self) -> Result<::harness::SignIn, String> {
        let out = std::process::Command::new("claude")
            .args(["auth", "status", "--json"])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot run claude auth status: {e}"))?;
        let folder = std::env::var(ACCOUNT_VAR).ok().filter(|v| !v.is_empty());
        judge_auth_status(&String::from_utf8_lossy(&out.stdout), folder.as_deref())
    }
}

/// The variable that names the folder Claude Code keeps a sign-in in.
pub const ACCOUNT_VAR: &str = "CLAUDE_CONFIG_DIR";

/// What Claude Code loads, for the manifest of the corpus an agent or a step
/// ran under. The config folder is the one `CLAUDE_CONFIG_DIR` names in the
/// start's environment, else `~/.claude`. The memory files of the agent's work
/// folder are in the config folder, under `projects/` and the folder's path
/// written as Claude Code names it ([`usage::project_dir`]); a step has no
/// folder and so no memory files.
pub fn corpus(ask: &::harness::Ask) -> ::harness::Spec {
    use ::harness::{Dir, Rule};
    let dir = ask
        .env
        .iter()
        .find(|(k, v)| k == ACCOUNT_VAR && !v.is_empty())
        .map_or_else(
            || Dir::Home(".claude".into()),
            |(_, v)| Dir::Path(v.clone()),
        );
    let mut config = vec![
        Rule::at("", "CLAUDE.md"),
        Rule::below("rules", "*.md"),
        Rule::below("agents", "*.md"),
        Rule::below("commands", "*.md"),
        Rule::below("skills", "SKILL.md"),
        Rule::below("hooks", "*"),
        Rule::at("", "settings.json"),
    ];
    if let Some(folder) = &ask.folder {
        let projects = usage::project_dir(Path::new(""), Path::new(folder));
        config.push(Rule::at(
            &format!("{}/memory", projects.to_string_lossy()),
            "*.md",
        ));
    }
    let work = vec![
        Rule::at("", "CLAUDE.md"),
        Rule::at("", "AGENTS.md"),
        Rule::at(".claude", "CLAUDE.md"),
        Rule::at(".claude", "settings.json"),
        Rule::below(".claude/rules", "*.md"),
        Rule::below(".claude/agents", "*.md"),
        Rule::below(".claude/skills", "SKILL.md"),
        Rule::below(".claude/commands", "*.md"),
    ];
    ::harness::Spec {
        dir: Some(dir),
        config,
        work,
    }
}

/// A session of Claude Code that runs a corpus variant takes its config and
/// work pieces ([`variant_edits`]).
impl ::harness::Corpus for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    /// A variant session reads and refreshes its login in the login folder,
    /// through `CLAUDE_SECURESTORAGE_CONFIG_DIR`: Claude Code refuses a linked
    /// `.credentials.json` where its newer credential store is on, and replaces
    /// the file by a temporary file and a rename on every token refresh, which
    /// would leave a spent token in the login folder's file.
    fn credential_var(&self) -> Option<String> {
        Some(CREDENTIAL_VAR.into())
    }

    /// The variant folder: `settings.json` and `.claude.json` are copies, so
    /// the trust step and Claude Code write into the copy; `backups` is its
    /// own; `.credentials.json` is left out; `projects` is the login folder's.
    /// `.claude.json` is in the login folder when one is named, else in the
    /// home folder.
    fn corpus_layout(
        &self,
        base: &::harness::corpus::Base,
    ) -> Result<::harness::corpus::Layout, String> {
        let folder = base.folder_or(".claude");
        let claude_json = match &base.folder {
            Some(f) => f.join(".claude.json"),
            None => base.home.join(".claude.json"),
        };
        Ok(::harness::corpus::Layout {
            copy: vec![
                ("settings.json".into(), folder.join("settings.json")),
                (".claude.json".into(), claude_json),
            ],
            own: vec!["backups".into()],
            leave_out: vec![".credentials.json".into()],
            sessions: vec!["projects".into()],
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

/// The variable that names the folder Claude Code reads and refreshes its
/// login in, when that is not the folder `CLAUDE_CONFIG_DIR` names. Claude
/// Code does not document it; the build of a variant folder proves it works
/// with the sign-in check, and a start fails where it does not.
pub const CREDENTIAL_VAR: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";

pub use statusline::status_folder;

/// The folder under the config folder the replacement and added text of a
/// work piece goes in, as user rules Claude Code loads.
const VARIANT_RULES: &str = "rules/temet-variant";

/// The edits a variant's pieces come to for Claude Code.
///
/// Config pieces are plain edits of the folder. A work piece never changes the
/// work folder: a project memory file (`AGENTS.md`, `CLAUDE.md`,
/// `.claude/rules/…`) is left out by listing its path in `claudeMdExcludes` in
/// the variant's `settings.json`, and its replacement or addition is a user
/// rule, `rules/temet-variant/<path>.md`. A project skill is a personal skill
/// of the variant folder, which outranks it; an added project agent goes in
/// `agents/`. A project agent withheld or replaced, and a project skill
/// withheld, are refused: a project's agents outrank the user's.
pub fn variant_edits(
    layout: &::harness::corpus::Layout,
    work_folder: Option<&Path>,
    pieces: &[::harness::Piece],
) -> Result<Vec<::harness::corpus::Edit>, String> {
    use ::harness::corpus::{Edit, config_edits, read_optional};
    use ::harness::{Do, Place};
    let mut edits = config_edits(layout, pieces)?;
    let mut excludes: Vec<String> = Vec::new();
    for piece in pieces.iter().filter(|p| p.place == Place::Work) {
        let path = piece.path.trim_start_matches("./");
        let text = || piece.text.clone().unwrap_or_default();
        let work = |what: &str| {
            work_folder.ok_or_else(|| {
                format!("work piece {what} {path} needs a work folder, and this agent has none")
            })
        };
        let memory = matches!(
            path,
            "AGENTS.md" | "CLAUDE.md" | "CLAUDE.local.md" | ".claude/CLAUDE.md"
        ) || path.starts_with(".claude/rules/");
        if memory {
            let folder = work(piece.action.word())?;
            if piece.action != Do::Add {
                let file = folder.join(path);
                excludes.push(file.to_string_lossy().into_owned());
                if let Ok(real) = std::fs::canonicalize(&file) {
                    excludes.push(real.to_string_lossy().into_owned());
                }
            }
            if piece.action != Do::Withhold {
                edits.push(Edit::Write {
                    path: format!("{VARIANT_RULES}/{}.md", path.replace('/', "__")),
                    text: text(),
                });
            }
        } else if let Some(skill) = path.strip_prefix(".claude/skills/") {
            if piece.action == Do::Withhold {
                return Err(format!(
                    "work piece withhold {path}: a project skill cannot be left out, since \
                     Claude Code reads it from the work folder; replace it instead"
                ));
            }
            edits.push(Edit::Write {
                path: format!("skills/{skill}"),
                text: text(),
            });
        } else if let Some(agent) = path.strip_prefix(".claude/agents/") {
            if piece.action != Do::Add {
                return Err(format!(
                    "work piece {} {path}: a project agent outranks one in the config folder, \
                     so it can be neither withheld nor replaced; add a new one instead",
                    piece.action.word()
                ));
            }
            edits.push(Edit::Write {
                path: format!("agents/{agent}"),
                text: text(),
            });
        } else {
            return Err(format!(
                "work piece {} {path}: Claude Code reads AGENTS.md, CLAUDE.md, CLAUDE.local.md and \
                 .claude/rules, skills and agents from the work folder, and a variant carries no \
                 other path",
                piece.action.word()
            ));
        }
    }
    if !excludes.is_empty() {
        let settings = layout
            .copy
            .iter()
            .find(|(name, _)| name == "settings.json")
            .map(|(_, from)| from.clone());
        let held = edits.iter().rev().find_map(|e| match e {
            Edit::Write { path, text } if path == "settings.json" => Some(Some(text.clone())),
            Edit::Withhold { path } if path == "settings.json" => Some(None),
            _ => None,
        });
        let text = match held {
            Some(Some(text)) => text,
            Some(None) => String::new(),
            None => settings
                .map(|f| read_optional(&f))
                .transpose()?
                .unwrap_or_default(),
        };
        let merged = with_excludes(&text, &excludes)?;
        edits.retain(|e| e.path() != "settings.json");
        edits.push(Edit::Write {
            path: "settings.json".into(),
            text: merged,
        });
    }
    Ok(edits)
}

/// `settings` with `excludes` added to its `claudeMdExcludes`, every other key
/// kept as it is. Empty `settings` is an empty object.
fn with_excludes(settings: &str, excludes: &[String]) -> Result<String, String> {
    use serde_json::{Map, Value};
    let mut root = if settings.trim().is_empty() {
        Map::new()
    } else {
        match serde_json::from_str::<Value>(settings) {
            Ok(Value::Object(o)) => o,
            _ => {
                return Err(
                    "settings.json is not a JSON object, so claudeMdExcludes cannot be added"
                        .into(),
                );
            }
        }
    };
    let list = root
        .entry("claudeMdExcludes")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else {
        return Err("claudeMdExcludes in settings.json is not a list".into());
    };
    for path in excludes {
        let item = Value::String(path.clone());
        if !list.contains(&item) {
            list.push(item);
        }
    }
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

/// Whether `claude auth status --json`'s output says the account in `folder`
/// is signed in: `loggedIn` is true, and `configDirectory`, which Claude Code
/// gives from 2.1.268, names that folder when it is given. Its other fields
/// are not read.
pub fn judge_auth_status(json: &str, folder: Option<&str>) -> Result<::harness::SignIn, String> {
    let v: serde_json::Value = serde_json::from_str(json.trim())
        .map_err(|e| format!("claude auth status printed no JSON: {e}"))?;
    if v.get("loggedIn") != Some(&serde_json::Value::Bool(true)) {
        return Ok(::harness::SignIn::no(
            "claude auth status says loggedIn is not true",
        ));
    }
    let resolve = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| Path::new(p).into());
    if let (Some(said), Some(folder)) = (v.get("configDirectory").and_then(|d| d.as_str()), folder)
        && resolve(said) != resolve(folder)
    {
        return Ok(::harness::SignIn::no(format!(
            "claude auth status read the sign-in in {said}, not in {folder}"
        )));
    }
    Ok(::harness::SignIn::yes())
}

/// Claude Code's accounts are read from the file its agents' status lines keep
/// ([`statusline`]).
impl ::harness::AccountReader for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    /// The windows the agents' status lines last kept for the Claude home of
    /// this machine (`CLAUDE_CONFIG_DIR`, else `~/.claude`), under `state`.
    fn limits(&self, state: &Path, _now_ms: u64) -> Result<Vec<::harness::RawReading>, String> {
        let home = usage::home().ok_or("neither CLAUDE_CONFIG_DIR nor HOME is set")?;
        Ok(statusline::read(&statusline::readings_file(state, &home)))
    }

    /// Keeps the windows of `input` and runs the person's own status line
    /// command ([`statusline::run`]). The login is read from `.claude.json` in
    /// the folder `CLAUDE_CONFIG_DIR` names, else in the home folder.
    fn status_line(
        &self,
        input: &[u8],
        state: &Path,
        now_ms: u64,
    ) -> Option<::harness::StatusLine> {
        // The readings are kept for the folder the login lives in, which for a
        // session that runs a corpus variant is not the folder it reads its
        // files from.
        let home = statusline::status_folder(|k| std::env::var(k).ok())?;
        let user_file = statusline::claude_json(|k| std::env::var(k).ok())?;
        let nested = std::env::var_os(statusline::NESTED_VAR).is_some();
        Some(statusline::run(
            input, state, &home, &user_file, nested, now_ms,
        ))
    }
}

/// The variables Claude Code reads for what the brief says beside its
/// arguments: the size its context compacts at, which wins over the person's
/// own `autoCompactWindow`, and the model of its subagents. `FORCE` makes that
/// model hold for every subagent, including those whose definition names a
/// model of its own, such as the built-in Explore agent.
/// The roles that read and change no code: their briefs say to read through
/// temet-work, make no checkout, build nothing and run no tests, since CI runs
/// the checks on every pull request. Only an author works in a checkout.
const READERS: [::harness::Role; 4] = [
    ::harness::Role::Refiner,
    ::harness::Role::Reviewer,
    ::harness::Role::Arbiter,
    ::harness::Role::Investigator,
];

/// What a reader ([`READERS`]) may not run: each command that puts a copy of a
/// repository's code on disk. With none, it has nothing to build or test.
/// Claude Code refuses a denied command in every permission mode, as any part
/// of a compound command, and past a leading variable or `timeout`.
pub const READER_DENY: [&str; 6] = [
    "Bash(git clone *)",
    "Bash(git worktree *)",
    "Bash(git checkout *)",
    "Bash(git switch *)",
    "Bash(gh repo clone *)",
    "Bash(gh pr checkout *)",
];

/// The value of `--settings` for `brief`: temet-work's status line
/// ([`statusline::settings`]), for a reader its denied commands
/// ([`READER_DENY`]), and when the brief names a sandbox, Claude Code's
/// sandbox around its shell commands ([`sandbox_settings`]).
fn settings_arg(brief: &Brief) -> String {
    let mut settings = statusline::settings();
    if READERS.contains(&brief.role) {
        settings["permissions"] = serde_json::json!({ "deny": READER_DENY });
    }
    if let Some(sandbox) = &brief.sandbox {
        settings["sandbox"] = sandbox_settings(brief, sandbox);
    }
    settings.to_string()
}

/// The commands that run outside the sandbox: `temet-work`, so it reaches the
/// daemon's socket here, or `ssh` to the daemon's machine, which the sandbox
/// would refuse. Claude Code lets a Bash call out only when every command in
/// it is one of these.
pub const SANDBOX_EXCLUDED: [&str; 1] = ["temet-work *"];

/// Claude Code's `sandbox` settings for `sandbox`: on; a start that cannot
/// run it fails, so an agent a person put in a sandbox never runs outside
/// one; a refused command is never run again outside it, which in
/// bypassPermissions would need no approval; `temet-work` runs outside it
/// ([`SANDBOX_EXCLUDED`]); writes go to the brief's folders and connections
/// to its hosts and the model provider's ([`provider_hosts`]).
fn sandbox_settings(brief: &Brief, sandbox: &::harness::Sandbox) -> serde_json::Value {
    let mut hosts = sandbox.hosts.clone();
    for host in provider_hosts(brief) {
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    serde_json::json!({
        "enabled": true,
        "failIfUnavailable": true,
        "allowUnsandboxedCommands": false,
        "excludedCommands": SANDBOX_EXCLUDED,
        "filesystem": { "allowWrite": sandbox.write },
        "network": { "allowedDomains": hosts },
    })
}

/// The hosts of the model provider a session of `brief` calls, which its
/// shell commands may reach too: the session sends everything there already.
pub fn provider_hosts(_brief: &Brief) -> Vec<String> {
    vec!["api.anthropic.com".into()]
}

/// What a sandboxed agent is told before its task or message: how to call
/// `temet-work` so the call runs outside the sandbox.
pub const SANDBOX_NOTE: &str = "Your Bash commands run in Claude Code's sandbox: they write \
only your work folders, the folders listed for it and the temporary folder, and reach only \
the hosts listed for it. A `temet-work` command runs outside the sandbox, and so reaches \
temet-work's daemon, only as a Bash call that holds that one command and nothing else: no \
`cd`, `&&`, `;`, pipe, here-document or redirection. Where this brief gives `-` and a \
here-document, write the text with the Write tool to a new file under /tmp and give that \
file's path in place of `-` (`temet-work note` and `temet-work plan` take a FILE); for \
`temet-work file`, give the body as one quoted argument in place of `-`.";

/// `text`, with [`SANDBOX_NOTE`] before it when `brief` names a sandbox.
fn sandboxed_text(brief: &Brief, text: &str) -> String {
    if brief.sandbox.is_some() {
        format!("{SANDBOX_NOTE}\n\n{text}")
    } else {
        text.to_string()
    }
}

fn own_env(brief: &Brief) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(tokens) = brief.compact_at {
        env.push((
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_string(),
            tokens.to_string(),
        ));
    }
    if let Some(model) = &brief.subagent_model {
        env.push(("CLAUDE_CODE_SUBAGENT_MODEL".to_string(), model.clone()));
        env.push((
            "CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(),
            "1".to_string(),
        ));
    }
    env
}

/// Whether session `id` can be resumed in `folder` with Claude Code's user files
/// under `home`: the id is a UUID, as `--session-id` requires, and its
/// transcript is in the project of `folder` itself, as the folder is written or
/// as the system resolves it, so `--resume` never falls back to another
/// folder's copy.
pub fn has_session(home: &Path, folder: &Path, id: &str) -> Result<(), String> {
    if !::harness::is_uuid(id) {
        return Err(format!("{id:?} is not a Claude Code session id"));
    }
    let resolved = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let mut looked = Vec::new();
    for f in [folder, resolved.as_path()] {
        let file = usage::project_dir(home, f).join(format!("{id}.jsonl"));
        if file.is_file() {
            return Ok(());
        }
        if !looked.contains(&file) {
            looked.push(file);
        }
    }
    let looked: Vec<String> = looked.iter().map(|f| f.display().to_string()).collect();
    Err(format!("no transcript at {}", looked.join(" or ")))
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
            compact_at: None,
            subagent_model: None,
            sandbox: None,
        }
    }

    /// The variables the program sets that Claude Code reads for itself, apart
    /// from those passed on from the daemon's environment.
    fn claude_code_env(brief: &Brief) -> Vec<(String, String)> {
        Claude
            .program(brief)
            .env
            .into_iter()
            .filter(|(k, _)| k.starts_with("CLAUDE_CODE_"))
            .collect()
    }

    #[test]
    fn the_compaction_size_reaches_claude_code_as_its_window() {
        let compacting = Brief {
            compact_at: Some(300_000),
            ..brief()
        };
        assert_eq!(
            claude_code_env(&compacting),
            [(
                "CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_string(),
                "300000".to_string()
            )]
        );
        assert_eq!(claude_code_env(&brief()), []);
    }

    #[test]
    fn the_subagent_model_holds_for_every_subagent() {
        let brief = Brief {
            model: Some("opus".into()),
            subagent_model: Some("sonnet".into()),
            ..brief()
        };
        assert_eq!(
            claude_code_env(&brief),
            [
                (
                    "CLAUDE_CODE_SUBAGENT_MODEL".to_string(),
                    "sonnet".to_string()
                ),
                (
                    "CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(),
                    "1".to_string()
                ),
            ]
        );
        // The agent itself still runs its own model.
        assert!(
            Claude
                .program(&brief)
                .argv
                .windows(2)
                .any(|w| w == ["--model", "opus"])
        );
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
                [
                    "claude",
                    "--permission-mode",
                    permission,
                    "--settings",
                    STATUS_LINE,
                    "do it"
                ]
            );
        }
    }

    /// The `--settings` every agent starts with: temet-work's status line.
    const STATUS_LINE: &str = r#"{"statusLine":{"command":"\"${TEMET_WORK_BIN:-temet-work}\" statusline claude","type":"command"}}"#;

    /// The `--settings` value of `argv`, parsed.
    fn settings_of(argv: &[String]) -> serde_json::Value {
        let at = argv
            .iter()
            .position(|a| a == "--settings")
            .expect("--settings is passed");
        serde_json::from_str(&argv[at + 1]).expect("--settings is JSON")
    }

    #[test]
    fn a_reader_is_denied_every_command_that_checks_code_out_and_no_other_role_is() {
        use ::harness::Role;
        let resume = resume();
        for role in [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
        ] {
            let brief = Brief { role, ..brief() };
            let started = Claude.program(&brief).argv;
            let resumed = Claude
                .resume_program(&brief, &resume)
                .expect("claude resumes")
                .argv;
            for argv in [started, resumed] {
                let settings = settings_of(&argv);
                // The status line stays, whatever the role.
                assert_eq!(settings["statusLine"], statusline::settings()["statusLine"]);
                let denied = &settings["permissions"]["deny"];
                if READERS.contains(&role) {
                    let denied: Vec<&str> = denied
                        .as_array()
                        .expect("a deny list")
                        .iter()
                        .filter_map(|d| d.as_str())
                        .collect();
                    assert_eq!(denied, READER_DENY, "{role:?}");
                } else {
                    assert!(denied.is_null(), "{role:?}: {settings}");
                }
            }
        }
    }

    #[test]
    fn a_sandboxed_agent_runs_in_claude_codes_sandbox() {
        let write = [
            "/home/vimes/worktrees/rota/1",
            "/home/vimes/src/rota/.git",
            "~/.cargo",
        ];
        let brief = Brief {
            sandbox: Some(::harness::Sandbox {
                write: write.map(String::from).to_vec(),
                hosts: vec!["github.com".into(), "*.github.com".into()],
            }),
            ..brief()
        };
        let started = Claude.program(&brief).argv;
        let resumed = Claude
            .resume_program(&brief, &resume())
            .expect("claude resumes")
            .argv;
        for (argv, text) in [(started, "do it"), (resumed, "carry on")] {
            let settings = settings_of(&argv);
            let sandbox = &settings["sandbox"];
            assert_eq!(sandbox["enabled"], true, "{settings}");
            assert_eq!(sandbox["failIfUnavailable"], true);
            assert_eq!(sandbox["allowUnsandboxedCommands"], false);
            assert_eq!(
                sandbox["excludedCommands"],
                serde_json::json!(["temet-work *"])
            );
            assert_eq!(
                sandbox["filesystem"]["allowWrite"],
                serde_json::json!(write)
            );
            assert_eq!(
                sandbox["network"]["allowedDomains"],
                serde_json::json!(["github.com", "*.github.com", "api.anthropic.com"])
            );
            assert_eq!(settings["statusLine"], statusline::settings()["statusLine"]);
            let last = argv.last().expect("a prompt");
            assert!(last.starts_with(SANDBOX_NOTE), "{last}");
            assert!(last.ends_with(text), "{last}");
        }
    }

    #[test]
    fn without_the_setting_the_settings_hold_no_sandbox() {
        let started = Claude.program(&brief()).argv;
        let resumed = Claude
            .resume_program(&brief(), &resume())
            .expect("claude resumes")
            .argv;
        for (argv, text) in [(started, "do it"), (resumed, "carry on")] {
            assert!(settings_of(&argv).get("sandbox").is_none());
            assert_eq!(argv.last().map(String::as_str), Some(text));
        }
    }

    #[test]
    fn claudes_sandbox_needs_bwrap_and_socat_on_linux_only() {
        assert_eq!(Claude.sandbox_programs("linux"), ["bwrap", "socat"]);
        assert!(Claude.sandbox_programs("macos").is_empty());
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
                "--settings",
                STATUS_LINE,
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
        assert_eq!(
            takes.check_model("claude", "gpt-5-codex"),
            Err(
                "gpt-5-codex is not a model claude takes; it takes opus, sonnet, haiku, fable, \
                 opusplan, default, claude-*"
                    .into()
            )
        );
        assert!(takes.check_effort("claude", "minimal").is_err());
        assert_eq!(takes.check_permission("claude", "dontAsk"), Ok(()));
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
                "--settings",
                STATUS_LINE,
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

    const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

    fn resume() -> ::harness::Resume {
        ::harness::Resume {
            from: ::harness::AgentId::new("author-1"),
            session_id: SESSION.into(),
            message: "carry on".into(),
            messages: Vec::new(),
        }
    }

    #[test]
    fn a_resume_brief_gives_claude_resume_with_the_message() {
        let brief = Brief {
            model: Some("opus".into()),
            effort: Some("high".into()),
            session_id: Some("0f0e0d0c-0b0a-4908-8706-050403020100".into()),
            compact_at: Some(300_000),
            subagent_model: Some("sonnet".into()),
            ..brief()
        };
        let program = Claude.resume_program(&brief, &resume()).expect("a resume");
        // The resumed session compacts and runs its subagents as a fresh one would.
        for (key, value) in [
            ("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "300000"),
            ("CLAUDE_CODE_SUBAGENT_MODEL", "sonnet"),
        ] {
            assert!(
                program.env.iter().any(|(k, v)| k == key && v == value),
                "{key}={value} in {:?}",
                program.env
            );
        }
        assert_eq!(
            program.argv,
            [
                "claude",
                "--resume",
                SESSION,
                "--permission-mode",
                "auto",
                "--model",
                "opus",
                "--effort",
                "high",
                "--settings",
                STATUS_LINE,
                "carry on"
            ],
            "a resumed agent keeps its account's windows read too"
        );
        let check = Claude
            .has_session_program(Path::new("/srv/watch/w1"), SESSION)
            .expect("a check");
        assert_eq!(
            check.argv,
            [
                "temet-work",
                "has-session",
                "claude",
                "/srv/watch/w1",
                SESSION
            ]
        );
    }

    /// Writes the transcript of [`SESSION`] for `folder` under `home`.
    fn transcript(home: &Path, folder: &Path) {
        let dir = usage::project_dir(home, folder);
        std::fs::create_dir_all(&dir).expect("project folder");
        std::fs::write(dir.join(format!("{SESSION}.jsonl")), "{}\n").expect("transcript");
    }

    #[test]
    fn a_session_is_resumed_only_from_its_own_folders_transcript() {
        let home = temp_home("has-session");
        let other_home = temp_home("has-session-other");
        let folder = Path::new("/srv/watch/w1");
        assert_eq!(
            usage::project_dir(&home, folder),
            home.join("projects/-srv-watch-w1")
        );
        assert_eq!(
            has_session(&home, folder, "../../etc/passwd"),
            Err("\"../../etc/passwd\" is not a Claude Code session id".into())
        );
        let missing = has_session(&home, folder, SESSION).expect_err("no transcript");
        assert!(missing.contains("-srv-watch-w1"), "{missing}");
        transcript(&home, Path::new("/srv/watch/w2"));
        assert!(
            has_session(&home, folder, SESSION).is_err(),
            "another folder's transcript is not resumed"
        );
        transcript(&other_home, folder);
        assert!(
            has_session(&home, folder, SESSION).is_err(),
            "another config folder's transcript is not resumed"
        );
        transcript(&home, folder);
        assert_eq!(has_session(&home, folder, SESSION), Ok(()));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&other_home);
    }
}

#[cfg(test)]
mod corpus_tests {
    use super::corpus;
    use ::harness::{Ask, Dir, MachineId, ProjectId, Rule, Subject};

    fn ask(env: &[(&str, &str)], folder: Option<&str>) -> Ask {
        Ask {
            subject: Subject::Agent {
                agent: ::harness::AgentId::new("agent-1"),
            },
            project: ProjectId::new("ankh-morpork/watch"),
            runtime: "claude".into(),
            machine: MachineId::new("pseudopolis"),
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            folder: folder.map(String::from),
            base: Some("abc123".into()),
        }
    }

    fn config_base() -> Vec<Rule> {
        vec![
            Rule::at("", "CLAUDE.md"),
            Rule::below("rules", "*.md"),
            Rule::below("agents", "*.md"),
            Rule::below("commands", "*.md"),
            Rule::below("skills", "SKILL.md"),
            Rule::below("hooks", "*"),
            Rule::at("", "settings.json"),
        ]
    }

    #[test]
    fn without_a_config_dir_the_home_folder_is_read_and_a_step_has_no_memory_files() {
        let spec = corpus(&ask(&[], None));
        assert_eq!(spec.dir, Some(Dir::Home(".claude".into())));
        assert_eq!(spec.config, config_base());
        assert_eq!(
            spec.work,
            vec![
                Rule::at("", "CLAUDE.md"),
                Rule::at("", "AGENTS.md"),
                Rule::at(".claude", "CLAUDE.md"),
                Rule::at(".claude", "settings.json"),
                Rule::below(".claude/rules", "*.md"),
                Rule::below(".claude/agents", "*.md"),
                Rule::below(".claude/skills", "SKILL.md"),
                Rule::below(".claude/commands", "*.md"),
            ]
        );
    }

    #[test]
    fn the_config_dir_the_start_names_is_read_and_an_empty_one_is_not() {
        let named = corpus(&ask(
            &[("CLAUDE_CONFIG_DIR", "/home/vimes/.claude-watch")],
            None,
        ));
        assert_eq!(
            named.dir,
            Some(Dir::Path("/home/vimes/.claude-watch".into()))
        );
        let empty = corpus(&ask(&[("CLAUDE_CONFIG_DIR", "")], None));
        assert_eq!(empty.dir, Some(Dir::Home(".claude".into())));
    }

    #[test]
    fn an_agent_with_a_folder_adds_the_memory_files_of_its_project() {
        let spec = corpus(&ask(&[], Some("/mnt/data/projects/temet-work/5.x_y")));
        let mut want = config_base();
        want.push(Rule::at(
            "projects/-mnt-data-projects-temet-work-5-x-y/memory",
            "*.md",
        ));
        assert_eq!(spec.config, want);
    }

    #[test]
    fn the_agents_secret_is_not_needed_and_no_other_variable_changes_the_spec() {
        let plain = corpus(&ask(&[], None));
        let noisy = corpus(&ask(
            &[("GITHUB_TOKEN", "secret"), ("HTTPS_PROXY", "http://proxy")],
            None,
        ));
        assert_eq!(plain, noisy);
    }
}

#[cfg(test)]
mod sign_in_tests {
    use super::judge_auth_status;

    #[test]
    fn signed_in_only_when_logged_in_is_true_in_the_folder_asked_about() {
        let yes = judge_auth_status(
            r#"{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": "/home/vimes/.claude-work"}"#,
            Some("/home/vimes/.claude-work"),
        );
        assert_eq!(yes.map(|s| s.signed_in), Ok(true));
        let no = judge_auth_status(r#"{"loggedIn": false}"#, Some("/home/vimes/.claude-work"))
            .expect("an answer");
        assert!(!no.signed_in);
        assert!(no.why.is_some_and(|w| w.contains("loggedIn")));
        let elsewhere = judge_auth_status(
            r#"{"loggedIn": true, "configDirectory": "/home/vimes/.claude"}"#,
            Some("/home/vimes/.claude-work"),
        )
        .expect("an answer");
        assert!(
            !elsewhere.signed_in,
            "the sign-in read was another folder's"
        );
        // Before 2.1.268 no folder is given, and loggedIn decides.
        let older = judge_auth_status(r#"{"loggedIn": true}"#, Some("/home/vimes/.claude-work"));
        assert_eq!(older.map(|s| s.signed_in), Ok(true));
    }

    #[test]
    fn output_that_is_not_json_is_a_check_that_could_not_be_made() {
        assert!(judge_auth_status("error: unknown command", Some("/x")).is_err());
    }
}

#[cfg(test)]
mod variant_tests;
