use ::harness::session::{Request, Targets, effective};
use serde_json::Value;

pub(super) fn resolve(request: &Request) -> Result<Targets, String> {
    let mut layers = Vec::new();
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));
    let paths = config
        .map(|c| c.join("opencode/opencode.json"))
        .into_iter()
        .chain(std::env::var_os("OPENCODE_CONFIG").map(Into::into))
        .chain([std::path::PathBuf::from("opencode.json")]);
    for path in paths {
        if path.exists() {
            let bytes = std::fs::read(path).map_err(|_| "cannot read provider configuration")?;
            layers.push(
                serde_json::from_slice(&bytes).map_err(|_| "invalid provider configuration")?,
            );
        }
    }
    if let Ok(text) = std::env::var(super::CONFIG_VAR) {
        layers.push(serde_json::from_str(&text).map_err(|_| "invalid provider configuration")?);
    }
    endpoint(request.model.as_deref(), &layers, |k| std::env::var(k).ok())
        .map(|url| Targets::endpoint(&url))
}

fn endpoint(
    model: Option<&str>,
    layers: &[Value],
    env: impl Fn(&str) -> Option<String>,
) -> Result<String, String> {
    let model = model.or_else(|| layers.iter().rev().find_map(|v| v["model"].as_str()));
    let provider = model
        .and_then(|m| m.split_once('/'))
        .map_or("opencode", |p| p.0);
    let url = layers
        .iter()
        .rev()
        .find_map(|c| c["provider"][provider]["options"]["baseURL"].as_str());
    let key = format!(
        "{}_BASE_URL",
        provider.to_ascii_uppercase().replace(['-', '.'], "_")
    );
    let base = url.map(str::to_owned).or_else(|| env(&key));
    let direct = match (base.as_deref(), provider) {
        (Some(url), _) => url,
        (_, "openrouter") => "https://openrouter.ai",
        (_, "openai") => "https://api.openai.com",
        (_, "anthropic") => "https://api.anthropic.com",
        (_, "google") => "https://generativelanguage.googleapis.com",
        (_, "opencode" | "opencode-go") => "https://opencode.ai",
        _ => return Err("provider endpoint missing".into()),
    };
    Ok(effective(direct, env))
}

#[test]
fn readiness_uses_the_effective_endpoint() {
    let config = serde_json::json!({"model":"watch/hex","provider":{"watch":{"options":{"baseURL":"https://watch.invalid"}}}});
    assert_eq!(
        endpoint(None, &[config], |_| None).unwrap(),
        "https://watch.invalid"
    );
    assert_eq!(
        endpoint(Some("openrouter/watch"), &[], |_| None).unwrap(),
        "https://openrouter.ai"
    );
    assert!(endpoint(Some("watch/hex"), &[], |_| None).is_err());
}
