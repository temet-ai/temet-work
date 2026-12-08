//! GitHub Actions jobs as the code host and the mirror read them: the job an
//! address names, and the lines of its log its failed steps wrote.

use serde_json::Value;

/// The job number in the address of a GitHub Actions job,
/// `https://HOST/OWNER/REPO/actions/runs/RUN/job/JOB`; none for any other.
pub(crate) fn actions_job(link: &str) -> Option<&str> {
    let (_, tail) = link.split_once("/actions/runs/")?;
    let (run, job) = tail.split_once("/job/")?;
    let job = job.split(['/', '?', '#']).next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(run) && digits(job)).then_some(job)
}

/// The time at the start of a line of an Actions log, which GitHub writes as
/// `2026-11-23T13:01:27.1234567Z `.
pub(crate) fn line_time(line: &str) -> Option<jiff::Timestamp> {
    line.split_once(' ')?.0.parse().ok()
}

/// The lines of `log` that the failed steps of `job` wrote, a line with no time
/// going with the one before. The whole log when the job names no failed step with
/// its times.
pub(crate) fn failed_steps(job: &Value, log: &str) -> String {
    let time = |s: &Value, k: &str| -> Option<jiff::Timestamp> { s.get(k)?.as_str()?.parse().ok() };
    let windows: Vec<(jiff::Timestamp, jiff::Timestamp)> = job
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| s.get("conclusion").and_then(Value::as_str) == Some("failure"))
        .filter_map(|s| {
            let end = time(s, "completed_at")?
                .checked_add(jiff::SignedDuration::from_secs(1))
                .ok()?;
            Some((time(s, "started_at")?, end))
        })
        .collect();
    if windows.is_empty() {
        return log.to_string();
    }
    let mut out = String::new();
    let mut taking = false;
    for line in log.lines() {
        if let Some(at) = line_time(line) {
            taking = windows.iter().any(|(from, to)| at >= *from && at < *to);
        }
        if taking {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_job_that_names_no_failed_step_gives_its_whole_log() {
        let log = "2026-11-23T13:01:19.1Z one\n2026-11-23T13:01:20.1Z two\n";
        assert_eq!(failed_steps(&json!({ "steps": [] }), log), log);
        let steps = json!({ "steps": [
            { "number": 1, "conclusion": "success", "started_at": "2026-11-23T13:01:19Z", "completed_at": "2026-11-23T13:01:19Z" },
            { "number": 2, "conclusion": "failure", "started_at": "2026-11-23T13:01:20Z", "completed_at": "2026-11-23T13:01:20Z" },
        ]});
        assert_eq!(failed_steps(&steps, log), "2026-11-23T13:01:20.1Z two\n");
    }

    #[test]
    fn only_an_actions_job_address_names_a_job() {
        let job = "https://github.com/temet-ai/radar/actions/runs/39757830147/job/119754241492";
        assert_eq!(actions_job(job), Some("119754241492"));
        assert_eq!(actions_job(&format!("{job}?pr=46")), Some("119754241492"));
        for other in [
            "https://ci.example.com/builds/12",
            "https://github.com/temet-ai/radar/actions/runs/39757830147",
            "",
        ] {
            assert_eq!(actions_job(other), None, "{other}");
        }
    }
}
