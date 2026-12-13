//! A local folder made for tests: the project `watch` with two open issues, one in a
//! milestone, and one open pull request.

use std::path::{Path, PathBuf};

use crate::{Folder, Issue, PullRecord};

/// The project the fixture holds.
pub const PROJECT: &str = "watch";

/// The open pull request the fixture holds.
pub const PULL: &str = "7";

/// Makes the fixture under `root`, replacing what was there, and returns its folder.
pub fn made(root: &Path) -> Folder {
    let dir: PathBuf = root.join(PROJECT);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo.git")).expect("the fixture's folder");
    let issues = [
        Issue {
            key: "1".into(),
            title: "Sam Vimes's rota".into(),
            text: "Add the night watch to the rota.".into(),
            milestone: Some("Night".into()),
            closed: false,
        },
        Issue {
            key: "2".into(),
            title: "Lamps on Treacle Mine Road".into(),
            ..Issue::default()
        },
        Issue {
            key: "3".into(),
            title: "The old Watch House".into(),
            closed: true,
            ..Issue::default()
        },
    ];
    let pulls = [PullRecord {
        number: PULL.into(),
        branch: "night-watch".into(),
        head: "a".repeat(40),
        merged: false,
    }];
    let write = |name: &str, json: String| std::fs::write(dir.join(name), json).expect("written");
    write("issues.json", serde_json::to_string(&issues).expect("json"));
    write("pulls.json", serde_json::to_string(&pulls).expect("json"));
    Folder::at(root)
}

#[cfg(test)]
mod tests {
    use ::codehost::BlockingCodeHost;
    use ::tracker::BlockingTracker;

    use super::*;

    fn root(name: &str) -> PathBuf {
        let exe = std::env::current_exe().expect("the test binary");
        let deps = exe.parent().expect("the binary's folder");
        deps.join(format!("local-{}-{name}", std::process::id()))
    }

    #[test]
    fn tidy_is_not_offered_and_a_refused_merge_and_comment_are_counted() {
        let root = root("refused");
        let folder = made(&root);
        let mut host = crate::codehost::Local::new(folder.clone());
        let mut tracker = crate::tracker::Local::new(folder.clone());
        let branch = ::codehost::tidy::Delete {
            number: PULL.into(),
            branch: "rota".into(),
            head: "a".repeat(40),
            dry_run: false,
            retired: false,
            defer: false,
        };
        assert!(
            host.delete_branch(PROJECT, &[branch])
                .is_err_and(|e| ::codehost::is_not_offered(&e))
        );
        assert!(folder.refused(PROJECT).is_empty());
        assert!(host.merge(PROJECT, PULL, "squash", None).is_err());
        assert!(tracker.comment(PROJECT, "1", "Ook").is_err());
        let lines =
            std::fs::read_to_string(root.join(PROJECT).join("writes.jsonl")).expect("writes.jsonl");
        assert_eq!(lines.lines().count(), 2);
        let refused = folder.refused(PROJECT);
        assert_eq!(
            refused.iter().map(|r| r.write.as_str()).collect::<Vec<_>>(),
            ["merge", "comment"]
        );
        assert!(tracker.issues(PROJECT).is_ok_and(|i| i.len() == 2));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_name_that_climbs_out_is_no_project() {
        let root = root("climb");
        let folder = made(&root);
        assert!(folder.project("../watch").is_none());
        assert!(folder.project("").is_none());
        assert!(folder.project(PROJECT).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
