use ::harness::session::{Request, Targets, effective};

pub(super) fn resolve(_: &Request) -> Result<Targets, String> {
    Ok(Targets::endpoint(&endpoint(|k| std::env::var(k).ok())))
}

fn endpoint(env: impl Fn(&str) -> Option<String>) -> String {
    let base = env("GOOGLE_GEMINI_BASE_URL")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://daily-cloudcode-pa.googleapis.com".into());
    effective(&base, env)
}

#[test]
fn readiness_uses_the_effective_endpoint() {
    for (set, expected) in [
        (None, "https://daily-cloudcode-pa.googleapis.com"),
        (Some(""), "https://daily-cloudcode-pa.googleapis.com"),
        (Some("https://watch.invalid"), "https://watch.invalid"),
    ] {
        let env = |k: &str| {
            set.filter(|_| k == "GOOGLE_GEMINI_BASE_URL")
                .map(String::from)
        };
        assert_eq!(endpoint(env), expected, "{set:?}");
    }
}
