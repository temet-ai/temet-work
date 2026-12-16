//! Finds an agent's conversation by the record its status line kept, and checks that
//! record before a resume.

use std::path::Path;

use super::statusline::{Record, record_file};
use ::harness::Session;

/// Whether `a` and `b` name one folder, as written or once both are resolved.
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The id of `session`'s conversation: that of the one record under `state` its launch
/// kept in its folder. None when either is not known, or its launch kept no record
/// there or more than one.
pub fn find(state: &Path, session: &Session) -> Option<String> {
    let folder = session.folder.as_ref()?;
    let launch = session.launch_sha256.as_ref()?;
    let mut kept = std::fs::read_dir(state.join("sessions"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_prefix("agy-")?.strip_suffix(".json")?;
            let record = Record::read(&record_file(state, id)?)?;
            let fits = record.launch_sha256.as_ref() == Some(launch)
                && same_folder(&record.folder, folder);
            fits.then(|| id.to_string())
        });
    kept.next().filter(|_| kept.next().is_none())
}

/// Whether the conversation `id` can be resumed in `folder`: its record under `state`
/// names that folder, and agy's `home` holds its file.
pub fn has_session(home: &Path, state: &Path, folder: &Path, id: &str) -> Result<(), String> {
    let Some(file) = record_file(state, id) else {
        return Err(format!("{id:?} is not an Antigravity CLI conversation id"));
    };
    if !folder.is_dir() {
        return Err(format!("no folder at {}", folder.display()));
    }
    let Some(record) = Record::read(&file) else {
        return Err(format!("no record of {id} at {}", file.display()));
    };
    if !same_folder(&record.folder, folder) {
        return Err(format!(
            "{id} ran in {}, not in {}",
            record.folder.display(),
            folder.display()
        ));
    }
    let conversation = home.join("conversations").join(format!("{id}.db"));
    if !conversation.is_file() {
        return Err(format!("no conversation at {}", conversation.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{scratch, statusline};
    use super::*;
    use std::path::PathBuf;

    const CARROT: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
    const ANGUA: &str = "2c5f39cb-3ab2-42e3-994a-1127e4ddb538";

    /// A watch folder, another one, a link to the first, agy's home and a state folder.
    struct Yard {
        dir: PathBuf,
        watch: PathBuf,
        other: PathBuf,
        link: PathBuf,
        home: PathBuf,
        state: PathBuf,
    }

    impl Yard {
        fn new(name: &str) -> Yard {
            let dir = scratch(name);
            let at = |n: &str| dir.join(n);
            let yard = Yard {
                watch: at("watch"),
                other: at("other"),
                link: at("link"),
                home: at("home"),
                state: at("state"),
                dir: dir.clone(),
            };
            for d in [&yard.watch, &yard.other, &yard.home.join("conversations")] {
                std::fs::create_dir_all(d).expect("dirs");
            }
            std::os::unix::fs::symlink(&yard.watch, &yard.link).expect("link");
            yard
        }

        /// agy shows its status line for the conversation `id` of the launch `secret`.
        fn line(&self, id: &str, secret: &str) {
            let input = serde_json::json!({"cwd": self.watch, "conversation_id": id});
            let at = statusline::At {
                state: &self.state,
                home: &self.home,
                secret: Some(secret),
                nested: false,
            };
            statusline::run(input.to_string().as_bytes(), &at, &mut statusline::Machine);
        }
    }

    #[test]
    fn each_launch_of_one_task_in_one_folder_is_found_whichever_shows_its_line_first() {
        let yard = Yard::new("find");
        const CHEERY: &str = "3d604adc-4bc3-43f4-aa5b-2238f5eec649";
        const DETRITUS: &str = "4e715bed-5cd4-4405-bb6c-334906ffd75a";
        const UNNAMED: &str = "60937d0f-7ef6-4627-9d8e-556b28119f7c";
        const TORN: &str = "5f826cfe-6de5-4516-8c7d-445a17008e6b";
        let cases = [
            ("the first launch", &yard.watch, Some("first"), Some(CARROT)),
            (
                "the second launch",
                &yard.watch,
                Some("second"),
                Some(ANGUA),
            ),
            (
                "a link to the folder",
                &yard.link,
                Some("first"),
                Some(CARROT),
            ),
            ("another folder", &yard.other, Some("first"), None),
            ("no conversation yet", &yard.watch, Some("third"), None),
            ("two conversations", &yard.watch, Some("fourth"), None),
            ("a launch not known", &yard.watch, None, None),
        ];
        let find_as = |folder: &PathBuf, secret: Option<&str>| {
            let session = Session {
                folder: Some(folder.clone()),
                started_ms: Some(100),
                task_sha256: Some(::harness::task_sha256("Mend the clock")),
                launch_sha256: secret.map(::harness::launch_sha256),
                session_id: None,
            };
            find(&yard.state, &session)
        };
        yard.line("", "first");
        yard.line(ANGUA, "second");
        assert_eq!(find_as(&yard.watch, Some("first")), None, "only the second");
        yard.line(CARROT, "first");
        yard.line(ANGUA, "first");
        yard.line("", "third");
        yard.line(CHEERY, "fourth");
        yard.line(DETRITUS, "fourth");
        std::fs::write(record_file(&yard.state, TORN).unwrap(), "{").expect("torn");
        let unnamed = serde_json::json!({"folder": yard.watch}).to_string();
        std::fs::write(record_file(&yard.state, UNNAMED).unwrap(), unnamed).expect("no launch");
        for (case, folder, secret, found) in cases {
            assert_eq!(find_as(folder, secret).as_deref(), found, "{case}");
        }
        let _ = std::fs::remove_dir_all(&yard.dir);
    }

    #[test]
    fn a_conversation_that_cannot_be_resumed_is_refused_with_the_reason() {
        let yard = Yard::new("check");
        yard.line(CARROT, "octarine");
        let check = |folder: &Path, id: &str| has_session(&yard.home, &yard.state, folder, id);
        let gone = yard.dir.join("gone");
        let cases = [
            (
                "no UUID",
                &yard.watch,
                "../settings",
                "is not an Antigravity CLI conversation id",
            ),
            ("a missing folder", &gone, CARROT, "no folder at"),
            ("an unknown id", &yard.watch, ANGUA, "no record of"),
            ("another folder's", &yard.other, CARROT, "ran in"),
            ("a missing file", &yard.watch, CARROT, "no conversation at"),
        ];
        for (case, folder, id, why) in cases {
            let refused = check(folder, id).expect_err(case);
            assert!(refused.contains(why), "{case}: {refused}");
        }
        let file = yard.home.join(format!("conversations/{CARROT}.db"));
        std::fs::write(file, "").expect("conversation");
        assert_eq!(check(&yard.watch, CARROT), Ok(()));
        assert_eq!(check(&yard.link, CARROT), Ok(()));
        let unnamed = serde_json::json!({"folder": yard.watch}).to_string();
        std::fs::write(record_file(&yard.state, CARROT).unwrap(), unnamed).expect("record");
        assert_eq!(check(&yard.watch, CARROT), Ok(()), "a record of no launch");
        let _ = std::fs::remove_dir_all(&yard.dir);
    }
}
