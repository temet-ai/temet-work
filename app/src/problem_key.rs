//! Plumbing: what the key of a problem is about, read from the exact forms in which the daemon
//! writes its keys, and whether its text still says the same. A key in no known form is the
//! machine's, whatever ids its words look like.

use std::collections::BTreeMap;

use temet_work_view::{disk, health};

/// What a problem's key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject<'a> {
    /// An issue, as `project#key`.
    Issue(&'a str),
    /// A project or an area, by its id.
    Project(&'a str),
    Agent(&'a str),
    /// A pull request of the repository `repo` at the code host `host`.
    Pull {
        host: &'a str,
        repo: &'a str,
    },
    /// One thing whose project the key does not say, such as a worktree or a group.
    Other,
    /// The daemon, a machine or an account, or a key in no known form.
    Machine,
}

/// The forms, the first that fits deciding. `{issue}`, `{project}`, `{agent}`, `{host}`,
/// `{pull}` and `{word}` each stand for one word and `{any}` for any text; a form that names
/// none of the first five is of [`Subject::Other`].
const FORMS: &[&str] = &[
    "summary {issue}",
    "change for {issue}",
    "steps of {issue}",
    "finding of {issue}",
    "run stage {word} of {issue}",
    "gave up: {issue}: {any}",
    "errored: {agent}",
    "blocked: {agent}",
    "launch {issue} {any}",
    "launch {any}",
    "session {issue} .temet/flow.toml stage {any}",
    "session {project} .temet/flow.toml stage {any}",
    "{project}'s .temet-work/config.toml at {any}",
    "{project}'s .temet/flow.toml at {any}",
    "schedules of {project}, {any}",
    "schedules of {project}'s .temet/flow.toml at {any}",
    "after merge of {project}",
    "after merge of {project} ({word})",
    "client: {project} {any}",
    "health: work {issue} {any}",
    "health: work {project} {any}",
    "health: change requests {any} of {project}",
    "health: refused requests {any} of {project}",
    "health: record writes {any} of {project}",
    "health: unchanged record writes {any} of {project}",
    "health: lease takes {any} of {project}",
    "health: lease lapsed {any} of {project}",
    "unheld pull {host} {pull}",
    "unheld worktree {any}",
    "analyst of {any} not started",
    "summarize {issue}",
    "run schedule {word} for {project}",
    "start a {word} on {issue}",
    "start an investigator for {any}",
    "start an analyst for {any}",
    "replay offering {any}",
    "check offering {any}",
    "send offering {any}",
    "delete offering {any}",
    "file \"{any}\" in {project}",
    "retitle {issue} in its tracker",
    "compare plan {word} of {issue}",
    "publish the plan of {issue}",
    "link {issue} as blocked by {word} in its tracker",
    "ask {word} for a verdict on {issue} in round {word}",
    "keep prompt for {agent}",
    "send the fixes for {issue} to its author",
    "start review round {word} of {issue}",
    "run command step {word} of {issue}",
    "run the bug test of {issue}",
    "read what {word} left on the pull requests of {issue}",
    "merge {issue}",
    "prepare {issue} for review in {any}",
    "check {issue} before merging in {any}",
    "tidy {project}",
    "preview tidy {project}",
    "run after merge of {project}",
    "reopen {issue} in its tracker",
    "close {issue} in its tracker",
    "close {issue} with its finding",
    "read {issue} from its tracker",
    "release folder {any}",
    "discuss {issue} at {any}",
    "run {agent}",
    "resume {agent}",
    "stop {agent}",
    "send {word} its brief for {issue}",
    "send {word} message {word} of {issue}",
    "read branches of {issue} in {word}",
    "prepare {any} for {issue}",
    "switch {any} back to its default branch",
    "remove the worktree {any}",
    "list the merged issues of {project}",
    "read case {word} of {project}",
    "read the text of case {word} of {project}",
    "run the tests of case {word} of {project}",
    "keep case {word} of {project}",
    "read the files {issue}'s reviewer opened",
    "read workflow agents for {issue}",
    "check {issue} is ready",
];

/// What the problem listed under `key` is about.
pub fn subject(key: &str) -> Subject<'_> {
    form(key).map_or(Subject::Machine, |(_, named)| named)
}

/// The form `key` is in and the subject it names, for a key in a known form.
fn form(key: &str) -> Option<(&'static str, Subject<'_>)> {
    FORMS.iter().find_map(|form| {
        let mut named = Subject::Other;
        fit(form, key, &mut named).then_some((*form, named))
    })
}

/// What problems that are one fault over and over share: what they are about, in words, and the
/// reason without the one each names. None for a problem of its own.
pub fn fault(key: &str, text: &str) -> Option<(String, String)> {
    let (form, subject) = form(key)?;
    let (Subject::Issue(id) | Subject::Project(id) | Subject::Agent(id)) = subject else {
        return None;
    };
    let about = match form {
        "summary {issue}" => "issue summaries".to_string(),
        _ => form
            .split(' ')
            .map(|word| if word.contains('{') { "\u{2026}" } else { word })
            .collect::<Vec<_>>()
            .join(" "),
    };
    let reason = text.replace(id, "");
    Some((about, reason.trim().to_string()))
}

/// Why the command of an issue's stage failed, and whether the daemon tries it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageFailure {
    pub stage: String,
    pub why: String,
    pub again: bool,
}

impl StageFailure {
    /// What the end of the stage's row says.
    pub fn word(&self) -> &'static str {
        match self.again {
            true => "failed, will be tried again",
            false => "failed",
        }
    }

    /// The failure as a sentence, for a row of the issue itself.
    pub fn sentence(&self) -> String {
        let again = if self.again {
            " and will be tried again"
        } else {
            ""
        };
        format!("{} failed{again}: {}", self.stage, self.why)
    }
}

/// How the command of `stage`, the one the issue `id` is in, failed, from what the daemon lists in
/// `problems`: one it could not run is tried again, and one that ran and failed is not.
pub fn stage_failure(
    problems: &BTreeMap<String, String>,
    id: &str,
    stage: &str,
) -> Option<StageFailure> {
    let of = |why: String, again| StageFailure {
        stage: stage.to_string(),
        why,
        again,
    };
    if let Some(text) = problems.get(&format!("run stage {stage} of {id}")) {
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let exit = lines.find_map(|l| l.strip_prefix("Exit: "));
        let why = [
            exit.map(|n| format!("exit {n}")),
            lines.next_back().map(Into::into),
        ];
        return Some(of(
            why.into_iter().flatten().collect::<Vec<_>>().join(", "),
            false,
        ));
    }
    const STEP: &str = "run command step ";
    let (begins, ends) = (format!("cannot run {stage} of {id}: "), format!(" of {id}"));
    problems
        .range(STEP.to_string()..)
        .take_while(|(key, _)| key.starts_with(STEP))
        .filter(|(key, _)| key.ends_with(&ends))
        .find_map(|(_, text)| text.strip_prefix(&begins))
        .map(|why| of(why.strip_prefix("failed ").unwrap_or(why).to_string(), true))
}

/// Where the problem `key` goes in the list: what can stop work on a machine or an account first,
/// a failed summary, which stops nothing, last.
pub fn rank(key: &str) -> u8 {
    match form(key) {
        None => 0,
        Some(("summary {issue}", _)) => 2,
        Some(_) => 1,
    }
}

/// Whether the problem `key` still says `now` what it `was`. The text of a disk or a health reading
/// is the same with other numbers, with other issues waiting, or with how long ago it was read; any
/// other text only as it is.
pub fn same_report(key: &str, was: &str, now: &str) -> bool {
    let reading = disk::of_disk(key) || key.starts_with(health::KEY);
    was == now || (reading && worded(was) == worded(now))
}

/// The words of a reading: its text without its age or the issues it says wait, each number in it
/// as `0`.
fn worded(text: &str) -> String {
    let said = text.strip_suffix(')').unwrap_or(text);
    let said = said
        .strip_suffix(" minutes ago")
        .map(|said| said.trim_end_matches(|c: char| c.is_ascii_digit()))
        .and_then(|said| {
            said.strip_suffix(", read ")
                .or_else(|| said.strip_suffix(" (last read "))
        })
        .unwrap_or(text);
    let said = said.split(disk::WAITING).next().unwrap_or(said);
    let mut out = String::new();
    for c in said.chars() {
        match c {
            '0'..='9' if out.ends_with('0') => {}
            '0'..='9' => out.push('0'),
            c => out.push(c),
        }
    }
    out
}

/// The id of the project or area of the issue `id`, as `project#key`.
pub fn project_of(id: &str) -> Option<&str> {
    let (project, key) = id.split_once('#')?;
    (!project.is_empty() && !key.is_empty()).then_some(project)
}

/// Whether the whole of `key` is written as `form`, keeping what it names in `named`.
fn fit<'a>(form: &str, key: &'a str, named: &mut Subject<'a>) -> bool {
    let Some((before, after)) = form.split_once('{') else {
        return form == key;
    };
    let (Some(key), Some((hole, form))) = (key.strip_prefix(before), after.split_once('}')) else {
        return false;
    };
    let next = form.split('{').next().unwrap_or_default();
    let end = match (next, hole) {
        ("", _) => Some(key.len()),
        (_, "any") => key.rfind(next),
        _ => key.find(next),
    };
    let Some((value, rest)) = end.map(|end| key.split_at(end)) else {
        return false;
    };
    if value.is_empty() || (hole != "any" && value.contains(char::is_whitespace)) {
        return false;
    }
    match hole {
        "issue" if project_of(value).is_some() => *named = Subject::Issue(value),
        "project" if !value.contains('#') => *named = Subject::Project(value),
        "agent" => *named = Subject::Agent(value),
        "host" => {
            *named = Subject::Pull {
                host: value,
                repo: "",
            }
        }
        "pull" => match (*named, project_of(value)) {
            (Subject::Pull { host, .. }, Some(repo)) => *named = Subject::Pull { host, repo },
            _ => return false,
        },
        "word" | "any" => {}
        _ => return false,
    }
    fit(form, rest, named)
}
