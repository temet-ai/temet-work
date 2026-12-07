//! The code-host contract against every code host in this repository: the
//! fake, with the code hosts it must reject, GitHub on its fake REST API, and
//! GitLab on recorded `glab` output.

use ::codehost::{CheckRun, Checks, FakeCodeHost, Pull, PullOfCommit, PullState, RunState};
use github::fixture::Pulls;
use gitlab::codehost::GitLab;
use gitlab::fixture::{REPO, Recorded};
use temet_work_conformance::codehost::{Harness, NO_COMMIT, check, check_blocking};

/// A repository, a pull request to read, one the contract may merge, and the
/// commit the first one's merge made.
struct On {
    repo: &'static str,
    pull: &'static str,
    mergeable: Option<&'static str>,
    merge_commit: Option<&'static str>,
}

impl Harness for On {
    fn repo(&self) -> String {
        self.repo.into()
    }
    fn pull(&self) -> String {
        self.pull.into()
    }
    fn mergeable(&self) -> Option<String> {
        self.mergeable.map(String::from)
    }
    fn merge_commit(&self) -> Option<String> {
        self.merge_commit.map(String::from)
    }
}

const WRITABLE: On = On {
    repo: "city/ankh",
    pull: "58",
    mergeable: Some("57"),
    merge_commit: None,
};

fn pull(number: &str, checks: Checks) -> Pull {
    Pull {
        number: number.into(),
        state: PullState::Open,
        checks: Some(checks),
        conflicting: false,
        draft: false,
        // None, so that only a test about branches sees them reported.
        branch: String::new(),
        head: String::new(),
        runs: None,
    }
}

fn fake() -> FakeCodeHost {
    FakeCodeHost {
        pulls: vec![
            ("city/ankh".into(), pull("57", Checks::Passed)),
            ("city/ankh".into(), pull("58", Checks::Pending)),
            (
                "city/ankh".into(),
                pull(
                    "59",
                    Checks::Failed {
                        failing: vec!["rust".into()],
                    },
                ),
            ),
        ],
        ..Default::default()
    }
}

#[test]
fn the_fake_passes_the_code_host_contract_and_a_lacking_one_fails_it() {
    let mut host = fake();
    for (_, p) in &mut host.pulls {
        p.branch = format!("ankh-{}", p.number);
    }
    host.clones
        .insert("city/ankh".into(), "/srv/git/city/ankh.git".into());
    host.runs.push((
        "city/ankh".into(),
        "58".into(),
        vec![
            CheckRun {
                name: "rust".into(),
                state: RunState::Failed,
                log: Some("test clock::strikes_thirteen ... FAILED".into()),
                summary: String::new(),
                address: None,
            },
            CheckRun {
                name: "docs".into(),
                state: RunState::Passed,
                log: None,
                summary: String::new(),
                address: None,
            },
        ],
    ));
    assert_eq!(check_blocking(&mut host, &WRITABLE), Ok(()));
    // A code host that reports no branch fails it.
    assert_eq!(
        check_blocking(&mut fake(), &WRITABLE),
        Err("a pull request reports its branch".into())
    );
    // So does one with no clone address, and one whose failing check says
    // nothing of why.
    let mut no_clone = fake();
    for (_, p) in &mut no_clone.pulls {
        p.branch = format!("ankh-{}", p.number);
    }
    assert_eq!(
        check_blocking(&mut no_clone, &WRITABLE),
        Err("the repository has a clone address that holds its name".into())
    );
    // A merge commit that gives another pull request's number fails it, and
    // so does a commit no pull request made that gives one. Pull request 57
    // merged above, so nothing merges again.
    let merged = On {
        mergeable: None,
        merge_commit: Some("c0ffee"),
        ..WRITABLE
    };
    let made_by = |number: &str| {
        Ok(Some(PullOfCommit {
            number: number.into(),
            text: "Closes #12".into(),
        }))
    };
    host.commit_pulls
        .lock()
        .expect("commit pulls")
        .insert("c0ffee".into(), made_by("58"));
    assert_eq!(check_blocking(&mut host, &merged), Ok(()));
    host.commit_pulls
        .lock()
        .expect("commit pulls")
        .insert("c0ffee".into(), made_by("57"));
    assert_eq!(
        check_blocking(&mut host, &merged),
        Err("a merged pull request's merge commit gives its number".into())
    );
    host.commit_pulls
        .lock()
        .expect("commit pulls")
        .insert(NO_COMMIT.into(), made_by("57"));
    assert_eq!(
        check_blocking(&mut host, &WRITABLE),
        Err("a commit no pull request made gives none".into())
    );
    host.commit_pulls.lock().expect("commit pulls").clear();
    host.runs[0].2[0].log = None;
    assert_eq!(
        check_blocking(&mut host, &WRITABLE),
        Err("a failing check gives its log, or else its summary or web address".into())
    );
}

#[test]
fn github_passes_the_code_host_contract_on_recorded_answers() {
    let gh: github::codehost::GitHub = Pulls::new().github();
    let radar = On {
        repo: "temet-ai/radar",
        pull: "46",
        mergeable: None,
        merge_commit: Some("eb7f7a2ed029b4426d58361d4b10e4d3fff86aca"),
    };
    assert_eq!(check(&gh, &radar), Ok(()));
}

#[test]
fn gitlab_passes_the_code_host_contract_on_recorded_output() {
    let mut host = GitLab::with(Box::new(Recorded));
    let project = On {
        repo: REPO,
        pull: "7",
        mergeable: None,
        merge_commit: Some("4b1d0c7e"),
    };
    assert_eq!(check_blocking(&mut host, &project), Ok(()));
}

/// A request as it arrives, answered by the fake, as it leaves.
#[test]
fn a_codehost_request_in_json_is_answered_by_the_fake_in_json() {
    use ::codehost::wire::{Request, answer};
    let request: Request =
        serde_json::from_str(r#"{"method": "pull_ref", "params": {"number": "57"}}"#)
            .expect("a request");
    let reply = temet_work_core::work::block_on(answer(
        &::codehost::Blocked::new(FakeCodeHost::default()),
        request,
    ))
    .expect("an answer");
    assert_eq!(
        serde_json::to_value(reply).expect("a reply"),
        serde_json::json!({"method": "pull_ref", "result": "refs/pull/57/head"})
    );
}
