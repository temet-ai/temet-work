//! The code-host contract against every code host in this repository: the
//! fake, with the code hosts it must reject, GitHub on its fake REST API, and
//! GitLab on recorded `glab` output.

use ::codehost::{
    CheckRun, Checks, Closer, FakeCodeHost, MergedPull, Pull, PullOfCommit, PullState, RunState,
};
use ::codehost::{ObservedRun, feed};
use github::fixture::{Pulls, WATCH, WATCH_CLOSERS, WATCH_UNMERGED};
use gitlab::codehost::GitLab;
use gitlab::fixture::{REPO, Recorded};
use temet_work_conformance::codehost::{
    Closed, Harness, Linked, LinkedCheck, NO_COMMIT, check, check_blocking,
};
use temet_work_core::work::block_on;

/// A repository, a pull request to read, one the contract may merge, and the
/// commit the first one's merge made.
fn outcome(branch: &str, head: &str, run: &str, name: &str, passed: bool) -> ObservedRun {
    ObservedRun {
        check: feed::Check {
            branch: branch.into(),
            head: head.into(),
            run: run.into(),
            name: name.into(),
        },
        passed: Some(passed),
    }
}

struct On {
    branches: fn() -> LinkedCheck,
    expected: fn() -> Vec<ObservedRun>,
    repo: &'static str,
    pull: &'static str,
    mergeable: Option<&'static str>,
    merge_commit: Option<&'static str>,
}

fn lamps() -> LinkedCheck {
    LinkedCheck::Expect(Linked {
        repo: WATCH.into(),
        issue: "12".into(),
        pulls: vec!["vimes/fix-lamps".into()],
        linked: vec!["vimes/linked-lamps".into()],
    })
}

impl Harness for On {
    fn linked(&self) -> LinkedCheck {
        (self.branches)()
    }
    fn expected_checks(&self) -> Option<Vec<ObservedRun>> {
        Some((self.expected)())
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
    branches: || LinkedCheck::NotOffered,
    expected: Vec::new,
    repo: "city/ankh",
    pull: "58",
    mergeable: Some("57"),
    merge_commit: None,
};

fn pull(number: &str, checks: Checks) -> Pull {
    Pull {
        title: None,
        base: None,
        number: number.into(),
        state: PullState::Open,
        checks: Some(checks),
        conflicting: false,
        draft: false,
        from_fork: false,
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
    assert_eq!(
        temet_work_conformance::check_changes(
            ::codehost::BlockingCodeHost::changes(&host),
            feed::Offers {
                reads: feed::CODE,
                channel: feed::CODE
            }
        ),
        Ok(())
    );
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
    host.pulls[1].1.head = "b".repeat(40);
    let key = ("city/ankh".to_string(), "58".to_string());
    let ids = host.run_ids.entry(key.clone()).or_default();
    ids.extend(["vimes-81".to_string(), "vimes-82".to_string()]);
    let observed = On {
        expected: || {
            vec![
                outcome("ankh-58", &"b".repeat(40), "vimes-81", "rust", false),
                outcome("ankh-58", &"b".repeat(40), "vimes-82", "docs", true),
            ]
        },
        ..WRITABLE
    };
    assert_eq!(check_blocking(&mut host, &observed), Ok(()));
    host.linked.lock().unwrap().insert(
        (WATCH.into(), "12".into()),
        Ok(::codehost::IssueBranches {
            pulls: vec!["vimes/fix-lamps".into()],
            linked: vec!["vimes/linked-lamps".into()],
        }),
    );
    host.run_ids.get_mut(&key).unwrap().pop();
    assert_eq!(
        check_blocking(&mut host, &observed),
        Err("a pull read missed expected run vimes-82".into())
    );
    host.run_ids.get_mut(&key).unwrap().push("vimes-82".into());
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
        branches: lamps,
        mergeable: None,
        merge_commit: Some("c0ffee"),
        ..observed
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
        check_blocking(&mut host, &observed),
        Err("a commit no pull request made gives none".into())
    );
    host.commit_pulls.lock().expect("commit pulls").clear();
    host.runs[0].2[0].log = None;
    assert_eq!(
        check_blocking(&mut host, &observed),
        Err("a failing check gives its log, or else its summary or web address".into())
    );
}

/// A harness that also names closed issues to list.
struct WithClosed(On, Closed);

impl Harness for WithClosed {
    fn linked(&self) -> LinkedCheck {
        self.0.linked()
    }
    fn expected_checks(&self) -> Option<Vec<ObservedRun>> {
        self.0.expected_checks()
    }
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
    assert_eq!(
        temet_work_conformance::check_changes(
            ::codehost::CodeHost::changes(&gh),
            feed::Offers {
                reads: feed::CODE,
                channel: feed::CODE
            }
        ),
        Ok(())
    );
    let radar = On {
        branches: lamps,
        expected: || {
            [
                ("119754241871", "secrets"),
                ("119754241863", "docs"),
                ("119754241848", "ink"),
                ("119754241644", "sidecar"),
                ("119754241492", "rust"),
            ]
            .into_iter()
            .map(|(id, name)| {
                outcome(
                    "docs/installation-and-guide-audit",
                    "52a2b12dd7f459d74062dfec6011b22a1f4515e9",
                    id,
                    name,
                    true,
                )
            })
            .collect()
        },
        repo: "temet-ai/radar",
        pull: "46",
        mergeable: None,
        merge_commit: Some("eb7f7a2ed029b4426d58361d4b10e4d3fff86aca"),
    };
    assert_eq!(check(&gh, &radar), Ok(()));
    let with_closed = WithClosed(radar, closed(WATCH, &WATCH_CLOSERS, WATCH_UNMERGED));
    assert_eq!(check(&gh, &with_closed), Ok(()));
    use ::codehost::CodeHost;
    let both =
        temet_work_core::work::block_on(gh.pull_observed("temet-ai/ask-kit", "20", true)).unwrap();
    let branch = "fix/imagegen-gallery-release";
    let head = "33329a7eac055c08d2cb90abeb2a9cac80c85587";
    let name = "test (macos-latest, 22.x)";
    assert!(
        both.checks
            .contains(&outcome(branch, head, "137710480946", name, true))
    );
    assert!(
        both.checks
            .contains(&outcome(branch, head, "137710259021", name, false))
    );
    assert_eq!(both.checks.len(), 8);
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
    let mut host = GitLab::with(Box::new(Recorded));
    assert_eq!(
        temet_work_conformance::check_changes(
            ::codehost::BlockingCodeHost::changes(&host),
            feed::Offers {
                reads: feed::PULLS,
                channel: &[]
            }
        ),
        Ok(())
    );
    let project = On {
        branches: || LinkedCheck::NotOffered,
        expected: Vec::new,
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

#[test]
fn local_passes_the_code_host_contract_and_counts_the_merge_it_refuses() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("local-codehost");
    let folder = local::fixture::made(&root);
    let mut host = local::codehost::Local::new(folder.clone());
    assert_eq!(
        temet_work_conformance::check_changes(
            ::codehost::BlockingCodeHost::changes(&host),
            feed::Offers {
                reads: &[],
                channel: &[]
            }
        ),
        Ok(())
    );
    let reads = On {
        branches: || LinkedCheck::NotOffered,
        expected: Vec::new,
        repo: local::fixture::PROJECT,
        pull: local::fixture::PULL,
        mergeable: None,
        merge_commit: None,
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

#[test]
fn tidy_delete_branch_runs_through_every_fixture() {
    use ::codehost::{
        Blocked, CodeHost,
        tidy::{Action, Delete, Lease, Ref},
    };
    use std::sync::{Arc, Mutex};
    let head = "a".repeat(40);
    let target = Delete {
        number: "12".into(),
        branch: "rota".into(),
        head: head.clone(),
        dry_run: false,
        retired: false,
        defer: false,
    };
    let mut fake = fake();
    fake.pulls.push((
        WATCH.into(),
        Pull {
            branch: "rota".into(),
            head: head.clone(),
            state: PullState::Merged,
            ..pull("12", Checks::Passed)
        },
    ));
    fake.tidy
        .refs
        .lock()
        .unwrap()
        .insert("rota".into(), head.clone());
    let removed = fake.tidy.removed.clone();
    let state = || {
        Arc::new(Mutex::new(Ref {
            tip: Some(head.clone()),
            attempts: 0,
        }))
    };
    let (gh, gl) = (state(), state());
    let rest = Pulls::new();
    rest.tidy("apply");
    let github = rest
        .github()
        .host("example.com")
        .with_lease(Lease::Fixture(gh.clone()));
    let gitlab = GitLab::with(Box::new(gitlab::fixture::Tidy("apply", Arc::default())))
        .host("example.com")
        .with_lease(Lease::Fixture(gl.clone()));
    let fake = Blocked::new(fake);
    let gitlab = Blocked::new(gitlab);
    for host in [&fake as &dyn CodeHost, &github, &gitlab] {
        for dry_run in [true, false] {
            let targets = [Delete {
                dry_run,
                ..target.clone()
            }];
            let result =
                temet_work_core::work::block_on(host.delete_branch(WATCH, &targets)).unwrap();
            assert_eq!(result[0].action, Action::Remove, "{}", host.id());
        }
    }
    assert_eq!(*removed.lock().unwrap(), ["rota"]);
    for state in [gh, gl] {
        assert_eq!(state.lock().unwrap().attempts, 1);
    }
}

#[test]
fn a_comment_on_a_pull_request_is_edited_in_place_by_each_code_host_that_offers_it() {
    use temet_work_conformance::codehost::check_comments;
    assert_eq!(
        check_comments(&::codehost::Blocked::new(fake()), "city/ankh", "58"),
        Ok(true)
    );

    let pulls = Pulls::new();
    let gh: github::codehost::GitHub = pulls.github();
    assert_eq!(check_comments(&gh, "temet-ai/radar", "46"), Ok(true));
    let writes: Vec<_> = pulls
        .seen()
        .into_iter()
        .filter(|s| s.method != "GET" && s.path != "/graphql" && s.status < 300)
        .map(|s| (s.method, s.path))
        .collect();
    let route = "/repos/temet-ai/radar/issues";
    assert_eq!(
        writes,
        [
            ("POST".into(), format!("{route}/46/comments")),
            ("PATCH".into(), format!("{route}/comments/5000000001")),
        ]
    );
    let marker = "<!-- temet-work:report project=watch schedule=bell -->";
    let on_issue = github::fixture::Issues::new();
    let refused = block_on(::codehost::CodeHost::post_comment(
        &github::codehost::GitHub::with(
            github::Api::new(on_issue.base(), Some("a-test-token")).expect("api"),
        ),
        "temet-ai/radar",
        "44",
        marker,
    ));
    assert!(
        matches!(refused, Err(::codehost::CodeHostError::NotFound(_))),
        "{refused:?}"
    );
    assert!(
        on_issue
            .state
            .lock()
            .expect("state")
            .comments
            .kept
            .is_empty()
    );
    {
        let mut comments = pulls.comments.lock().expect("comments");
        comments.kept.clear();
        comments.add("temet-ai/radar", "46", "nobby", marker);
        comments.add("temet-ai/radar", "47", github::fixture::ME, marker);
    }
    let found = |gh: &github::codehost::GitHub| {
        block_on(::codehost::CodeHost::find_comments(
            gh,
            "temet-ai/radar",
            "46",
            marker,
            None,
        ))
    };
    assert_eq!(found(&gh), Ok(vec![]), "another account's, and another's");
    let mut comments = pulls.comments.lock().expect("comments");
    for _ in 0..400 {
        comments.add("temet-ai/radar", "46", "nobby", "ring");
    }
    drop(comments);
    let before = pulls.seen().len();
    assert!(found(&gh).is_err(), "more than it reads");
    assert_eq!(pulls.seen().len() - before, 4);

    let notes = gitlab::fixture::Notes::on(vec![serde_json::json!({ "iid": 7 })]);
    let host = ::codehost::Blocked::new(GitLab::with(Box::new(notes.clone())));
    assert_eq!(check_comments(&host, REPO, "7"), Ok(true));
    let writes: Vec<_> = notes
        .seen()
        .into_iter()
        .filter(|a| a[1] == "-X" && !a[3].contains("999999999"))
        .map(|a| (a[2].clone(), a[3].clone(), a[4].clone()))
        .collect();
    let path = "projects/example-group%2Fexample-project/merge_requests/7/notes";
    assert_eq!(
        writes,
        [
            ("POST".into(), path.into(), "--raw-field".into()),
            ("PUT".into(), format!("{path}/9001"), "--raw-field".into()),
        ]
    );

    let local = ::codehost::Blocked::new(local::codehost::Local::default());
    assert_eq!(check_comments(&local, "ankh", "58"), Ok(false));
}

#[test]
fn schedules_rediscover_marked_artifacts() {
    use ::codehost::{BlockingCodeHost, CodeHost};
    use serde_json::json;
    let marker = "<!-- temet-work:made project=watch schedule=bell run=0193a1b2 -->";
    let at = "2026-12-14T10:00:00Z";
    let since: u64 = 1_797_200_000_000;
    let pulls = Pulls::new();
    pulls.reply(
        "/repos/temet-ai/radar/pulls?state=all&sort=created&direction=desc&per_page=100&page=1",
        github::fixture::Reply::Json(
            200,
            json!([
                {"number": 90, "state": "closed", "created_at": at, "body": marker},
                {"number": 7, "state": "open", "created_at": "2026-11-01T10:00:00Z", "body": marker},
            ]),
        ),
    );
    let found = block_on(pulls.github().recent_pulls("temet-ai/radar", since)).expect("pulls");
    let made = ::codehost::Item {
        key: "90".into(),
        created_ms: Some(1_797_242_400_000),
        body: marker.into(),
    };
    assert_eq!((&found.items, found.more), (&vec![made.clone()], false));
    assert_eq!(pulls.seen().len(), 1);

    let notes = gitlab::fixture::Notes::on(vec![
        json!({"iid": 90, "state": "merged", "created_at": at, "description": marker}),
    ]);
    let mut glab = GitLab::with(Box::new(notes.clone()));
    let found = glab.recent_pulls(REPO, since).expect("merge requests");
    assert_eq!((found.items, found.more), (vec![made], false));
    let seen = notes.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0][1].contains("/merge_requests?scope=all&state=all&created_after=2026-12-1"),
        "{seen:?}"
    );
}
