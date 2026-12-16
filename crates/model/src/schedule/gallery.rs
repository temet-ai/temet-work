//! The schedules temet-work ships, as blocks for a project's flow file.

use super::{Definitions, Schedule};

/// A schedule a person can add or copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: &'static str,
    pub about: &'static str,
    /// Its `[[schedule]]` table as a project's flow file takes it.
    pub block: &'static str,
}

/// The shipped schedules, in the order `gallery` lists them.
pub const ENTRIES: [Entry; 6] = [
    Entry {
        name: "morning-cleanup",
        about: "removes the worktrees, branches and terminals of finished issues",
        block: r#"# Removes what finished issues left behind, before the working day starts.
[[schedule]]
name = "morning-cleanup"
every = "weekday"
at = "05:00-07:00"
skill = "temet-work:morning-cleanup"
plugins = ["temet-work@temet-ai"]
allow = ["tidy"]
checkout = "folder"
"#,
    },
    Entry {
        name: "morning-report",
        about: "reports what merged, what failed and what waits on you",
        block: r#"# Reports what happened since the last report, as the working day starts.
[[schedule]]
name = "morning-report"
every = "weekday"
at = "07:00-09:00"
skill = "temet-work:morning-report"
plugins = ["temet-work@temet-ai"]
brief = "Report on {repo} for {date}. What changed since the last report is in $TEMET_WORK_CHANGES."
"#,
    },
    Entry {
        name: "docs-check",
        about: "opens one issue for documents that name what the code no longer has",
        block: r#"# Looks each Monday for documents that name what the code no longer has.
[[schedule]]
name = "docs-check"
every = "mon"
at = "06:00-09:00"
skill = "temet-work:docs-check"
plugins = ["temet-work@temet-ai"]
allow = ["file"]
brief = "Check the documents of {repo}. What changed since the last check is in $TEMET_WORK_CHANGES."
"#,
    },
    Entry {
        name: "triage",
        about: "gives a new issue its labels and milestone",
        block: r#"# Gives a new issue its labels and milestone as it opens.
[[schedule]]
name = "triage"
on = "opened"
skill = "temet-work:triage"
plugins = ["temet-work@temet-ai"]
allow = ["labels", "milestone"]
brief = "Triage issue {event.number} of {repo}."
"#,
    },
    Entry {
        name: "release-notes",
        about: "drafts a release when a release branch merges",
        block: r#"# Drafts a release when a release branch merges, named from the branch.
[[schedule]]
name = "release-notes"
on = "merged"
branch = 're:^release/(?P<version>.+)$'
skill = "temet-work:release-notes"
plugins = ["temet-work@temet-ai"]
brief = "Draft release {match.version} of {repo}, merged by pull request {event.number}."
report_to = "event"
"#,
    },
    Entry {
        name: "disk-sweep",
        about: "removes build output nobody changed for a week after a disk ran low",
        block: r#"# Removes build output nobody changed for a week, after a disk ran low.
[[schedule]]
name = "disk-sweep"
on = "low_disk"
skill = "temet-work:disk-sweep"
plugins = ["temet-work@temet-ai"]
brief = "The disk of {event.machine} ran low."
checkout = "folder"
"#,
    },
];

/// The shipped schedule of a name.
pub fn find(name: &str) -> Result<&'static Entry, String> {
    ENTRIES.iter().find(|e| e.name == name).ok_or_else(|| {
        let names: Vec<_> = ENTRIES.iter().map(|e| e.name).collect();
        format!(
            "the gallery has no entry {name}, it has {}",
            names.join(", ")
        )
    })
}

/// The one schedule in `block`, which must be a project `[[schedule]]` table named `name`.
pub fn definition(name: &str, block: &str) -> Result<Schedule, String> {
    let table: toml::Table = block
        .parse()
        .map_err(|e: toml::de::Error| format!("the schedule is not TOML: {}", e.message()))?;
    if let Some(key) = table.keys().find(|key| *key != "schedule") {
        return Err(format!("the schedule has {key} outside its [[schedule]]"));
    }
    let book = super::project(&table);
    if let Some(why) = book.problems.first() {
        return Err(why.clone());
    }
    let mut entries: Definitions = book.entries;
    match (entries.remove(name), entries.is_empty()) {
        (Some(schedule), true) => Ok(schedule),
        _ => Err(format!("give one [[schedule]] named {name}")),
    }
}

/// `block` as the machine file takes it, with its project after its header.
pub fn personal_block(project: &str, block: &str) -> String {
    let mut out = String::new();
    for line in block.trim().lines() {
        out.push_str(line);
        out.push('\n');
        if line.trim_start().starts_with("[[schedule]]") {
            out.push_str(&format!("project = {}\n", crate::files::quote(project)));
        }
    }
    out
}

/// The list `schedule PROJECT gallery` prints.
pub fn list() -> String {
    let mut out = String::new();
    for e in &ENTRIES {
        let starts =
            definition(e.name, e.block).map_or_else(|why| why, |schedule| schedule.timing.words());
        out.push_str(&format!("{}: {}; {}\n", e.name, starts, e.about));
    }
    out
}
