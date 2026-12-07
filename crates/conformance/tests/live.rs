//! Each family's contract against the real services: GitHub as tracker and as
//! code host, Jira, GitLab and herdr-core. tmux's live run is beside its
//! recorded one in `tests/runner.rs`. They reach the network or start real
//! terminals, so they run only with the `live` feature and the sandbox off:
//!
//! ```sh
//! TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only
//! ```
//!
//! Add `-E 'test(herdr)'` (or `github`, `jira`, `gitlab`, `tmux`) for one
//! service. What each needs:
//!
//! - GitHub reads the public repository temet-ai/radar through its REST API,
//!   with `GITHUB_TOKEN` if set. It never writes.
//! - Jira reads the project `JIRA_CONTRACT_PROJECT` names, signed in with
//!   `JIRA_URL`, `JIRA_USER` and `JIRA_TOKEN`. It never writes.
//! - GitLab reads a public merge request through `glab`, which must be signed
//!   in, and the issues and milestones of the project `GITLAB_CONTRACT_PROJECT`
//!   names by its full path, which needs open issues and an active milestone.
//!   It never writes.
//! - herdr starts terminals labelled `owner=temet-work` on the local
//!   herdr-core and removes them again; `TEMET_WORK_CONTRACT_MACHINE` names a
//!   machine added to the core (`hc machine add`) to start one there too.

#![cfg(feature = "live")]

use std::path::PathBuf;
use std::time::Duration;

use temet_work_conformance::{codehost, runner, tracker};

/// A tracker project to read and nothing to write.
struct ReadsProject(String);

impl tracker::Harness for ReadsProject {
    fn project(&self) -> String {
        self.0.clone()
    }
    fn writable_issue(&self) -> Option<String> {
        None
    }
}

/// A merged pull request to read, by repository, number and the commit its
/// merge made, and nothing to merge.
struct ReadsPull(&'static str, &'static str, &'static str);

impl codehost::Harness for ReadsPull {
    fn repo(&self) -> String {
        self.0.into()
    }
    fn pull(&self) -> String {
        self.1.into()
    }
    fn mergeable(&self) -> Option<String> {
        None
    }
    fn merge_commit(&self) -> Option<String> {
        Some(self.2.into())
    }
}

#[test]
#[ignore = "reaches GitHub: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn github_passes_the_tracker_contract() {
    let gh = github::tracker::GitHub::default();
    assert_eq!(
        tracker::check(&gh, &ReadsProject("temet-ai/radar".into())),
        Ok(())
    );
}

#[test]
#[ignore = "reaches GitHub: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn github_passes_the_code_host_contract() {
    let gh = github::codehost::GitHub::default();
    assert_eq!(
        codehost::check(
            &gh,
            &ReadsPull(
                "temet-ai/radar",
                "46",
                "eb7f7a2ed029b4426d58361d4b10e4d3fff86aca"
            )
        ),
        Ok(())
    );
}

#[test]
#[ignore = "reaches Jira: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn jira_passes_the_tracker_contract() {
    let project =
        std::env::var("JIRA_CONTRACT_PROJECT").expect("JIRA_CONTRACT_PROJECT names a project key");
    let mut jira = jira::tracker::Jira::default();
    assert_eq!(
        tracker::check_blocking(&mut jira, &ReadsProject(project)),
        Ok(())
    );
}

#[test]
#[ignore = "reaches GitLab: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn gitlab_passes_the_code_host_contract() {
    // A public project, a merged merge request in it (its iid) and its merge
    // commit.
    let mut glab = gitlab::codehost::GitLab::default();
    assert_eq!(
        codehost::check_blocking(
            &mut glab,
            &ReadsPull(
                "gitlab-org/cli",
                "4594",
                "0d6a9ce0442286ba563cfc6571681e766cd609a6"
            )
        ),
        Ok(())
    );
}

#[test]
#[ignore = "reaches GitLab: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn gitlab_passes_the_tracker_contract() {
    let project = std::env::var("GITLAB_CONTRACT_PROJECT")
        .expect("GITLAB_CONTRACT_PROJECT names a project by its full path");
    let mut glab = gitlab::tracker::GitLab::default();
    assert_eq!(
        tracker::check_blocking(&mut glab, &ReadsProject(project)),
        Ok(())
    );
}

/// Drives the runner contract against herdr-core.
struct OnHerdr;

impl runner::Harness for OnHerdr {
    fn folder(&self) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn echo_program(&self) -> Vec<String> {
        vec!["cat".into()]
    }

    fn prompt_program(&self) -> Option<Vec<String>> {
        // A prompt needs an agent that reports `blocked`; a plain program
        // reports no status. The fake covers this step.
        None
    }

    fn machine(&self) -> Option<String> {
        // A machine added to this core (`hc machine add`); the run on another
        // machine happens only when the variable names one.
        std::env::var("TEMET_WORK_CONTRACT_MACHINE")
            .ok()
            .filter(|m| !m.is_empty())
    }

    fn reached(&self, machine: &str, terminal: &::runner::TerminalId) -> bool {
        terminal.0.starts_with(&format!("{machine}/"))
    }

    fn settle(&mut self, _runner: &dyn ::runner::Runner) {
        std::thread::sleep(Duration::from_millis(1500));
    }
}

#[test]
#[ignore = "reaches herdr-core: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn herdr_passes_the_runner_contract() {
    let herdr = herdr::runner::Herdr::default();
    assert_eq!(runner::check(&herdr, &mut OnHerdr), Ok(()));
}
