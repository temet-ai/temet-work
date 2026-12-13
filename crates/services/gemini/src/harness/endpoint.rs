use ::harness::session::{Request, Targets, effective};

pub(super) fn resolve(_: &Request) -> Result<Targets, String> {
    Ok(Targets::endpoint(&endpoint(|k| std::env::var(k).ok())))
}

fn endpoint(env: impl Fn(&str) -> Option<String>) -> String {
    let base = if env("GOOGLE_GENAI_USE_VERTEXAI")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    {
        env("GOOGLE_VERTEX_BASE_URL").unwrap_or_else(|| {
            match env("GOOGLE_CLOUD_LOCATION").as_deref() {
                None | Some("global") => "https://aiplatform.googleapis.com".into(),
                Some(region) => format!("https://{region}-aiplatform.googleapis.com"),
            }
        })
    } else if let Some(base) = env("GOOGLE_GEMINI_BASE_URL") {
        base
    } else if env("GEMINI_API_KEY").is_some() || env("GOOGLE_API_KEY").is_some() {
        "https://generativelanguage.googleapis.com".into()
    } else {
        env("CODE_ASSIST_ENDPOINT").unwrap_or_else(|| "https://cloudcode-pa.googleapis.com".into())
    };
    effective(&base, env)
}

#[test]
fn readiness_uses_the_effective_endpoint() {
    for (var, value, expected) in [
        (
            "GOOGLE_GEMINI_BASE_URL",
            "https://watch.invalid",
            "https://watch.invalid",
        ),
        (
            "GOOGLE_GENAI_USE_VERTEXAI",
            "true",
            "https://aiplatform.googleapis.com",
        ),
        (
            "GEMINI_API_KEY",
            "vimes",
            "https://generativelanguage.googleapis.com",
        ),
    ] {
        assert_eq!(
            endpoint(|k| (k == var).then(|| value.into())),
            expected,
            "{var}"
        );
    }
}
