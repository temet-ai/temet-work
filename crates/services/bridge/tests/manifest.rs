//! Manifests and the grants the machine file gives of them, against `probe`, a shell
//! extension that tries what it is told to and says how that went.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bridge::confine::Confined;
use bridge::manifest::{Asked, Entry, FILE, Manifest};
use bridge::rpc::{Failed, Rpc, WAIT};
use serde_json::{Value, json};

/// A folder of this test's own, empty, with its links followed.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("manifest-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir.canonicalize().expect("it is there")
}

/// `probe` in `dir` with a manifest that has `grants`, the lines of its `[grants]`.
fn probe(dir: &Path, grants: &str) -> PathBuf {
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/probe"),
        dir.join("probe"),
    )
    .expect("copied");
    let text = format!(
        "id = \"probe\"\nversion = \"0.1.0\"\nfamily = \"tracker\"\nprotocol = \"tracker/1.0\"\n\
         run = [\"probe\"]\nacts = [\"tracker.close\"]\n\n[grants]\n{grants}\n"
    );
    std::fs::write(dir.join(FILE), text).expect("written");
    dir.to_path_buf()
}

fn texts(list: &[&str]) -> Vec<String> {
    list.iter().map(|t| t.to_string()).collect()
}

fn entry(grants: Asked) -> Entry {
    Entry {
        family: "tracker".into(),
        grants,
        ..Entry::default()
    }
}

/// `probe` from `dir`, started with `entry`.
fn started(dir: &Path, entry: &Entry) -> Rpc {
    let launch = Manifest::read(dir)
        .and_then(|m| m.granted(entry, &[]))
        .expect("granted");
    Rpc::new("probe", "tracker", 1, 13, launch)
}

/// What `probe` says when it is asked to do `what`.
fn said(probe: &Rpc, what: &str) -> Value {
    probe
        .call("issues", json!({ "project": what }), WAIT)
        .unwrap_or_else(|e| panic!("{what}: {e}"))
}

#[test]
fn a_manifest_this_build_cannot_run_is_refused() {
    let dir = folder("refused");
    probe(&dir, "read = [\"./notes\"]\ncommands = [[\"cat\", \"*\"]]");
    let read = Manifest::read(&dir).expect("it reads");
    assert_eq!(
        (read.id.as_str(), read.version.as_str()),
        ("probe", "0.1.0")
    );
    assert_eq!(read, Manifest::read(&dir.join(FILE)).expect("by its file"));
    let good = std::fs::read_to_string(dir.join(FILE)).expect("the text");
    let long = format!("commands = [[{}\"cat\"]]", "\"cat\", ".repeat(40));
    for (was, is, why) in [
        ("id = \"probe\"", "id =", "does not parse"),
        (
            "id = \"probe\"",
            "id = \"probe\"\ncolour = 1",
            "does not parse",
        ),
        (
            "id = \"probe\"",
            "id = \"../probe\"",
            "the id takes letters",
        ),
        ("[grants]", "[grants]\nroot = true", "does not parse"),
        (
            "\"tracker\"",
            "\"check\"",
            "this build runs no check extension",
        ),
        ("tracker/1.0", "tracker/2.0", "this build speaks tracker/1."),
        ("tracker/1.0", "runner/1.0", "this build speaks tracker/1."),
        ("tracker.close", "tracker.clsoe", "acts names tracker.clsoe"),
        ("tracker.close", "runner.stop", "acts names runner.stop"),
        ("[\"probe\"]", "[\"../probe\"]", "beside the manifest"),
        (
            "[\"probe\"]",
            "[\"/bin/sh\"]",
            "no file in the manifest's folder",
        ),
        ("[\"probe\"]", "[]", "run names no program"),
        ("0.1.0", "0.1\\u001b[2J", "a terminal does not show"),
        ("./notes", "./no\\u202etes", "a terminal does not show"),
        ("./notes", "notes", "not a whole path"),
        ("./notes", ".//etc", "not a whole path"),
        ("./notes", "~//etc", "not a whole path"),
        ("./notes", "./", "not a whole path"),
        ("./notes", "./a/../../b", "not a whole path"),
        ("./notes", "{folder}/a", "not a whole path"),
        ("./notes", "/", "too wide"),
        ("\"cat\", \"*\"", "\"*\"", "names the program itself"),
        ("\"cat\", \"*\"", "", "no program"),
        ("commands = [[\"cat\", \"*\"]]", &long, "over 32 arguments"),
        (
            "read =",
            "net = [\"https://a.example.com/b\"]\nread =",
            "net takes host names",
        ),
        ("read =", "env = [\"A=B\"]\nread =", "not a variable's name"),
        (
            "read =",
            "env = [\"TEMET_WORK_PERSON_TOKEN\"]\nread =",
            "temet-work's own",
        ),
        (
            "read =",
            "env = [\"A\"]\nsecrets = [\"A\"]\nread =",
            "in env and in secrets",
        ),
    ] {
        assert!(good.contains(was), "{was}");
        std::fs::write(dir.join(FILE), good.replacen(was, is, 1)).expect("written");
        let refused = Manifest::read(&dir).expect_err(is);
        assert!(refused.contains(why), "{is}: {refused}");
        assert!(!refused.contains('\u{1b}'), "{is}: {refused}");
    }
    std::fs::write(dir.join(FILE), good.replace("tracker/1.0", "tracker/1.99")).expect("written");
    Manifest::read(&dir).expect("a newer minor version is read");
    std::fs::write(dir.join(FILE), format!("{good}#{}", "o".repeat(70_000))).expect("written");
    let refused = Manifest::read(&dir).expect_err("too long");
    assert!(refused.contains("over 65536 bytes"), "{refused}");
    let held = read.preview(Confined::Yes { tcp: true }).expect("shown");
    for line in [
        "probe 0.1.0, a tracker extension that speaks tracker/1.0",
        "Programs it starts: cat *",
        "Reads: ./notes, which is not there",
        "Secrets sent with each call: none",
        "refused in a read-only run: tracker.close",
        "which host it reaches, UDP and a command's arguments are shown and not enforced",
        "It can also read, whatever is granted: /lib, ",
    ] {
        assert!(held.contains(line), "{line}: {held}");
    }
    assert!(!held.contains("/etc/hosts"), "no host is asked for: {held}");
    let free = read
        .preview(Confined::No("macOS has no Landlock"))
        .expect("shown");
    assert!(
        free.contains("On this machine: not confined: macOS has no Landlock")
            && !free.contains("It can also read"),
        "{free}"
    );
    for family in ["runtime", "runner", "tracker"] {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/ext");
        let example = Manifest::read(&example.join(family)).expect(family);
        assert_eq!(example.family, family);
        assert!(!example.acts.is_empty(), "{family}");
    }
}

#[test]
fn the_machine_file_narrows_what_a_manifest_asks_for_and_never_widens_it() {
    let dir = folder("narrow");
    for made in ["data/inner", "state", "out"] {
        std::fs::create_dir_all(dir.join(made)).expect("made");
    }
    std::os::unix::fs::symlink("/etc", dir.join("data/etc")).expect("linked");
    std::os::unix::fs::symlink(dir.join("data/inner"), dir.join("near")).expect("linked");
    probe(
        &dir,
        "net = [\"*.clacks.invalid\"]\nread = [\"./data\", \"./data/etc\"]\nwrite = [\"./state\"]\n\
         commands = [[\"git\", \"fetch\", \"*\"], [\"git\", \"*\", \"now\"]]\nenv = [\"LAMP\"]\n\
         secrets = [\"TOKEN\"]",
    );
    let manifest = Manifest::read(&dir).expect("it reads");
    let home = dir.to_string_lossy().into_owned();
    let read = |p: &str| Asked {
        read: texts(&[p]),
        ..Asked::default()
    };
    let write = |p: &str| Asked {
        write: texts(&[p]),
        ..Asked::default()
    };
    let command = |c: &[&str]| Asked {
        commands: vec![texts(c)],
        ..Asked::default()
    };
    let net = |h: &str| Asked {
        net: texts(&[h]),
        ..Asked::default()
    };
    for grants in [
        Asked::default(),
        read("./data"),
        read("./data/inner"),
        read("./near"),
        read(&format!("{home}/data/inner")),
        read("./state"),
        write("./state"),
        command(&["git", "fetch", "*"]),
        command(&["git", "fetch", "origin", "main"]),
        command(&["git", "stash", "now"]),
        net("*.clacks.invalid"),
        net("api.clacks.invalid"),
    ] {
        manifest
            .granted(&entry(grants.clone()), &[])
            .unwrap_or_else(|e| panic!("{grants:?}: {e}"));
    }
    for (grants, why) in [
        (read("./out"), "read has ./out, which its manifest does not"),
        (read("./data/etc"), "a link out of the manifest's folder"),
        (
            read(&format!("{home}/data/etc")),
            "which its manifest does not",
        ),
        (read("./data/none"), "./data/none: entity not found"),
        (write("./data"), "write has ./data"),
        (command(&["git", "*"]), "commands has git *"),
        (command(&["git", "fetch"]), ""),
        (command(&["git", "push", "origin"]), "commands has git push"),
        (command(&["git", "*", "*"]), "commands has git * *"),
        (net("ankh.invalid"), "net has ankh.invalid"),
        (net("badclacks.invalid"), "net has badclacks.invalid"),
        (
            Asked {
                env: texts(&["HOME"]),
                ..Asked::default()
            },
            "env has HOME",
        ),
    ] {
        match manifest.granted(&entry(grants.clone()), &[]) {
            Ok(_) => assert!(why.is_empty(), "{grants:?} was granted"),
            Err(refused) => assert!(
                !why.is_empty() && refused.contains(why),
                "{grants:?}: {refused}"
            ),
        }
    }
    let kept = [dir.join("state/inner")];
    let refused = manifest
        .granted(&entry(write("./state")), &kept)
        .expect_err("it holds a folder kept out");
    assert!(refused.contains("which no extension may"), "{refused}");
    let other = Entry {
        family: "runner".into(),
        ..Entry::default()
    };
    let refused = manifest.granted(&other, &[]).expect_err("another family");
    assert!(
        refused.contains("it is a tracker, not a runner"),
        "{refused}"
    );

    let granted = started(&dir, &entry(read("./data/inner")));
    std::fs::remove_dir(dir.join("data/inner")).expect("removed");
    std::os::unix::fs::symlink(dir.join("out"), dir.join("data/inner")).expect("linked");
    let Err(Failed::Unanswered(why)) = granted.call("issues", json!({"project": "folder"}), WAIT)
    else {
        panic!("a grant that now leads elsewhere is not followed");
    };
    assert!(why.contains("now leads to"), "{why}");
}

#[test]
fn a_manifests_grants_reach_the_program_and_nothing_else_does() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("reach");
    probe(
        &dir,
        "env = [\"CARGO_PKG_NAME\", \"CARGO_PKG_VERSION\"]\nsecrets = [\"TOKEN\", \"KEY\"]",
    );
    let token = dir.join("token");
    std::fs::write(&token, "octarine\n").expect("written");
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).expect("mode");
    let one = Entry {
        grants: Asked {
            env: texts(&["CARGO_PKG_NAME"]),
            ..Asked::default()
        },
        secrets: BTreeMap::from([("TOKEN".into(), format!("file:{}", token.display()))]),
        ..entry(Asked::default())
    };
    let probe = started(&dir, &one);
    probe.record();
    for (name, value) in [
        ("CARGO_PKG_NAME", "bridge"),
        ("CARGO_PKG_VERSION", "absent"),
        ("CARGO_MANIFEST_DIR", "absent"),
        ("HOME", "absent"),
        ("TOKEN", "absent"),
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("LANG", "C.UTF-8"),
    ] {
        assert_eq!(said(&probe, &format!("env {name}")), value, "{name}");
    }
    assert_eq!(said(&probe, "folder"), dir.to_string_lossy().as_ref());
    let meta = json!({
        "features": [], "protocol": "tracker/1.13", "secrets": {"TOKEN": "[secret]"},
    });
    assert_eq!(
        said(&probe, "meta"),
        meta,
        "KEY was not granted, so it is absent"
    );
    assert_eq!(
        probe.call("issues", json!({"project": "fail"}), WAIT),
        Err(Failed::Answered {
            message: "refused [secret]".into(),
            data: Some(meta),
        }),
        "an error is cleaned as an answer is"
    );
    let recorded = serde_json::to_string(&probe.recorded()).expect("JSON");
    assert!(!recorded.contains("octarine"), "{recorded}");

    let before = probe.generation();
    let (here, there) = (folder("here"), folder("there"));
    for at in [&here, &there] {
        let placed = probe.in_folder(at).expect("a child of its own");
        assert_eq!(said(&placed, "folder"), at.to_string_lossy().as_ref());
    }
    assert!(probe.in_folder(&dir.join("gone")).is_none());
    assert_eq!(probe.generation(), before, "the shared child went on");

    std::fs::write(&token, "o".repeat(70_000)).expect("written");
    let Err(Failed::Refused(why)) = probe.call("issues", json!({"project": "meta"}), WAIT) else {
        panic!("a secret too long to be one is refused");
    };
    assert!(why.contains("over 65536 bytes"), "{why}");
}

#[test]
fn a_read_only_run_makes_no_call_in_acts_and_holds_up_no_other_run() {
    let dir = folder("acts");
    probe(&dir, "");
    let held = Entry {
        acts: texts(&["tracker.comment"]),
        ..entry(Asked::default())
    };
    let probe = started(&dir, &held);
    let read_only = probe.read_only();
    for act in ["close", "comment"] {
        let refused = format!(
            "extension probe: tracker.{act} is in its acts, the calls that change something, and \
             this run is read only"
        );
        assert_eq!(read_only.held_back(act), Some(refused.clone()));
        let again = read_only.clone();
        let params = json!({"project": "folder"});
        let called = std::thread::spawn(move || {
            (
                again.call(act, params.clone(), WAIT),
                again.call_bounded(act, params, WAIT),
            )
        });
        let refused = Failed::Refused(refused);
        let (called, bounded) = called.join().expect("joined");
        assert_eq!(called, Err(refused.clone()), "whatever thread makes it");
        assert_eq!(bounded, Err(refused));
    }
    assert_eq!(probe.generation(), 0, "the program was never started");
    said(&read_only, "folder");
    probe
        .call("close", json!({"project": "folder"}), WAIT)
        .expect("a run that may change things makes the call");
    let refused = started(&dir, &held);
    refused.discover().expect("its manifest says tracker/1.0");
    let manifest = std::fs::read_to_string(dir.join(FILE)).expect("the text");
    std::fs::write(
        dir.join(FILE),
        manifest.replace("tracker/1.0", "tracker/1.2"),
    )
    .expect("said");
    assert_eq!(
        started(&dir, &held).discover(),
        Err("extension probe speaks tracker/1.0; its manifest says tracker/1.2".into())
    );
}

/// With Landlock a program reaches what it was granted and nothing else, and the same
/// program with no manifest reaches all of it, so each refusal is the grants' doing.
#[test]
fn landlock_holds_the_program_to_what_it_was_granted() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("landlock");
    let about = folder("landlock-folder");
    std::fs::create_dir_all(dir.join("notes")).expect("made");
    std::fs::create_dir_all(dir.join("state")).expect("made");
    std::fs::write(dir.join("notes/open"), "Mind the dragon\n").expect("written");
    std::fs::write(dir.join("closed"), "octarine\n").expect("written");
    std::fs::write(about.join("open"), "Feed Errol\n").expect("written");
    let tool = dir.join("notes/tool");
    std::fs::write(&tool, "#!/bin/sh\necho Ook\n").expect("written");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("mode");
    probe(
        &dir,
        "net = [\"example.com\"]\nread = [\"./notes\", \"{folder}\"]\nwrite = [\"./state\"]\n\
         commands = [[\"perl\", \"*\"]]",
    );
    let granted = Asked {
        read: texts(&["./notes", "{folder}"]),
        write: texts(&["./state"]),
        commands: vec![texts(&["perl", "*"])],
        ..Asked::default()
    };
    let held = started(&dir, &entry(granted.clone()));
    let free = Rpc::new(
        "probe",
        "tracker",
        1,
        13,
        vec![dir.join("probe").display().to_string()],
    );
    let at = |name: &str| dir.join(name).display().to_string();
    let perl_reads =
        |file: &str| format!("run perl -e 'print open(F, q(<), q({file})) ? <F> : $!'");
    let connects = "run perl -e 'socket(S, 2, 1, 0); print connect(S, pack(q(Sna4x8), 2, 9, \
                    pack(q(C4), 127, 0, 0, 1))) ? q(connected) : $!'";
    let (open, closed) = (at("notes/open"), at("closed"));
    let (kept, lost) = (at("state/kept"), at("lost"));
    let run_tool = format!("run {}", tool.display());
    let about_open = format!("read {}", about.join("open").display());
    for (what, reaches, refused) in [
        (format!("read {open}"), "read Mind the dragon", None),
        (perl_reads(&open), "Mind the dragon", None),
        (format!("write {kept}"), "written", None),
        (format!("read {closed}"), "read octarine", Some("denied")),
        (perl_reads(&closed), "octarine", Some("Permission denied")),
        (about_open.clone(), "read Feed Errol", Some("denied")),
        (format!("write {open}"), "written", Some("denied")),
        (format!("write {lost}"), "written", Some("denied")),
        (run_tool.clone(), "Ook", Some("failed")),
    ] {
        assert_eq!(said(&free, &what), reaches, "{what}, unconfined");
        let said = said(&held, &what);
        match (held.confined().expect("it says"), refused) {
            (Confined::Yes { .. }, Some(refused)) => assert!(
                said.as_str().is_some_and(|s| s.starts_with(refused)),
                "{what}: {said}"
            ),
            _ => assert_eq!(said, reaches, "{what}"),
        }
    }
    let placed = held.in_folder(&about).expect("a child of its own");
    assert_eq!(
        said(&placed, &about_open),
        "read Feed Errol",
        "the call's folder"
    );
    assert_ne!(said(&free, connects), "Permission denied", "unconfined");
    let with_host = Asked {
        net: texts(&["example.com"]),
        ..granted.clone()
    };
    let with_host = started(&dir, &entry(with_host));
    assert_ne!(
        said(&with_host, connects),
        "Permission denied",
        "a host granted"
    );
    assert_eq!(free.confined(), None);
    assert_eq!(bridge::confine::here().ok(), held.confined());
    let text = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let listed = text("/sys/kernel/security/lsm");
    let release = text("/proc/sys/kernel/osrelease");
    let mut release = release
        .split(['.', '-'])
        .map_while(|n| n.trim().parse::<u32>().ok());
    let release = (release.next(), release.next());
    match held.confined() {
        Some(Confined::Yes { tcp }) => {
            assert_eq!(tcp, release >= (Some(6), Some(7)), "{release:?}");
            let refused = said(&held, connects) == "Permission denied";
            assert_eq!(refused, tcp, "no host is granted");
        }
        _ => assert!(
            !listed.split(',').any(|l| l.trim() == "landlock"),
            "{listed}"
        ),
    }
    eprintln!("confined: {:?}", held.confined());

    let missing = Asked {
        commands: vec![texts(&["perl-of-ankh"])],
        ..Asked::default()
    };
    let text = std::fs::read_to_string(dir.join(FILE)).expect("the text");
    std::fs::write(
        dir.join(FILE),
        text.replace("\"perl\", \"*\"", "\"perl-of-ankh\""),
    )
    .expect("said");
    let stopped = started(&dir, &entry(missing)).call("issues", json!({}), WAIT);
    assert!(
        matches!(&stopped, Err(Failed::Unanswered(why)) if why.contains("perl-of-ankh is not on")),
        "a grant that cannot be applied starts nothing: {stopped:?}"
    );
}
