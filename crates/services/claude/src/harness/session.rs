use super::hook;
use ::harness::Program;
use ::harness::session::{Adapter, Request, Selection, Targets, effective};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(super) fn adapter() -> Adapter {
    Adapter {
        keys: &["mcp", "plugins", "skills", "kits", "refuse"],
        configure: Some(configure),
        resolve,
        pre_tool: Some(hook::pre_tool),
        checks_sign_in: true,
    }
}

fn configure(program: &mut Program, dir: &Path) -> Value {
    let at = program
        .argv
        .iter()
        .position(|s| s == "--settings")
        .expect("session settings");
    let settings = serde_json::from_str(&program.argv[at + 1]).expect("session settings");
    program.argv.splice(
        at..at + 2,
        [
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            dir.join("mcp.json").display().to_string(),
            "--settings".into(),
            dir.join("settings.json").display().to_string(),
        ],
    );
    settings
}

pub(super) fn installed(home: &Path) -> Result<Vec<String>, String> {
    let registry = read(&home.join("plugins/installed_plugins.json"))?;
    Ok(registry["plugins"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, entries)| {
            entries.as_array().is_some_and(|records| {
                records.iter().any(|r| {
                    r["installPath"]
                        .as_str()
                        .is_some_and(|p| Path::new(p).is_dir())
                })
            })
        })
        .map(|(name, _)| name.clone())
        .collect())
}

fn read(path: &Path) -> Result<Value, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| "invalid session configuration".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(_) => Err("cannot read session configuration".into()),
    }
}

fn private(path: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|_| "cannot create private session directory".into())
}

fn write(path: &Path, value: &Value) -> Result<(), String> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(value.to_string().as_bytes()))
        .map_err(|_| "cannot write private session configuration".into())
}

fn resolve(request: &Request) -> Result<Targets, String> {
    let home = super::usage::home().ok_or("missing account folder")?;
    let personal = ::harness::user_home()
        .ok_or("missing account folder")?
        .join(".claude.json");
    let folder = std::env::current_dir().map_err(|_| "cannot find work folder")?;
    let layers = [
        read(&home.join("settings.json"))?,
        read(&folder.join(".claude/settings.json"))?,
        read(&folder.join(".claude/settings.local.json"))?,
    ];
    let mut targets = Targets::endpoint(&endpoint(&layers, |key| std::env::var(key).ok()));
    if let (Some(selected), Some(dir)) = (&request.selection, &request.directory) {
        let personal = read(&personal)?;
        let local = &personal["projects"][folder.to_string_lossy().as_ref()];
        let project = if selected.mcp.is_empty() {
            json!({})
        } else {
            read(&folder.join(".mcp.json")).map_err(|_| {
                format!(
                    "server {} has invalid project configuration",
                    selected.mcp[0]
                )
            })?
        };
        let source = Source {
            home: &home,
            folder: &folder,
            personal: &personal,
            local,
            project: &project,
            layers: &layers,
            env: &|key| std::env::var(key).ok(),
        };
        source.prepare(&mut targets, selected, dir, request.settings.clone())?;
    }
    Ok(targets)
}

fn endpoint(layers: &[Value], env: impl Fn(&str) -> Option<String>) -> String {
    let get = |key: &str| {
        layers
            .iter()
            .rev()
            .find_map(|s| s["env"][key].as_str().map(str::to_owned))
            .or_else(|| env(key))
    };
    let direct = get("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into());
    effective(&direct, get)
}

struct Source<'a> {
    home: &'a Path,
    folder: &'a Path,
    personal: &'a Value,
    local: &'a Value,
    project: &'a Value,
    layers: &'a [Value],
    env: &'a dyn Fn(&str) -> Option<String>,
}

fn expand(value: &mut Value, get: &impl Fn(&str) -> Option<String>) -> Option<()> {
    match value {
        Value::String(s) if s.contains("${") => {
            let mut out = String::new();
            let mut rest = s.as_str();
            while let Some((prefix, expr)) = rest.split_once("${") {
                let (expr, tail) = expr.split_once('}')?;
                let (key, fallback) = expr
                    .split_once(":-")
                    .map_or((expr, None), |(k, v)| (k, Some(v)));
                let found = get(key);
                out.push_str(prefix);
                out.push_str(found.as_deref().or(fallback)?);
                rest = tail;
            }
            out.push_str(rest);
            *s = out;
        }
        Value::Object(m) => {
            for child in m.values_mut() {
                expand(child, get)?;
            }
        }
        Value::Array(a) => {
            for child in a {
                expand(child, get)?;
            }
        }
        _ => {}
    }
    Some(())
}

fn listed(values: &Value, name: &str) -> bool {
    values
        .as_array()
        .is_some_and(|a| a.iter().any(|s| s == name))
}

fn remote_value(key: &str, get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let upper = key.to_ascii_uppercase();
    let protected = matches!(
        upper.as_str(),
        "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "ALL_PROXY"
            | "NPM_TOKEN"
            | "NODE_AUTH_TOKEN"
            | "ANTHROPIC_CUSTOM_HEADERS"
            | "CLAUDE_CODE_OAUTH_TOKEN"
            | "GOOGLE_APPLICATION_CREDENTIALS"
            | "AWS_SHARED_CREDENTIALS_FILE"
            | "AWS_PROFILE"
            | "AWS_CONTAINER_AUTHORIZATION_TOKEN"
            | "GITHUB_TOKEN"
            | "GH_TOKEN"
    ) || [
        "ANTHROPIC_",
        "CLAUDE_",
        "AWS_",
        "AZURE_",
        "GOOGLE_",
        "GCLOUD_",
        "CLOUDSDK_",
        "BEDROCK_",
    ]
    .iter()
    .any(|prefix| upper.starts_with(prefix))
        && ["TOKEN", "KEY", "CREDENTIAL", "SECRET", "PASSWORD"]
            .iter()
            .any(|s| upper.contains(s));
    if protected {
        return Some(String::new());
    }
    let value = get(key)?;
    if upper.ends_with("_BASE_URL")
        && value.split_once("://").is_some_and(|(_, tail)| {
            tail.split(['/', '?', '#'])
                .next()
                .is_some_and(|authority| authority.contains('@'))
        })
    {
        return Some(String::new());
    }
    Some(value)
}

impl Source<'_> {
    fn server(&self, name: &str) -> Result<Value, String> {
        if listed(&self.local["disabledMcpServers"], name)
            || self
                .layers
                .iter()
                .any(|s| listed(&s["disabledMcpjsonServers"], name))
        {
            return Err(format!("server {name} disabled"));
        }
        let entry = if let Some(value) = self.local["mcpServers"].get(name) {
            value
        } else if let Some(value) = self.project["mcpServers"].get(name) {
            if self.local["hasTrustDialogAccepted"] != true
                || listed(&self.local["disabledMcpjsonServers"], name)
                || !(self.local["enableAllProjectMcpServers"] == true
                    || listed(&self.local["enabledMcpjsonServers"], name)
                    || self.layers.iter().enumerate().any(|(i, s)| {
                        i != 1
                            && (s["enableAllProjectMcpServers"] == true
                                || listed(&s["enabledMcpjsonServers"], name))
                    }))
            {
                return Err(format!("server {name} needs project approval"));
            }
            value
        } else {
            self.personal["mcpServers"]
                .get(name)
                .ok_or_else(|| format!("server {name} missing"))?
        };
        if !entry.is_object()
            || !(entry["command"].is_string() ^ entry["url"].is_string())
            || entry.get("env").is_some_and(|e| !e.is_object())
        {
            return Err(format!("server {name} has invalid configuration"));
        }
        let mut resolved = entry.clone();
        expand(&mut resolved, &|key| {
            if entry.get("url").is_some() {
                remote_value(key, self.env)
            } else {
                (self.env)(key)
            }
        })
        .ok_or_else(|| format!("server {name} needs an environment value"))?;
        Ok(resolved)
    }

    fn prepare(
        &self,
        targets: &mut Targets,
        selected: &Selection,
        dir: &Path,
        mut settings: Value,
    ) -> Result<(), String> {
        for name in &selected.mcp {
            targets.servers.insert(name.clone(), self.server(name)?);
        }
        self.filter(selected, &mut settings)?;
        private(dir)?;
        if let Some(ask) = targets.servers.get_mut("ask") {
            if !ask["command"].is_string() {
                return Err("server ask requires local kit configuration".into());
            }
            let path = ask["env"]["ASK_KIT_CONFIG"]
                .as_str()
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("ASK_KIT_CONFIG").map(PathBuf::from))
                .or_else(|| {
                    std::env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("ask-kit"))
                })
                .or_else(|| {
                    std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config/ask-kit"))
                })
                .ok_or("missing kit configuration")?;
            let mut config = read(&path.join("config.json"))?;
            filter_kits(&mut config, &selected.kits)?;
            let folder = dir.join("ask-kit");
            private(&folder)?;
            write(&folder.join("config.json"), &config)?;
            ask["env"]["ASK_KIT_CONFIG"] = json!(folder);
        }
        if !selected.refuse.is_empty() {
            let rules = dir.join("rules.json");
            write(&rules, &json!(selected.refuse))?;
            settings["env"]["TEMET_WORK_RULES"] = json!(rules);
            settings["hooks"]["PreToolUse"] = json!([{"hooks":[{"type":"command","command":format!("{} pre-tool",hook::COMMAND),"timeout":5}]}]);
        }
        write(
            &dir.join("mcp.json"),
            &json!({"mcpServers":targets.servers}),
        )?;
        write(&dir.join("settings.json"), &settings)
    }

    fn filter(&self, selected: &Selection, settings: &mut Value) -> Result<(), String> {
        let registry = read(&self.home.join("plugins/installed_plugins.json"))?;
        let mut plugins = BTreeSet::new();
        let mut skills = BTreeSet::new();
        let mut servers = BTreeSet::new();
        for source in [self.local, self.personal, self.project] {
            if let Some(m) = source["mcpServers"].as_object() {
                servers.extend(m.keys());
            }
        }
        for layer in self.layers {
            if let Some(map) = layer["enabledPlugins"].as_object() {
                plugins.extend(map.keys());
            }
            if let Some(map) = layer["skillOverrides"].as_object() {
                skills.extend(map.keys().cloned());
            }
        }
        if let Some(installed) = registry["plugins"].as_object() {
            plugins.extend(installed.keys());
        }
        for name in &selected.plugins {
            if !plugins.contains(name)
                || self
                    .layers
                    .iter()
                    .any(|s| s["enabledPlugins"][name] == false)
            {
                return Err(format!("plugin {name} unavailable"));
            }
        }
        settings["enabledPlugins"] = json!({});
        for name in plugins {
            let enabled = selected.plugins.contains(name);
            settings["enabledPlugins"][name] = json!(enabled);
            if enabled {
                let installs = registry["plugins"][name]
                    .as_array()
                    .ok_or_else(|| format!("plugin {name} missing"))?;
                if installs.is_empty() {
                    return Err(format!("plugin {name} missing"));
                }
                for install in installs {
                    let path = Path::new(
                        install["installPath"]
                            .as_str()
                            .ok_or_else(|| format!("plugin {name} missing"))?,
                    );
                    if !path.is_dir() {
                        return Err(format!("plugin {name} missing"));
                    }
                    let manifest = read(&path.join(".claude-plugin/plugin.json"))?;
                    if path.join(".mcp.json").exists() || manifest.get("mcpServers").is_some() {
                        return Err(format!("plugin {name} supplies extra servers"));
                    }
                    plugin_skills(path, name, &manifest, &mut skills)?;
                }
            }
        }
        collect_skills(self.home, "", &mut skills)?;
        for root in self.folder.ancestors() {
            collect_skills(&root.join(".claude"), "", &mut skills)?;
        }
        for name in &selected.skills {
            if !skills.contains(name)
                || self
                    .layers
                    .iter()
                    .any(|s| s["skillOverrides"][name] == "off")
            {
                return Err(format!("skill {name} unavailable"));
            }
        }
        let mut overrides = json!({});
        let deny = settings["permissions"]["deny"]
            .as_array_mut()
            .ok_or("missing permissions")?;
        for name in servers {
            if !selected.mcp.contains(name) {
                deny.push(json!(format!("mcp__{name}")));
            }
        }
        for name in skills {
            if !selected.skills.contains(&name) {
                overrides[&name] = json!("off");
                deny.extend([
                    json!(format!("Skill({name})")),
                    json!(format!("Skill({name} *)")),
                ]);
            }
        }
        settings["skillOverrides"] = overrides;
        settings["disableBundledSkills"] = json!(true);
        settings["syncClaudeAiSkills"] = json!(false);
        settings["disableClaudeAiConnectors"] = json!(true);
        Ok(())
    }
}

fn plugin_skills(
    root: &Path,
    plugin: &str,
    manifest: &Value,
    names: &mut BTreeSet<String>,
) -> Result<(), String> {
    let restricted = || format!("plugin {plugin} cannot restrict skills");
    let namespace = plugin.split('@').next().unwrap_or(plugin);
    let prefix = format!("{namespace}:");
    let paths = match manifest.get("skills") {
        None => &[][..],
        Some(Value::Array(paths)) => paths.as_slice(),
        Some(path) => std::slice::from_ref(path),
    };
    if manifest.get("name").is_some_and(|n| n != namespace)
        || manifest.get("commands").is_some()
        || root
            .join("SKILL.md")
            .try_exists()
            .map_err(|_| restricted())?
            && !root.join("skills").is_dir()
            && paths.is_empty()
    {
        return Err(restricted());
    }
    collect_skills(root, &prefix, names)?;
    for path in paths {
        let path = Path::new(path.as_str().ok_or_else(restricted)?);
        if path.components().any(|p| {
            !matches!(
                p,
                std::path::Component::CurDir | std::path::Component::Normal(_)
            )
        }) {
            return Err(restricted());
        }
        let dir = root.join(path);
        if !dir.is_dir() {
            return Err(restricted());
        }
        if dir
            .join("SKILL.md")
            .try_exists()
            .map_err(|_| restricted())?
        {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(restricted)?;
            names.insert(format!("{prefix}{name}"));
        } else {
            collect_folder(&dir, &prefix, names)?;
        }
    }
    Ok(())
}

fn collect_skills(root: &Path, prefix: &str, names: &mut BTreeSet<String>) -> Result<(), String> {
    for folder in ["skills", "commands"] {
        collect_folder(&root.join(folder), prefix, names)?;
    }
    Ok(())
}

fn collect_folder(dir: &Path, prefix: &str, names: &mut BTreeSet<String>) -> Result<(), String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("cannot inventory skills".into()),
    };
    for entry in entries {
        let path = entry.map_err(|_| "cannot inventory skills")?.path();
        let name = if path.is_dir() {
            path.file_name()
        } else if path.extension().is_some_and(|e| e == "md") {
            path.file_stem()
        } else {
            continue;
        };
        let name = name
            .and_then(|s| s.to_str())
            .ok_or("cannot inventory skills")?;
        names.insert(format!("{prefix}{name}"));
    }
    Ok(())
}

fn filter_kits(config: &mut Value, names: &[String]) -> Result<(), String> {
    let mut keep = BTreeSet::new();
    for name in names {
        let key = config["aliases"][name].as_str().unwrap_or(name);
        if !config["domains"][key].is_object() || config["domains"][key]["enabled"] == false {
            return Err(format!("server ask kit {name} unavailable"));
        }
        keep.insert(key.to_string());
    }
    if let Some(domains) = config["domains"].as_object_mut() {
        domains.retain(|k, _| keep.contains(k));
    } else {
        config["domains"] = json!({});
    }
    if let Some(aliases) = config["aliases"].as_object_mut() {
        aliases.retain(|_, v| v.as_str().is_some_and(|k| keep.contains(k)));
    }
    Ok(())
}

#[test]
fn readiness_uses_the_effective_endpoint() {
    let layers = [json!({"env":{"ANTHROPIC_BASE_URL":"https://watch.invalid"}})];
    let env = |k: &str| match k {
        "HTTPS_PROXY" => Some("http://proxy.invalid:1234".to_string()),
        "ANTHROPIC_BASE_URL" => Some("https://direct.invalid".into()),
        _ => None,
    };
    assert_eq!(endpoint(&[], |_| None), "https://api.anthropic.com");
    assert_eq!(
        endpoint(&[], |k| env(k).filter(|_| k == "ANTHROPIC_BASE_URL")),
        "https://direct.invalid"
    );
    assert_eq!(endpoint(&layers, env), "http://proxy.invalid:1234");
    assert_eq!(
        endpoint(&layers, |k| if k == "NO_PROXY" {
            Some("watch.invalid".into())
        } else {
            env(k)
        }),
        "https://watch.invalid"
    );
}

#[test]
fn stage_session_files_select_only_named_entries() {
    use super::{
        Claude,
        tests::{brief, temp_home},
    };
    use ::harness::{AgentId, Harness, Resume, Role, Sandbox};
    use std::os::unix::fs::PermissionsExt;
    let mut entry = json!({"args":["${WATCH}/${LETTER:-post}"]});
    let reads = std::cell::Cell::new(0);
    expand(&mut entry, &|k| {
        reads.set(reads.get() + 1);
        (k == "WATCH").then(|| "city".into())
    })
    .unwrap();
    assert_eq!(reads.get(), 2);
    assert_eq!(entry["args"][0], "city/post");
    let home = temp_home("sessions");
    let folder = home.join("watch");
    let plugin = home.join("guild");
    for path in [
        folder.join(".claude/skills/rota"),
        home.join("skills/bell"),
        home.join("plugins"),
        plugin.join(".claude-plugin"),
        plugin.join("skills/chalk"),
        plugin.join("extra-skills/ink"),
        plugin.join("paper"),
        home.join("post"),
        home.join("kits"),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    for path in ["skills/chalk", "extra-skills/ink", "paper"] {
        fs::write(plugin.join(path).join("SKILL.md"), "Write a letter").unwrap();
    }
    fs::write(home.join("post/SKILL.md"), "Post a letter").unwrap();
    write(
        &plugin.join(".claude-plugin/plugin.json"),
        &json!({
            "name":"guild", "skills":["./extra-skills/", "./paper/"]
        }),
    )
    .unwrap();
    write(
        &home.join("plugins/installed_plugins.json"),
        &json!({"plugins":{"guild@watch":[{"installPath":plugin}],"post@watch":[{"installPath":home.join("post")}]}}),
    )
    .unwrap();
    write(
        &home.join("kits/config.json"),
        &json!({"domains":{"code":{},"git":{}},"aliases":{"rust":"code","tree":"git"}}),
    )
    .unwrap();
    assert_eq!(installed(&home).unwrap(), ["guild@watch", "post@watch"]);
    let local = json!({"hasTrustDialogAccepted":true,"mcpServers":{"ask":{"command":"ask-kit","env":{"ASK_KIT_CONFIG":home.join("kits")}}}});
    let personal = json!({"mcpServers":{"ask":{"command":"wrong"},"clacks":{"command":"other"}}});
    let project = json!({"mcpServers":{"ask":{"command":"project"},"extra":{"command":"extra"}}});
    let layers = [json!({"enabledPlugins":{"tower@watch":true},"skillOverrides":{"old":"on"}})];
    let source = Source {
        home: &home,
        folder: &folder,
        local: &local,
        personal: &personal,
        project: &project,
        layers: &layers,
        env: &|_| None,
    };
    let selected = Selection {
        mcp: vec!["ask".into()],
        plugins: vec!["guild@watch".into()],
        skills: vec!["rota".into()],
        kits: vec!["code".into()],
        refuse: serde_json::from_value(
            json!([{"tool":"Bash","match":"sleep","why":"Use the result"}]),
        )
        .unwrap(),
    };
    let b = ::harness::Brief {
        role: Role::Reviewer,
        session_id: Some("fresh".into()),
        folder: Some(folder.clone()),
        sandbox: Some(Sandbox {
            hosts: vec!["watch.invalid".into()],
            write: vec![],
        }),
        ..brief()
    };
    let resume = Resume {
        from: AgentId::new("reviewer-1"),
        session_id: "earlier".into(),
        message: "continue".into(),
        messages: vec![],
        by_person: false,
    };
    let attach = |table: Option<Selection>| {
        let launch = serde_json::from_value(json!({
            "agent":"reviewer-2","group":"watch","machine":"local","brief":b,"resume":resume
        }))
        .unwrap();
        let fresh = Claude.interactive(&b).unwrap();
        let mut effect = ::harness::run(&Claude, None, fresh, launch);
        let allocations = std::cell::Cell::new(0);
        let expected = usize::from(table.is_some());
        adapter()
            .attach(&mut effect, table.map(|t| (json!({}), t)), || {
                allocations.set(allocations.get() + 1);
                Some(format!(
                    "watch-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ))
            })
            .unwrap();
        assert_eq!(allocations.get(), expected);
        let ::harness::Effect::Run {
            program,
            launch,
            resume,
            ..
        } = effect
        else {
            unreachable!()
        };
        let ::harness::ResumeRun::Try {
            program: resumed, ..
        } = *resume.unwrap()
        else {
            unreachable!()
        };
        let check = launch.check.unwrap();
        assert_eq!(check.cleanup.is_some(), expected == 1);
        let request = |p: Program| serde_json::from_str::<Request>(&p.env[0].1).unwrap();
        [
            (program, request(check.program)),
            (resumed, request(check.resuming.unwrap())),
        ]
    };
    for (program, request) in attach(None) {
        assert!(request.directory.is_none() && request.selection.is_none());
        assert!(request.settings.is_null());
        assert!(
            !program
                .argv
                .iter()
                .any(|s| matches!(s.as_str(), "--strict-mcp-config" | "--mcp-config"))
        );
    }
    let prepare = |program: &Program, request: Request| {
        let dir = request.directory.unwrap();
        assert!(!dir.exists());
        let tail = &program.argv[program
            .argv
            .iter()
            .position(|s| s == "--strict-mcp-config")
            .unwrap()..];
        assert_eq!(tail[1], "--mcp-config");
        assert_eq!(Path::new(&tail[2]), dir.join("mcp.json"));
        assert_eq!(tail[3], "--settings");
        assert_eq!(Path::new(&tail[4]), dir.join("settings.json"));
        let mut targets = Targets::endpoint("https://watch.invalid");
        source.prepare(
            &mut targets,
            &request.selection.unwrap(),
            &dir,
            request.settings,
        )?;
        Ok::<_, String>((dir, targets))
    };
    for (program, request) in attach(Some(Selection::default())) {
        let (dir, _) = prepare(&program, request).unwrap();
        assert_eq!(
            read(&dir.join("mcp.json")).unwrap(),
            json!({"mcpServers":{}})
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
    for (program, request) in attach(Some(Selection {
        plugins: vec!["post@watch".into()],
        ..Selection::default()
    })) {
        assert!(matches!(prepare(&program, request), Err(why) if why.contains("post@watch")));
    }
    for (id, (program, request)) in ["fresh", "earlier"].into_iter().zip(attach(Some(selected))) {
        let (dir, targets) = prepare(&program, request).unwrap();
        assert_eq!(
            program.argv.last().unwrap(),
            if id == "fresh" {
                dir.join("settings.json").display().to_string()
            } else {
                resume.message.clone()
            }
            .as_str()
        );
        let strict = read(&dir.join("mcp.json")).unwrap();
        assert_eq!(strict["mcpServers"], json!(targets.servers));
        assert_eq!(targets.servers.len(), 1);
        assert_eq!(targets.servers["ask"]["command"], "ask-kit");
        assert_eq!(
            targets.servers["ask"]["env"]["ASK_KIT_CONFIG"],
            json!(dir.join("ask-kit"))
        );
        assert_eq!(
            read(&dir.join("ask-kit/config.json")).unwrap(),
            json!({"domains":{"code":{}},"aliases":{"rust":"code"}})
        );
        let settings = read(&dir.join("settings.json")).unwrap();
        assert_eq!(
            settings["enabledPlugins"],
            json!({"guild@watch":true,"post@watch":false,"tower@watch":false})
        );
        for name in ["old", "bell", "guild:chalk", "guild:ink", "guild:paper"] {
            assert_eq!(settings["skillOverrides"][name], "off", "{name}");
            for suffix in ["", " *"] {
                assert!(
                    listed(
                        &settings["permissions"]["deny"],
                        &format!("Skill({name}{suffix})")
                    ),
                    "{name}"
                );
            }
        }
        assert!(!listed(&settings["permissions"]["deny"], "Skill(rota)"));
        assert!(settings["skillOverrides"].get("rota").is_none());
        assert!(
            settings["env"][super::ORIGIN_ENV]
                .as_str()
                .unwrap()
                .contains(id)
        );
        assert_eq!(settings["sandbox"]["enabled"], true);
        assert_eq!(
            settings["statusLine"]["command"],
            super::statusline::COMMAND
        );
        assert!(
            settings["hooks"]["PreToolUse"].is_array()
                && settings["hooks"]["PostToolBatch"].is_array()
        );
        for name in super::AGENT_DENY.iter().chain(&super::READER_DENY) {
            assert!(listed(&settings["permissions"]["deny"], name), "{name}");
        }
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
        for file in [
            "settings.json",
            "mcp.json",
            "rules.json",
            "ask-kit/config.json",
        ] {
            assert_eq!(
                fs::metadata(dir.join(file)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
    remote_requests(&source, &home);
    assert!(source.server("extra").is_err());
    let layers = [
        json!({}),
        json!({"enableAllProjectMcpServers":true}),
        json!({}),
    ];
    let untrusted = Source {
        layers: &layers,
        ..source
    };
    assert!(untrusted.server("extra").is_err());
    let approved = json!({"hasTrustDialogAccepted":true,"enabledMcpjsonServers":["extra"]});
    assert_eq!(
        Source {
            local: &approved,
            ..untrusted
        }
        .server("extra")
        .unwrap()["command"],
        "extra"
    );
    fs::remove_dir_all(home).unwrap();
}

#[cfg(test)]
fn remote_requests(source: &Source<'_>, home: &Path) {
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let endpoint = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let env = |key: &str| match key {
        "HTTPS_PROXY" => Some("http://vimes:secret@proxy.invalid".into()),
        "ANTHROPIC_BASE_URL" => Some(url.clone()),
        "API_KEY" => Some("city".into()),
        _ => None,
    };
    let entry = |kind: &str| {
        json!({
            "type":kind,
            "url":format!("${{ANTHROPIC_BASE_URL}}/{kind}?route=${{HTTPS_PROXY:-fallback}}&key=${{API_KEY}}"),
            "headers":{"X-Route":"watch${HTTPS_PROXY}", "X-Token":"bell${ANTHROPIC_AUTH_TOKEN:-fallback}", "X-Key":"${API_KEY}"}
        })
    };
    let project = json!({"mcpServers":{"post":entry("http"),"stream":entry("sse")}});
    let remote = Source {
        project: &project,
        local: &json!({"hasTrustDialogAccepted":true,"enableAllProjectMcpServers":true}),
        env: &env,
        ..*source
    };
    let mut targets = Targets::endpoint(&format!("http://{}", endpoint.local_addr().unwrap()));
    let table = Selection {
        mcp: vec!["post".into(), "stream".into()],
        ..Selection::default()
    };
    let dir = home.join("remote");
    remote
        .prepare(
            &mut targets,
            &table,
            &dir,
            json!({"permissions":{"deny":[]}}),
        )
        .unwrap();
    let file = read(&dir.join("mcp.json")).unwrap();
    assert_eq!(file["mcpServers"], json!(targets.servers));
    for word in ["secret", "fallback", "proxy.invalid"] {
        assert!(!file.to_string().contains(word));
    }
    let init = json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"post","version":"1"}}});
    let list = json!({"jsonrpc":"2.0","id":2,"result":{"tools":[]}});
    let requests = std::thread::spawn(move || {
        let mut requests = Vec::new();
        let events = format!("data: /send\n\ndata: {init}\n\ndata: {list}\n\n");
        for body in [
            init.to_string(),
            String::new(),
            list.to_string(),
            events,
            String::new(),
            String::new(),
            String::new(),
        ] {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            let headers = headers.to_ascii_lowercase();
            let len = headers
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .map_or(0, |s| s.parse().unwrap());
            reader.read_exact(&mut vec![0; len]).unwrap();
            requests.push(headers);
            let mime = if body.starts_with("data:") {
                "text/event-stream"
            } else {
                "application/json"
            };
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        }
        requests
    });
    targets.check(&table.mcp, Instant::now()).unwrap();
    let requests = requests.join().unwrap();
    assert_eq!(requests.len(), 7);
    assert!(requests[0].starts_with("post /http?route=&key=city "));
    assert!(requests[3].starts_with("get /sse?route=&key=city "));
    for headers in requests {
        assert!(!headers.contains("secret") && !headers.contains("fallback"));
        for header in ["x-route: watch", "x-token: bell", "x-key: city"] {
            assert!(headers.lines().any(|line| line == header), "{header}");
        }
    }
}
