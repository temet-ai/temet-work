use std::borrow::Cow;
use temet_work_model::redact::text;

#[test]
fn redaction_replaces_only_complete_credential_shapes() {
    for (prefix, n, kind) in [
        ("ghp_", 36, "github"),
        ("gho_", 36, "github"),
        ("ghu_", 36, "github"),
        ("ghs_", 36, "github"),
        ("ghr_", 36, "github"),
        ("github_pat_", 22, "github"),
        ("sk-ant-", 20, "anthropic"),
        ("sk-", 20, "openai"),
        ("sk-proj-", 20, "openai"),
        ("AKIA", 16, "aws"),
        ("xoxb-", 10, "slack"),
        ("xoxp-", 10, "slack"),
        ("xoxs-", 10, "slack"),
        ("xoxa-", 10, "slack"),
        ("xoxr-", 10, "slack"),
    ] {
        let token = format!("{prefix}{}", "A".repeat(n));
        let raw = format!("Vimes 🔑 «{token}», {token}.");
        let expected = format!("Vimes 🔑 «[redacted:{kind}]», [redacted:{kind}].");
        assert_eq!(text(&raw), expected, "{prefix}");
        assert!(matches!(text(&expected), Cow::Borrowed(_)), "{prefix}");
        if prefix != "sk-proj-" {
            assert!(
                matches!(text(&token[..token.len() - 1]), Cow::Borrowed(_)),
                "{prefix}"
            );
        }
        for extra in ["task", "_", "-"] {
            assert!(
                matches!(text(&format!("{extra}{token}")), Cow::Borrowed(_)),
                "{prefix}"
            );
        }
    }
    for label in [
        "PRIVATE KEY",
        "RSA PRIVATE KEY",
        "OPENSSH PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
    ] {
        let block = format!("-----BEGIN {label}-----\r\nWatch\n-----END {label}-----");
        assert_eq!(
            text(&format!("Note:{block} done")),
            "Note:[redacted:private-key] done",
            "{label}"
        );
        assert_eq!(
            text(block.split("-----END").next().unwrap()),
            "[redacted:private-key]",
            "{label}"
        );
    }
    for plain in [
        "",
        "Sgt. Angua 🐺",
        "sk-1",
        "-----BEGIN PUBLIC KEY-----",
        "-----BEGIN PRIVATÉ KEY-----",
    ] {
        assert!(
            matches!(text(plain), Cow::Borrowed(s) if s == plain),
            "{plain}"
        );
    }
    for other in [
        format!("AKIA{}", "1".repeat(17)),
        format!("AKIA{}", "a".repeat(16)),
        format!("task-{}", "a".repeat(25)),
    ] {
        assert!(matches!(text(&other), Cow::Borrowed(_)), "{other}");
    }
}
