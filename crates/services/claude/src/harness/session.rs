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
    }
}

fn configure(program: &mut Program, dir: &Path) -> Value {
    let at = program.argv.iter().position(|s| s == "--settings").expect("session settings");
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
        expand(&mut resolved, &|key| std::env::var(key).ok())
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
                let prefix = format!("{}:", name.split('@').next().unwrap_or(name));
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
                    collect_skills(path, &prefix, &mut skills)?;
                }
            }
        }
        collect_skills(self.home, "", &mut skills)?;
        for root in self.folder.ancestors() {
            collect_skills(&root.join(".claude"), "", &mut skills)?;
        }
        settings["skillOverrides"] = json!({});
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
                settings["skillOverrides"][&name] = json!("off");
                settings["permissions"]["deny"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("Skill({name})")));
            }
        }
        settings["disableBundledSkills"] = json!(true);
        settings["syncClaudeAiSkills"] = json!(false);
        settings["disableClaudeAiConnectors"] = json!(true);
        Ok(())
    }
}

fn collect_skills(root: &Path, prefix: &str, names: &mut BTreeSet<String>) -> Result<(), String> {
    for folder in ["skills", "commands"] {
        let entries = match fs::read_dir(root.join(folder)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("cannot inventory skills".into()),
        };
        for entry in entries {
            let path = entry.map_err(|_| "cannot inventory skills")?.path();
            let name = if path.is_dir() {
                path.file_name()
            } else if path.extension().is_some_and(|e| e == "md") {
                path.file_stem()
            } else {
                None
            };
            if let Some(name) = name.and_then(|s| s.to_str()) {
                names.insert(format!("{prefix}{name}"));
            }
        }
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
        plugin.join("skills/ink"),
        home.join("kits"),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    write(
        &home.join("plugins/installed_plugins.json"),
        &json!({"plugins":{"guild@watch":[{"installPath":plugin}],"post@watch":[]}}),
    )
    .unwrap();
    write(
        &home.join("kits/config.json"),
        &json!({"domains":{"code":{},"git":{}},"aliases":{"rust":"code","tree":"git"}}),
    )
    .unwrap();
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
    let mut targets = Targets::endpoint("https://watch.invalid");
    for (id, mut p) in [
        ("fresh", Claude.program(&b)),
        ("earlier", Claude.resume_program(&b, &resume).unwrap()),
    ] {
        let dir = home.join(id);
        assert!(!dir.exists());
        assert!(!p.argv.iter().any(|s| s == "--strict-mcp-config"));
        let settings = configure(&mut p, &dir);
        let tail = &p.argv[p.argv.len() - 6..];
        assert_eq!(tail[0], "--strict-mcp-config");
        assert_eq!(tail[1], "--mcp-config");
        assert_eq!(tail[3], "--settings");
        source
            .prepare(&mut targets, &selected, &dir, settings)
            .unwrap();
        let strict = read(Path::new(&tail[2])).unwrap();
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
        let settings = read(Path::new(&tail[4])).unwrap();
        assert_eq!(
            settings["enabledPlugins"],
            json!({"guild@watch":true,"post@watch":false,"tower@watch":false})
        );
        for name in ["old", "bell", "guild:ink"] {
            assert_eq!(settings["skillOverrides"][name], "off", "{name}");
        }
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
    }
    let empty = home.join("empty");
    let mut targets = Targets::endpoint("https://watch.invalid");
    source
        .prepare(
            &mut targets,
            &Selection::default(),
            &empty,
            configure(&mut Claude.program(&b), &empty),
        )
        .unwrap();
    assert_eq!(
        read(&empty.join("mcp.json")).unwrap(),
        json!({"mcpServers":{}})
    );
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 2);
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
