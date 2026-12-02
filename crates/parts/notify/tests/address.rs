//! Reading a reference's address from a file.

use notify::address;

const WATCH: &str = "https://hooks.example.com/watch";

#[test]
fn a_file_reference_must_be_its_owners_alone() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("notify-file-reference");
    std::fs::create_dir_all(&dir).expect("a folder");
    let path = dir.join("hook");
    std::fs::write(&path, format!("{WATCH}\n")).expect("written");
    let reference = format!("file:{}", path.display());
    let none = |_: &str| None;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
        let refused = address(&reference, &none).expect_err("readable by others");
        assert!(refused.to_string().contains("make it 0600"), "{refused}");
        assert!(!refused.to_string().contains(WATCH), "{refused}");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode");
    }
    assert_eq!(address(&reference, &none), Ok(WATCH.to_string()));
    std::fs::remove_dir_all(&dir).expect("removed");
}

#[test]
fn a_missing_file_or_an_unset_variable_cannot_be_read() {
    let none = |_: &str| None;
    let missing = address("file:/nonexistent/temet-work/hook", &none).expect_err("missing");
    assert_eq!(
        missing.to_string(),
        "the file /nonexistent/temet-work/hook is missing"
    );
    let unset = address("env:HOOK", &none).expect_err("unset");
    assert_eq!(unset.to_string(), "the variable HOOK is not set");
    let empty = address("env:HOOK", &|_: &str| Some("  ".into())).expect_err("empty");
    assert_eq!(empty.to_string(), "it holds no address");
}
