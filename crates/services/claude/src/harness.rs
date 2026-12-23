//! Claude Code sessions: `claude --permission-mode auto [--model M] [--effort E]
//! [--session-id ID] TASK` starts an interactive session with the task as its first
//! prompt; [`Claude::trust`] trusts its folder and [`Claude::usage`] reads its transcript.

use std::path::Path;

use ::harness::{Brief, Harness, Program, Reading, Session, Takes, WarmBrief};

pub mod hook;
pub mod input;
mod session;
pub mod statusline;
mod transcript;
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

pub fn readiness() -> ::harness::session::Adapter {
    session::adapter()
}
impl Claude {
    fn base(permission: &str, model: &Option<String>, effort: &Option<String>) -> Vec<String> {
        let mut argv = vec![
            "claude".to_string(),
            "--permission-mode".to_string(),
            permission.into(),
        ];
        if let Some(model) = model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(effort) = effort {
            argv.push("--effort".into());
            argv.push(effort.clone());
        }
        argv
    }
    fn fresh(brief: &Brief) -> Program {
        let mut argv = Self::base(&brief.permission, &brief.model, &brief.effort);
        if let Some(id) = &brief.session_id {
            argv.push("--session-id".into());
            argv.push(id.clone());
        }
        argv.push("--settings".into());
        argv.push(settings_arg(brief, brief.session_id.as_deref()));
        let mut env = ::harness::passed_on_env();
        env.extend(own_env(brief));
        Program { argv, env }
    }
}

impl Harness for Claude {
    fn small_model(&self) -> Option<&str> {
        Some("haiku")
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
                keys: &[
                    "HOME",
                    "USER",
                    "ANTHROPIC_API_KEY",
                    "CLAUDE_CODE_OAUTH_TOKEN",
                ],
                fresh: Some(ACCOUNT_VAR),
                login: Some((CREDENTIAL_VAR, ACCOUNT_VAR)),
                ..CommandLine::new(
                    "claude",
                    &[
                        "--print",
                        "--safe-mode",
                        "--tools",
                        "",
                        "--strict-mcp-config",
                        "--no-session-persistence",
                        "--output-format",
                        "text",
                        "--model",
                        model,
                    ],
                )
            },
            prompt,
        )
    }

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

    fn takes_session_id(&self) -> bool {
        true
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

    /// `claude --resume ID --permission-mode P [--model M] [--effort E] MESSAGE`:
    /// the lost agent's session, carried on with the message as its next prompt.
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
        argv.push(settings_arg(brief, Some(&resume.session_id)));
        argv.push(resume.message.clone());
        let mut env = ::harness::passed_on_env();
        env.extend(own_env(brief));
        Some(Program { argv, env })
    }

    fn project_sessions(
        &self,
        roots: &::harness::history::Roots,
    ) -> Option<Result<::harness::history::History, String>> {
        Some(
            usage::home()
                .ok_or_else(|| "runtime home unavailable".to_owned())
                .and_then(|home| {
                    let state = statusline::state_folder(|key| std::env::var(key).ok());
                    usage::project_sessions(&home, roots, state.as_deref())
                }),
        )
    }

    fn transcript(&self) -> Option<::harness::transcript::Adapter> {
        Some(transcript::adapter())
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

    /// The files opened since `since_ms` in the session's transcript.
    fn opened(&self, session: &Session, since_ms: u64) -> Option<Vec<String>> {
        let file = usage::transcript(&usage::home()?, session.session_id.as_deref()?)?;
        usage::opened_file(&file, since_ms)
    }

    /// The latest context and usage from the session transcript.
    fn usage(&self, session: &Session) -> Option<Reading> {
        let id = session.session_id.as_deref()?;
        let file = usage::transcript(&usage::home()?, id)?;
        let mut reading = usage::read_file(&file)?;
        reading.cost_cents = statusline::state_folder(|k| std::env::var(k).ok())
            .and_then(|state| statusline::cost_cents(&state, id));
        Some(reading)
    }

    /// `--agent NAME`: Claude Code starts the session as that agent file.
    fn agent_args(&self, agent: &str) -> Option<Vec<String>> {
        Some(vec!["--agent".into(), agent.into()])
    }

    fn agent_directory(&self, file: &Path) -> Option<&'static str> {
        (file.parent()? == Path::new(".claude/agents") && file.extension()? == "md")
            .then_some("--add-dir")
    }

    /// The status line keeps each session's cost ([`statusline::keep_cost`]).
    fn reports_cost(&self) -> bool {
        true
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
        let result = judge_auth_status(&String::from_utf8_lossy(&out.stdout), folder.as_deref())?;
        if !result.signed_in {
            return Ok(result);
        }
        let home = usage::home().ok_or("missing account folder")?;
        Ok(result.with_plugins(session::installed(&home)?))
    }
}

/// Claude Code forks a session by its id, from any folder.
impl ::harness::Warm for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    /// `claude --safe-mode --tools Read,Glob,Grep --strict-mcp-config --permission-mode dontAsk
    /// ... TASK`, on the machine's or the account's sign-in. It records no system prompt, which
    /// a fork would take over, and is given no GitHub token.
    fn warm_program(&self, brief: &WarmBrief) -> Program {
        let mut argv = vec!["claude".to_string()];
        argv.extend(["--safe-mode", "--tools", WARM_TOOLS, "--strict-mcp-config"].map(Into::into));
        argv.extend(SNAPSHOT_OFF.map(Into::into));
        let base = Self::base("dontAsk", &brief.model, &brief.effort);
        argv.extend(base.into_iter().skip(1));
        argv.extend(["--session-id".into(), brief.session.clone()]);
        let settings = serde_json::json!({
            "promptCacheTtl": "5m",
            "permissions": { "deny": ["mcp__*"] },
        });
        argv.extend(["--settings".into(), settings.to_string()]);
        argv.push(brief.task.clone());
        let mut env = ::harness::passed_on_env();
        env.retain(|(key, _)| !TOKENS.contains(&key.as_str()));
        env.extend(TOKENS.map(|key| (key.to_string(), String::new())));
        Program { argv, env }
    }

    /// `claude --resume WARM --fork-session ...` with the flags, settings and session id the
    /// agent would start with on its own, and a system prompt of its own.
    fn fork_program(&self, brief: &Brief, warm: &str) -> Program {
        let mut program = Self::fresh(brief);
        let mut fork: Vec<String> = ["--resume", warm, "--fork-session"].map(Into::into).into();
        fork.extend(SNAPSHOT_OFF.map(Into::into));
        program.insert_options(fork);
        program
    }

    fn continue_program(&self, brief: &Brief, resume: &::harness::Resume) -> Program {
        let mut program = self.fork_program(brief, &resume.session_id);
        program.argv.push(resume.message.clone());
        program
    }
}

/// The only tools a warm session has.
const WARM_TOOLS: &str = "Read,Glob,Grep";

/// Builds the system prompt anew, in place of the one the first session recorded.
const SNAPSHOT_OFF: [&str; 2] = ["--system-prompt-snapshot", "off"];

/// The credentials [`::harness::PASSED_ON`] gives an agent that a warm session goes without.
const TOKENS: [&str; 2] = ["GITHUB_TOKEN", "GH_TOKEN"];

/// The variable that names the folder Claude Code keeps a sign-in in.
pub const ACCOUNT_VAR: &str = "CLAUDE_CONFIG_DIR";

/// What Claude Code loads, for the manifest of the corpus an agent or a step ran
/// under: the config folder `CLAUDE_CONFIG_DIR` names, else `~/.claude`, and the
/// memory files of the agent's work folder.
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

    /// The login folder a variant session reads and refreshes its login in, given
    /// through [`CREDENTIAL_VAR`].
    fn credential_var(&self) -> Option<String> {
        Some(CREDENTIAL_VAR.into())
    }

    /// The variant folder: `settings.json` and `.claude.json` are copies, `backups` is
    /// its own, `.credentials.json` is left out and `projects` is the login folder's.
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

/// The variable that names the folder Claude Code reads and refreshes its login
/// in, when that is not the folder `CLAUDE_CONFIG_DIR` names.
pub const CREDENTIAL_VAR: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";

pub use statusline::status_folder;

/// The folder under the config folder the replacement and added text of a
/// work piece goes in, as user rules Claude Code loads.
const VARIANT_RULES: &str = "rules/temet-variant";

/// The edits a variant's pieces come to for Claude Code. A project memory file is left out
/// through `claudeMdExcludes` and replaced by a user rule, a skill becomes a personal skill
/// and an added agent goes in `agents/`. Withholding an agent or skill, or replacing an agent, is refused.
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

/// Whether `claude auth status --json`'s output says the account in `folder` is
/// signed in: `loggedIn` is true, and `configDirectory`, when given, names that folder.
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

/// Claude Code's status line keeps each session's cost ([`statusline`]).
impl ::harness::StatusLines for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    /// Keeps the session's cost of `input` and runs the person's own status
    /// line command ([`statusline::run`]).
    fn status_line(
        &self,
        input: &[u8],
        state: &Path,
        _now_ms: u64,
    ) -> Option<::harness::StatusLine> {
        let home = statusline::status_folder(|k| std::env::var(k).ok())?;
        let nested = std::env::var_os(statusline::NESTED_VAR).is_some();
        Some(statusline::run(input, state, &home, nested))
    }

    /// Prints the told messages as context for the next request ([`hook::run`]).
    fn hook(&self, input: &[u8], hear: &mut dyn FnMut() -> Option<String>) -> Option<String> {
        Some(hook::run(input, hear))
    }
}

/// The roles whose agents are handed a told message in the middle of a turn: those of an
/// issue's team.
const HEARERS: [::harness::Role; 4] = [
    ::harness::Role::Refiner,
    ::harness::Role::Author,
    ::harness::Role::Reviewer,
    ::harness::Role::Arbiter,
];

/// The roles that read and change no code: their briefs say to read through
/// temet-work, make no checkout, build nothing and run no tests.
const READERS: [::harness::Role; 5] = [
    ::harness::Role::Refiner,
    ::harness::Role::Reviewer,
    ::harness::Role::Arbiter,
    ::harness::Role::Investigator,
    ::harness::Role::Analyst,
];

/// What a reader may not run: each command that puts a copy of a
/// repository's code on disk.
pub const READER_DENY: [&str; 6] = [
    "Bash(git clone *)",
    "Bash(git worktree *)",
    "Bash(git checkout *)",
    "Bash(git switch *)",
    "Bash(gh repo clone *)",
    "Bash(gh pr checkout *)",
];

/// What no agent may run: the tool that asks a person a question and waits
/// for the answer.
pub const AGENT_DENY: [&str; 1] = ["AskUserQuestion"];

/// The environment variable of Claude Code that adds headers to each request.
const ORIGIN_ENV: &str = "ANTHROPIC_CUSTOM_HEADERS";

/// The header that says temet-work started a session, and for what.
pub const ORIGIN_HEADER: &str = "x-session-origin";

/// The fields of [`ORIGIN_HEADER`] for `brief`'s session `session`: launcher, issue (none
/// for an investigator or analyst), stage, role and the session's own id. None when a value
/// holds a character that could end its field or add a header.
fn origin(brief: &Brief, session: &str) -> Option<String> {
    use ::harness::Role;
    let step = match brief.role {
        Role::Refiner => "refine",
        Role::Author => "author",
        Role::Reviewer => "review",
        Role::Arbiter => "arbitrate",
        Role::Investigator => "investigate",
        Role::Analyst => "analyse",
    };
    let mut fields = vec![("launcher", "temet_work".to_string())];
    if let Some(issue) = &brief.issue {
        fields.push(("issue", issue.to_string()));
    }
    fields.push(("stage", step.to_string()));
    fields.push(("role", brief.role.name().to_string()));
    fields.push(("session", session.to_string()));
    let plain = |v: &str| {
        v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._#/-".contains(c))
    };
    fields.iter().all(|(_, v)| plain(v)).then(|| {
        fields
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// The settings for starting or resuming the session.
fn settings_arg(brief: &Brief, session: Option<&str>) -> String {
    let mut settings = statusline::settings();
    settings["promptCacheTtl"] = "5m".into();
    if let Some(origin) = session.and_then(|id| origin(brief, id)) {
        settings["env"] = serde_json::json!({ ORIGIN_ENV: format!("{ORIGIN_HEADER}: {origin}") });
    }
    if HEARERS.contains(&brief.role) {
        settings["hooks"] = hook::settings()["hooks"].clone();
    }
    let mut deny = AGENT_DENY.to_vec();
    if READERS.contains(&brief.role) {
        deny.extend(READER_DENY);
    }
    settings["permissions"] = serde_json::json!({ "deny": deny });
    if let Some(sandbox) = &brief.sandbox {
        const PROVIDER: &str = "api.anthropic.com";
        let mut domains = sandbox.hosts.clone();
        if !domains
            .iter()
            .any(|host| host.eq_ignore_ascii_case(PROVIDER))
        {
            domains.push(PROVIDER.into());
        }
        settings["sandbox"] = serde_json::json!({
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "filesystem": { "allowWrite": sandbox.write },
            "network": { "allowedDomains": domains, "allowAllUnixSockets": true },
        });
    }
    settings.to_string()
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
/// under `home`: the id is a UUID and its transcript is in the project of `folder`
/// itself, as written or as the system resolves it.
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

/// Marks `folder` trusted in Claude Code's user file `file`, touching only that
/// folder's entry and replacing the file whole. A file that is not a JSON object
/// is an error and is not overwritten.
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

    pub(super) fn temp_home(name: &str) -> std::path::PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("claude-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");
        dir
    }

    #[test]
    fn one_shot_uses_the_machines_login() {
        use ::harness::{CommandLine, Execute, Failure, oneshot::command};
        struct Stand<'a>(&'a Path, Vec<(&'a str, &'a str)>);
        impl Execute for Stand<'_> {
            fn execute(&self, call: CommandLine<'_>, _: &str) -> Result<String, Failure> {
                let cmd = command(&call, self.0, |key| {
                    let found = self.1.iter().find(|(k, _)| *k == key);
                    found.map(|(_, v)| v.into())
                })?;
                let envs = cmd.get_envs().map(|(k, v)| {
                    let v = v.unwrap_or_default().to_string_lossy();
                    format!("{}={v}", k.to_string_lossy())
                });
                let args = cmd.get_args().map(|a| a.to_string_lossy().into_owned());
                Ok(envs.chain(args).collect::<Vec<_>>().join("\n"))
            }
        }
        let machine = [
            ("HOME", "/home/vimes"),
            ("USER", "vimes"),
            ("PATH", "/watch/bin"),
            ("HTTPS_PROXY", "http://proxy.example.com"),
            ("NO_PROXY", "watch.example.com"),
            ("NODE_EXTRA_CA_CERTS", "/watch/ca.pem"),
            ("GITHUB_TOKEN", "t"),
            ("GH_TOKEN", "t"),
        ];
        for (account, login) in [(None, ""), (Some("/watch/claude"), "/watch/claude")] {
            let dir = temp_home("one-shot");
            let given = machine.into_iter().chain(account.map(|a| (ACCOUNT_VAR, a)));
            let built = Claude.one_shot("haiku", "Who?", &Stand(&dir, given.collect()));
            let at = dir.display();
            let expected = format!(
                "CLAUDE_CONFIG_DIR={at}/fresh\nCLAUDE_SECURESTORAGE_CONFIG_DIR={login}\n\
                 HOME=/home/vimes\nHTTPS_PROXY=http://proxy.example.com\n\
                 NODE_EXTRA_CA_CERTS=/watch/ca.pem\nNO_PROXY=watch.example.com\n\
                 PATH=/watch/bin\nTMPDIR={at}\nUSER=vimes\n\
                 --print\n--safe-mode\n--tools\n\n--strict-mcp-config\n\
                 --no-session-persistence\n--output-format\ntext\n--model\nhaiku"
            );
            assert_eq!(built, Ok(expected), "{account:?}");
            let fresh = std::fs::read_dir(dir.join("fresh")).unwrap();
            assert_eq!(fresh.count(), 0, "{account:?}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn read(home: &Path) -> serde_json::Value {
        let text = std::fs::read_to_string(home.join(".claude.json")).expect("file");
        serde_json::from_str(&text).expect("json")
    }

    #[test]
    fn claude_starts_as_an_agent_file_and_reports_its_cost() {
        assert_eq!(
            Claude.agent_args("code-reviewer"),
            Some(vec!["--agent".to_string(), "code-reviewer".to_string()])
        );
        assert!(Claude.reports_cost());
        let mut runtimes = ::harness::Harnesses::default();
        runtimes.add(Box::new(Claude));
        let brief = Brief {
            role: ::harness::Role::Reviewer,
            issue: None,
            task: "Review it.".into(),
            runtime: Some("claude".into()),
            model: Some("sonnet".into()),
            effort: None,
            permission: "default".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
            sandbox: None,
        };
        let program = runtimes
            .program_as("claude", &brief, "code-reviewer")
            .expect("a program");
        assert_eq!(&program.argv[..3], ["claude", "--agent", "code-reviewer"]);
        assert!(runtimes.reports_cost("claude"));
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

    pub(super) fn brief() -> Brief {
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

    /// The `--settings` an author starts with: temet-work's hook, its denied tool and status line.
    const STATUS_LINE: &str = r#"{"hooks":{"PostToolBatch":[{"hooks":[{"command":"\"${TEMET_WORK_BIN:-temet-work}\" hook claude","timeout":5,"type":"command"}]}]},"permissions":{"deny":["AskUserQuestion"]},"promptCacheTtl":"5m","statusLine":{"command":"\"${TEMET_WORK_BIN:-temet-work}\" statusline claude","type":"command"}}"#;

    /// [`STATUS_LINE`] with `header` as the one request header Claude Code is told to send.
    fn with_header(header: &str) -> String {
        let mut settings: serde_json::Value = serde_json::from_str(STATUS_LINE).expect("JSON");
        settings["env"] = serde_json::json!({ "ANTHROPIC_CUSTOM_HEADERS": header });
        settings.to_string()
    }

    /// The `--settings` value of `argv`, parsed.
    fn settings_of(argv: &[String]) -> serde_json::Value {
        let at = argv
            .iter()
            .position(|a| a == "--settings")
            .expect("--settings is passed");
        serde_json::from_str(&argv[at + 1]).expect("--settings is JSON")
    }

    #[test]
    fn launch_settings_keep_the_five_minute_cache() {
        use ::harness::Role;
        let resume = resume();
        for role in [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
            Role::Analyst,
        ] {
            let brief = Brief {
                role,
                session_id: Some(SESSION.into()),
                ..brief()
            };
            let started = Claude.interactive(&brief).unwrap().argv;
            let resumed = Claude
                .resume_program(&brief, &resume)
                .expect("claude resumes")
                .argv;
            for argv in [started, resumed] {
                let settings = settings_of(&argv);
                assert_eq!(settings["promptCacheTtl"], "5m", "{role:?}");
                assert!(
                    settings["env"][ORIGIN_ENV]
                        .as_str()
                        .unwrap()
                        .contains(SESSION)
                );
                assert!(settings.get("sandbox").is_none(), "{role:?}: {settings}");
                assert_eq!(settings["statusLine"], statusline::settings()["statusLine"]);
                if HEARERS.contains(&role) {
                    assert_eq!(settings["hooks"], hook::settings()["hooks"], "{role:?}");
                    assert_eq!(
                        settings["hooks"]["PostToolBatch"][0]["hooks"][0]["timeout"],
                        5
                    );
                } else {
                    assert!(settings["hooks"].is_null(), "{role:?}: {settings}");
                }
                let denied: Vec<&str> = settings["permissions"]["deny"]
                    .as_array()
                    .expect("a deny list")
                    .iter()
                    .filter_map(|d| d.as_str())
                    .collect();
                let mut expected = vec!["AskUserQuestion"];
                if READERS.contains(&role) {
                    expected.extend(READER_DENY);
                }
                assert_eq!(denied, expected, "{role:?}");
            }
        }
        let folder = "/srv/yard/issue-7";
        let git = "/home/vimes/src/rota/.git";
        let author = Brief {
            folder: Some(folder.into()),
            sandbox: Some(::harness::Sandbox {
                write: vec![folder.into(), git.into()],
                hosts: vec![
                    "example.com".into(),
                    "*.example.com".into(),
                    "clacks.invalid".into(),
                ],
            }),
            ..brief()
        };
        for program in [
            Claude.program(&author),
            Claude
                .resume_program(&author, &resume)
                .expect("claude resumes"),
        ] {
            let settings = settings_of(&program.argv);
            assert_eq!(
                settings["sandbox"],
                serde_json::json!({
                    "enabled": true,
                    "failIfUnavailable": true,
                    "allowUnsandboxedCommands": false,
                    "filesystem": { "allowWrite": [folder, git] },
                    "network": {
                        "allowedDomains": ["example.com", "*.example.com", "clacks.invalid", "api.anthropic.com"],
                        "allowAllUnixSockets": true,
                    },
                }),
                "{:?}",
                program.argv,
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
                &with_header(&format!(
                    "x-session-origin: launcher=temet_work; issue=a#1; stage=author; \
                     role=author; session={SESSION}"
                )),
                "do it"
            ]
        );
        let investigator = Brief {
            role: ::harness::Role::Investigator,
            issue: None,
            ..brief
        };
        assert_eq!(
            settings_of(&Claude.program(&investigator).argv)["env"]["ANTHROPIC_CUSTOM_HEADERS"],
            format!(
                "x-session-origin: launcher=temet_work; stage=investigate; role=investigator; \
                 session={SESSION}"
            )
        );
        let odd = Brief {
            session_id: Some("x; y".into()),
            ..investigator
        };
        assert_eq!(
            settings_of(&Claude.program(&odd).argv).get("env"),
            None,
            "a value that could add a field or a header gives none"
        );
        assert!(Claude.takes_session_id());
    }

    #[test]
    fn a_session_is_read_by_the_command_line_on_its_machine_and_only_with_an_id() {
        let mut session = Session {
            folder: Some("/srv/pseudopolis-yard/watch".into()),
            started_ms: Some(1_795_000_000_000),
            task_sha256: None,
            launch_sha256: Some("5e".repeat(32)),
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
            by_person: false,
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
                &with_header(&format!(
                    "x-session-origin: launcher=temet_work; issue=a#1; stage=author; \
                     role=author; session={SESSION}"
                )),
                "carry on"
            ],
            "a resumed agent keeps its account's windows read too, and says its resumed id"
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
    fn a_fork_keeps_its_own_flags_and_settings_and_falls_back_to_the_same_fresh_start() {
        use ::harness::{Effect, InitialInput, ResumeRun, Role, Sandbox};
        const OWN: &str = "0f0e0d0c-0b0a-4908-8706-050403020100";
        let sandbox = Sandbox {
            write: vec!["/srv/watch/w1".into()],
            hosts: vec!["watch.invalid".into()],
        };
        for (role, permission, account) in [
            (Role::Author, "acceptEdits", None),
            (Role::Refiner, "plan", Some("/srv/vimes")),
            (Role::Author, "bypassPermissions", None),
        ] {
            let brief = Brief {
                role,
                permission: permission.into(),
                model: Some("opus".into()),
                effort: Some("high".into()),
                session_id: Some(OWN.into()),
                folder: Some("/srv/watch/w1".into()),
                compact_at: Some(300_000),
                sandbox: Some(sandbox.clone()),
                ..brief()
            };
            let account = account.map(|f| serde_json::json!({"name": "vimes", "folder": f}));
            let start = |fork: bool| {
                let mut launch: ::harness::Launch = serde_json::from_value(serde_json::json!({
                    "agent": "author-1", "group": "watch", "machine": "local", "brief": brief,
                    "account": account,
                    "fork": fork.then_some(
                        serde_json::json!({"session": SESSION, "folder": "/srv/watch/readers"})
                    ),
                }))
                .expect("a launch");
                launch.initial = Some(InitialInput {
                    check: ::harness::InputCheck(input::input_box),
                    definition: None,
                });
                let fresh = Claude.interactive(&brief).expect("a terminal");
                let mut effect = ::harness::run(&Claude, None, fresh, launch);
                ::harness::fork(&Claude, &Claude, &mut effect);
                match effect {
                    Effect::Run {
                        program, resume, ..
                    } => (program, resume.map(|r| *r)),
                    other => panic!("{other:?}"),
                }
            };
            let (alone, none) = start(false);
            assert_eq!(none, None);
            let (fallback, fork) = start(true);
            assert_eq!(
                fallback, alone,
                "the start it falls back to is the ordinary one"
            );
            let Some(ResumeRun::Fork {
                warm,
                check,
                program,
            }) = fork
            else {
                panic!("a fork: {fork:?}");
            };
            assert_eq!(warm, SESSION);
            assert_eq!(
                check.argv[1..],
                ["has-session", "claude", "/srv/watch/readers", SESSION]
            );
            let added = ["--resume", SESSION, "--fork-session"];
            assert_eq!(program.argv[1..4], added);
            assert_eq!(program.argv[4..6], SNAPSHOT_OFF);
            assert_eq!(program.argv[6..], alone.argv[1..], "{role:?}");
            assert_eq!(program.env, alone.env);
            let modes = program
                .argv
                .windows(2)
                .filter(|w| w[0] == "--permission-mode");
            assert_eq!(
                modes.map(|w| w[1].as_str()).collect::<Vec<_>>(),
                [permission]
            );
            let words = program.argv.join(" ");
            for own in [permission, "--model opus", "--effort high", OWN] {
                assert!(words.contains(own), "{own} in {words}");
            }
            for of_warm in ["--safe-mode", "--tools", "dontAsk", "do it"] {
                assert!(!words.contains(of_warm), "{of_warm} in {words}");
            }
            let folder = account.as_ref().and_then(|a| a["folder"].as_str());
            let signed = |p: &Program| {
                let var = p.env.iter().rev().find(|(k, _)| k == ACCOUNT_VAR);
                var.map(|(_, v)| v.clone())
            };
            if folder.is_some() {
                assert_eq!(signed(&program).as_deref(), folder);
            }
            assert_eq!(signed(&check), signed(&program));
        }
    }

    #[test]
    fn a_stage_continues_a_copy_of_the_named_session_checked_where_it_ran() {
        use ::harness::{AgentId, Effect, ResumeRun, too_large};
        const OWN: &str = "0f0e0d0c-0b0a-4908-8706-050403020100";
        let brief = Brief {
            session_id: Some(OWN.into()),
            folder: Some("/srv/watch/w1".into()),
            ..brief()
        };
        let launch: ::harness::Launch = serde_json::from_value(serde_json::json!({
            "agent": "author-1", "group": "watch", "machine": "local", "brief": brief,
            "account": {"name": "vimes", "folder": "/srv/vimes"},
            "resume": {
                "from": "refiner-1", "session_id": SESSION, "message": "now ring it",
                "messages": [], "by_person": false,
            },
            "continues": {"stage": "plan", "folder": "/srv/watch/main", "too_large": 200_000},
        }))
        .expect("a launch");
        let fresh = Claude.interactive(&brief).expect("a terminal");
        let effect = ::harness::run_with(&Claude, None, Some(&Claude), fresh.clone(), launch);
        let Effect::Run { resume, .. } = effect else {
            panic!("{effect:?}");
        };
        let Some(ResumeRun::Try {
            from,
            session_id,
            check,
            program,
        }) = resume.map(|r| *r)
        else {
            panic!("a resume");
        };
        assert_eq!(
            (from, session_id.as_str()),
            (AgentId::new("refiner-1"), OWN)
        );
        assert_eq!(
            check.argv[1..],
            [
                "has-session",
                "claude",
                "/srv/watch/main",
                SESSION,
                "--too-large",
                "200000"
            ]
        );
        let copied = ["--resume", SESSION, "--fork-session"];
        assert_eq!(program.argv[1..4], copied);
        assert_eq!(program.argv[4..6], SNAPSHOT_OFF);
        let (message, flags) = program.argv[6..].split_last().expect("a message");
        assert_eq!(flags, &fresh.argv[1..], "its own id, mode and settings");
        assert_eq!(message, "now ring it");
        for p in [&check, &program] {
            let account = (ACCOUNT_VAR.to_string(), "/srv/vimes".to_string());
            assert_eq!(
                p.env.iter().rfind(|(k, _)| k == ACCOUNT_VAR),
                Some(&account)
            );
        }

        let holds = |context_tokens| ::harness::Reading {
            context_tokens,
            context_window: None,
            total_tokens: 0,
            cost_cents: None,
            requests: None,
        };
        assert_eq!(too_large(Some(&holds(199_999)), 200_000), Ok(()));
        let large = too_large(Some(&holds(200_000)), 200_000).expect_err("too large");
        assert!(large.contains("holds 200000 tokens"), "{large}");
        assert!(too_large(None, 200_000).is_err(), "an unread size");
    }

    #[test]
    fn a_warm_session_only_reads_files_on_the_ordinary_sign_in() {
        let mut part = ::harness::Harnesses::default();
        part.add_checked(Box::new(Claude), readiness());
        assert!(::harness::Part::warm_builders(&part).is_empty());
        part.add_warm(Box::new(Claude));
        let builders = ::harness::Part::warm_builders(&part);
        assert_eq!(builders.keys().collect::<Vec<_>>(), ["claude"]);
        let own = WarmBrief {
            task: "Read the watch's books".into(),
            folder: "/srv/watch/readers".into(),
            model: Some("opus".into()),
            effort: None,
            account: None,
            session: SESSION.into(),
        };
        let built = builders["claude"](&own).expect("a warm session");
        assert_eq!(
            built.program.argv,
            [
                "claude",
                "--safe-mode",
                "--tools",
                "Read,Glob,Grep",
                "--strict-mcp-config",
                "--system-prompt-snapshot",
                "off",
                "--permission-mode",
                "dontAsk",
                "--model",
                "opus",
                "--session-id",
                SESSION,
                "--settings",
                r#"{"permissions":{"deny":["mcp__*"]},"promptCacheTtl":"5m"}"#,
                "Read the watch's books",
            ]
        );
        for flag in ["--bare", "--restricted", "--setting-sources"] {
            assert!(!built.program.argv.iter().any(|a| a == flag), "{flag}");
        }
        for token in TOKENS {
            let given = built.program.env.iter().filter(|(k, _)| k == token);
            assert_eq!(given.map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [""]);
        }
        let signed = |p: &Program| {
            let var = p.env.iter().rev().find(|(k, _)| k == ACCOUNT_VAR);
            var.map(|(_, v)| v.clone())
        };
        let ordinary = Claude.interactive(&brief()).expect("a terminal");
        assert_eq!(signed(&built.program), signed(&ordinary));
        let account = ::harness::AgentAccount {
            name: "vimes".into(),
            folder: "/srv/vimes".into(),
        };
        let under = builders["claude"](&WarmBrief {
            account: Some(account),
            ..own.clone()
        })
        .expect("a warm session");
        for p in [
            Some(&under.program),
            under.trust.as_ref(),
            under.readiness.as_ref(),
        ] {
            let p = p.expect("a program");
            assert_eq!(signed(p).as_deref(), Some("/srv/vimes"), "{:?}", p.argv);
        }
        for (wrong, why) in [
            (
                WarmBrief {
                    model: Some("imp".into()),
                    ..own.clone()
                },
                "not a model",
            ),
            (
                WarmBrief {
                    session: "../vimes".into(),
                    ..own
                },
                "session id",
            ),
        ] {
            let refused = builders["claude"](&wrong).expect_err("refused");
            assert!(refused.contains(why), "{refused}");
        }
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
