//! The code-host contract against every code host in this repository: the
//! fake, with the code hosts it must reject, GitHub on its fake REST API, and
//! GitLab on recorded `glab` output.

use ::codehost::FileText;
use ::codehost::{
    CheckRun, Checks, Closer, FakeCodeHost, MergedPull, Pull, PullOfCommit, PullState, RunState,
};
use github::fixture::{Pulls, WATCH, WATCH_CLOSERS, WATCH_UNMERGED};
use gitlab::codehost::GitLab;
use gitlab::fixture::{Proposing, REPO, Recorded};
use temet_work_conformance::codehost::{
    Closed, Harness, NO_COMMIT, Proposal, check, check_blocking,
};

/// A repository, a pull request to read, one the contract may merge, and the
/// commit the first one's merge made.
struct On {
    repo: &'static str,
    pull: &'static str,
    mergeable: Option<&'static str>,
    merge_commit: Option<&'static str>,
    proposes: Option<(&'static str, &'static str)>,
}

const BRANCH: &str = "temet-work/gate-7";

/// The text of `AGENTS.md` on the default branch of each repository the contract proposes
/// to.
const MAIN_AGENTS: &str = "Sam Vimes keeps the watch.\n";

impl Harness for On {
    fn proposal(&self) -> Option<Proposal> {
        self.proposes.map(|(repo, branch)| Proposal {
            repo: repo.into(),
            branch: branch.into(),
            files: vec![FileText {
                path: "AGENTS.md".into(),
                text: Some("Sam Vimes keeps the watch with Nobby.\n".into()),
                replaces: Some(::codehost::hash_of(MAIN_AGENTS)),
            }],
        })
    }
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
    proposes: Some(("city/ankh", BRANCH)),
};

fn pull(number: &str, checks: Checks) -> Pull {
    Pull {
        number: number.into(),
        state: PullState::Open,
        checks: Some(checks),
        conflicting: false,
        draft: false,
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
        held: std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::from([(
            "city/ankh".to_string(),
            std::collections::BTreeMap::from([("AGENTS.md".to_string(), MAIN_AGENTS.to_string())]),
        )]))),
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
    let held = std::mem::take(&mut *host.held.lock().expect("held"));
    assert_eq!(
        check_blocking(&mut host, &WRITABLE),
        Err(
            "a proposal over a file whose text is not the one it replaces is refused by its path"
                .into()
        )
    );
    *host.held.lock().expect("held") = held;
    assert_eq!(
        check_blocking(&mut fake(), &WRITABLE),
        Err("a pull request reports its branch".into())
    );
    let mut no_clone = fake();
    for (_, p) in &mut no_clone.pulls {
        p.branch = format!("ankh-{}", p.number);
    }
    assert_eq!(
        check_blocking(&mut no_clone, &WRITABLE),
        Err("the repository has a clone address that holds its name".into())
    );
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

/// A harness that also names closed issues to list.
struct WithClosed(On, Closed);

impl Harness for WithClosed {
    fn repo(&self) -> String {
        self.0.repo()
    }
    fn pull(&self) -> String {
        self.0.pull()
    }
    fn mergeable(&self) -> Option<String> {
        self.0.mergeable()
    }
    fn merge_commit(&self) -> Option<String> {
        self.0.merge_commit()
    }
    fn closed(&self) -> Option<Closed> {
        Some(self.1.clone())
    }
    fn proposal(&self) -> Option<Proposal> {
        self.0.proposal()
    }
}

fn closed(repo: &str, closers: &[(&str, &str)], unmerged: &str) -> Closed {
    Closed {
        repo: repo.into(),
        closers: closers
            .iter()
            .map(|(i, p)| ((*i).to_string(), (*p).to_string()))
            .collect(),
        unmerged: unmerged.into(),
    }
}

#[test]
fn github_passes_the_code_host_contract_on_recorded_answers() {
    let gh: github::codehost::GitHub = Pulls::new().github();
    let radar = On {
        repo: "temet-ai/radar",
        pull: "46",
        mergeable: None,
        merge_commit: Some("eb7f7a2ed029b4426d58361d4b10e4d3fff86aca"),
        proposes: Some((WATCH, BRANCH)),
    };
    assert_eq!(check(&gh, &radar), Ok(()));
    let with_closed = WithClosed(radar, closed(WATCH, &WATCH_CLOSERS, WATCH_UNMERGED));
    assert_eq!(check(&gh, &with_closed), Ok(()));
}

#[test]
fn a_code_host_that_misses_a_closer_or_lists_an_unmerged_one_fails_the_contract() {
    let mut host = fake();
    for (_, p) in &mut host.pulls {
        p.branch = format!("ankh-{}", p.number);
    }
    host.clones
        .insert("city/ankh".into(), "/srv/git/city/ankh.git".into());
    let closer = |pull: &str| Closer {
        issue: "12".into(),
        pull: pull.into(),
        merged_ms: 1_795_168_800_000,
    };
    host.closers
        .lock()
        .expect("closers")
        .insert("city/ankh".into(), Ok(vec![closer("57")]));
    host.merged_pulls.lock().expect("merged").insert(
        ("city/ankh".into(), "57".into()),
        Ok(MergedPull {
            head: "b".repeat(40),
            merge: "a".repeat(40),
            merged_ms: 1_795_168_800_000,
        }),
    );
    let harness = |closers: &[(&str, &str)]| {
        WithClosed(
            On {
                mergeable: None,
                ..WRITABLE
            },
            closed("city/ankh", closers, "59"),
        )
    };
    assert_eq!(check_blocking(&mut host, &harness(&[("12", "57")])), Ok(()));
    assert_eq!(
        check_blocking(&mut host, &harness(&[("12", "57"), ("21", "61")])),
        Err("each issue a merged pull request closed is listed with it, on every page".into())
    );
    host.closers
        .lock()
        .expect("closers")
        .insert("city/ankh".into(), Ok(vec![closer("57"), closer("59")]));
    assert_eq!(
        check_blocking(&mut host, &harness(&[("12", "57")])),
        Err("a pull request that never merged is not listed".into())
    );
}

#[test]
fn gitlab_passes_the_code_host_contract_on_recorded_output() {
    let mut host = GitLab::with(Box::new(Proposing::default()));
    let project = On {
        repo: REPO,
        pull: "7",
        mergeable: None,
        merge_commit: Some("4b1d0c7e"),
        proposes: Some((REPO, BRANCH)),
    };
    assert_eq!(check_blocking(&mut host, &project), Ok(()));
    let mut reads = GitLab::with(Box::new(Recorded));
    let lacking = On {
        proposes: None,
        ..project
    };
    assert_eq!(check_blocking(&mut reads, &lacking), Ok(()));
    assert!(
        check_blocking(&mut reads, &project).is_err_and(|e| e.starts_with("propose files:")),
        "a code host that cannot propose fails the contract that asks it to"
    );
}

#[test]
fn a_fake_whose_proposals_fail_fails_the_contract() {
    let mut host = fake();
    for (_, p) in &mut host.pulls {
        p.branch = format!("ankh-{}", p.number);
    }
    host.clones
        .insert("city/ankh".into(), "/srv/git/city/ankh.git".into());
    *host.writes_fail.lock().expect("writes") = Some(::codehost::CodeHostError::Other(
        "the Yard is closed".into(),
    ));
    assert_eq!(
        check_blocking(&mut host, &WRITABLE),
        Err("propose files: the Yard is closed".into())
    );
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

#[test]
fn local_passes_the_code_host_contract_and_counts_the_merge_it_refuses() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("local-codehost");
    let folder = local::fixture::made(&root);
    let mut host = local::codehost::Local::new(folder.clone());
    let reads = On {
        repo: local::fixture::PROJECT,
        pull: local::fixture::PULL,
        mergeable: None,
        merge_commit: None,
        proposes: None,
    };
    assert_eq!(check_blocking(&mut host, &reads), Ok(()));
    assert!(folder.refused(local::fixture::PROJECT).is_empty());
    let merges = On {
        mergeable: Some(local::fixture::PULL),
        ..reads
    };
    let refused = check_blocking(&mut host, &merges).expect_err("a merge is refused");
    assert!(refused.starts_with("merge:"), "{refused}");
    assert_eq!(folder.refused(local::fixture::PROJECT).len(), 1);
}
