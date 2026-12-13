use ::harness::session::{Request, Targets, effective};
use toml::Value;

pub(super) fn resolve(_: &Request) -> Result<Targets, String> {
    let home = super::usage::home().ok_or("missing account folder")?;
    let text = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err("cannot read provider configuration".into()),
    };
    let config: toml::Table =
        toml::from_str(&text).map_err(|_| "invalid provider configuration")?;
    let auth = std::fs::read(home.join("auth.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let chat = auth
        .as_ref()
        .is_some_and(|a| a["auth_mode"] == "chatgpt" || a["tokens"].is_object());
    endpoint(&config, chat, |k| std::env::var(k).ok()).map(|url| Targets::endpoint(&url))
}

fn endpoint(
    config: &toml::Table,
    chat: bool,
    env: impl Fn(&str) -> Option<String>,
) -> Result<String, String> {
    let profile = config
        .get("profile")
        .and_then(Value::as_str)
        .and_then(|name| config.get("profiles")?.get(name));
    let field = |key: &str| {
        profile
            .and_then(|p| p.get(key))
            .or_else(|| config.get(key))
            .and_then(Value::as_str)
    };
    let provider = field("model_provider").unwrap_or("openai");
    let configured = config
        .get("model_providers")
        .and_then(|p| p.get(provider))
        .and_then(|p| p.get("base_url"))
        .and_then(Value::as_str);
    let base = if let Some(url) = configured {
        url.to_string()
    } else if provider == "openai" {
        field("openai_base_url")
            .map(str::to_owned)
            .or_else(|| env("OPENAI_BASE_URL"))
            .unwrap_or_else(|| {
                if chat {
                    field("chatgpt_base_url").unwrap_or("https://chatgpt.com")
                } else {
                    "https://api.openai.com"
                }
                .into()
            })
    } else {
        return Err("provider endpoint missing".into());
    };
    Ok(effective(&base, env))
}

#[test]
fn readiness_uses_the_effective_endpoint() {
    let config = toml::from_str(
        "model_provider = 'watch'\n[model_providers.watch]\nbase_url = 'http://watch.invalid:4012'",
    )
    .unwrap();
    assert_eq!(
        endpoint(&config, true, |_| None).unwrap(),
        "http://watch.invalid:4012"
    );
    assert_eq!(
        endpoint(&toml::Table::new(), false, |k| (k == "OPENAI_BASE_URL")
            .then(|| "https://watch.invalid".into()))
        .unwrap(),
        "https://watch.invalid"
    );
    assert_eq!(
        endpoint(&toml::Table::new(), true, |_| None).unwrap(),
        "https://chatgpt.com"
    );
}
