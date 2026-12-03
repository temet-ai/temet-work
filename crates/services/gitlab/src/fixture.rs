//! Recorded `glab` output for tests: this crate's own, and the conformance
//! crate's run of the code-host contract against [`crate::codehost::GitLab`].
//! Behind the `fixture` feature, which no build of temet-work turns on.

use crate::codehost::Transport;

/// The project the recordings are of.
pub const REPO: &str = "example-group/example-project";

/// Replays `glab` output made up in the shape `glab api` prints, for
/// [`REPO`]: merge request 7, merged with a passing pipeline, and 8, open with
/// a failed job.
pub struct Recorded;

impl Transport for Recorded {
    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        let base = "projects/example-group%2Fexample-project";
        if args == ["api", &format!("{base}/merge_requests/7")] {
            return Ok(include_str!("../tests/fixtures/mr-7-merged.json").into());
        }
        if args == ["api", &format!("{base}/merge_requests/8")] {
            return Ok(include_str!("../tests/fixtures/mr-8-failed.json").into());
        }
        if args
            == [
                "api",
                &format!("{base}/pipelines/9002/jobs?scope[]=failed&per_page=100"),
            ]
        {
            return Ok(include_str!("../tests/fixtures/pipeline-9002-jobs.json").into());
        }
        if args == ["api", &format!("{base}/pipelines?sha=4b1d0c7e&ref=main")] {
            return Ok(include_str!("../tests/fixtures/main-pipelines.json").into());
        }
        if args == ["api", &format!("{base}/pipelines/9002/jobs?per_page=100")] {
            return Ok(include_str!("../tests/fixtures/pipeline-9002-all-jobs.json").into());
        }
        if args == ["api", &format!("{base}/pipelines/9001/jobs?per_page=100")] {
            return Ok(include_str!("../tests/fixtures/pipeline-9001-jobs.json").into());
        }
        if args == ["api", &format!("{base}/jobs/70002/trace")] {
            return Ok(include_str!("../tests/fixtures/job-70002-trace.txt").into());
        }
        // The trace of job 70003 is not recorded: reading it fails.
        Err("glab: 404 Not Found".into())
    }
}
