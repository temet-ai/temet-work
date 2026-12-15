//! Finds an agent's conversation by the record its status line kept, and checks that
//! record before a resume.

use std::path::Path;

use super::statusline::{Record, record_file};
use ::harness::Session;

/// Whether `a` and `b` name one folder, as written or once both are resolved.
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The id of `session`'s conversation: the earliest record under `state` from its start
/// on, with its folder and its task. None when one of the three is not known.
pub fn find(state: &Path, session: &Session) -> Option<String> {
    let folder = session.folder.as_ref()?;
    let started = session.started_ms?;
    let task = session.task_sha256.as_ref()?;
    std::fs::read_dir(state.join("sessions"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_prefix("agy-")?.strip_suffix(".json")?;
            let record = Record::read(&record_file(state, id)?)?;
            let fits = record.at_ms >= started
                && record.task_sha256 == *task
                && same_folder(&record.folder, folder);
            fits.then(|| (record.at_ms, id.to_string()))
        })
        .min()
        .map(|(_, id)| id)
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
    use ::harness::task_sha256;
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

        /// agy shows its status line for the conversation `id` of an agent with `task`.
        fn line(&self, id: &str, task: Option<&str>, now_ms: u64) {
            let input = serde_json::json!({"cwd": self.watch, "conversation_id": id});
            let task = task.map(task_sha256);
            let at = statusline::At {
                state: &self.state,
                home: &self.home,
                task: task.as_deref(),
                now_ms,
                nested: false,
            };
            statusline::run(input.to_string().as_bytes(), &at, &mut statusline::Machine);
        }
    }

    #[test]
    fn each_agent_of_a_folder_is_found_by_its_folder_start_and_task() {
        let yard = Yard::new("find");
        const LATER: &str = "3d604adc-4bc3-43f4-aa5b-2238f5eec649";
        const NO_TASK: &str = "4e715bed-5cd4-4405-bb6c-334906ffd75a";
        yard.line(CARROT, Some("Mend the clock"), 100);
        yard.line(ANGUA, Some("Walk the wall"), 101);
        yard.line(LATER, Some("Mend the clock"), 200);
        yard.line("", Some("Wind the clock"), 100);
        yard.line(NO_TASK, None, 100);
        assert!(!record_file(&yard.state, NO_TASK).unwrap().exists());
        const TORN: &str = "5f826cfe-6de5-4516-8c7d-445a17008e6b";
        std::fs::write(record_file(&yard.state, TORN).unwrap(), "{").expect("torn");
        let cases = [
            (
                "the first agent",
                &yard.watch,
                100,
                Some("Mend the clock"),
                Some(CARROT),
            ),
            (
                "the other agent",
                &yard.watch,
                100,
                Some("Walk the wall"),
                Some(ANGUA),
            ),
            (
                "a later start",
                &yard.watch,
                101,
                Some("Mend the clock"),
                Some(LATER),
            ),
            (
                "started after all",
                &yard.watch,
                201,
                Some("Mend the clock"),
                None,
            ),
            (
                "another folder",
                &yard.other,
                100,
                Some("Mend the clock"),
                None,
            ),
            (
                "a link to the folder",
                &yard.link,
                100,
                Some("Mend the clock"),
                Some(CARROT),
            ),
            (
                "no conversation yet",
                &yard.watch,
                100,
                Some("Wind the clock"),
                None,
            ),
            ("no digest", &yard.watch, 100, None, None),
        ];
        for (case, folder, started, task, found) in cases {
            let session = Session {
                folder: Some(folder.clone()),
                started_ms: Some(started),
                task_sha256: task.map(task_sha256),
                session_id: None,
            };
            assert_eq!(find(&yard.state, &session).as_deref(), found, "{case}");
        }
        let _ = std::fs::remove_dir_all(&yard.dir);
    }

    #[test]
    fn a_conversation_that_cannot_be_resumed_is_refused_with_the_reason() {
        let yard = Yard::new("check");
        yard.line(CARROT, Some("Mend the clock"), 100);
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
        let _ = std::fs::remove_dir_all(&yard.dir);
    }
}
