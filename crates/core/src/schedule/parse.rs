use super::{
    Action, Book, Definitions, Handover, Limit, Overlap, Personal, Schedule, Template, Timing, Work,
};
use crate::ids::ProjectId;
use std::collections::{BTreeMap, BTreeSet};
use toml::Table;

fn text<'a>(t: &'a Table, key: &str) -> Result<Option<&'a str>, String> {
    t.get(key)
        .map(|v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{key} needs nonempty text"))
        })
        .transpose()
}

fn enabled(t: &Table) -> Result<bool, String> {
    t.get("enabled").map_or(Ok(true), |v| {
        v.as_bool()
            .ok_or_else(|| "enabled needs true or false".into())
    })
}

pub(super) fn duration(t: &Table, key: &str) -> Result<u64, String> {
    let Some(value) = text(t, key)? else {
        return Ok(0);
    };
    let bad = || format!("{key} needs a positive duration such as 30s, 5m or 1h30m");
    let mut rest = value;
    let mut ms = 0_u64;
    while !rest.is_empty() {
        let n = rest.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?;
        let scale = match rest.as_bytes()[n] {
            b's' => 1000,
            b'm' => 60000,
            b'h' => 3600000,
            b'd' => 86400000,
            _ => return Err(bad()),
        };
        ms = rest[..n]
            .parse::<u64>()
            .ok()
            .and_then(|k| k.checked_mul(scale))
            .and_then(|v| ms.checked_add(v))
            .ok_or_else(bad)?;
        rest = &rest[n + 1..];
    }
    if ms == 0 {
        return Err(bad());
    }
    Ok(ms)
}

fn limit(value: &str) -> Result<Limit, String> {
    let bad = "at_most needs a count such as 3/h or 5/day";
    let (n, per) = value.split_once('/').ok_or(bad)?;
    let count = n.trim().parse::<u32>().ok().filter(|&n| n > 0).ok_or(bad)?;
    let period_ms = match per.trim() {
        "hour" | "h" => 3_600_000,
        "day" | "d" => 86_400_000,
        _ => return Err(bad.into()),
    };
    Ok(Limit { count, period_ms })
}

const TIMING: [&str; 14] = [
    "name", "project", "enabled", "every", "at", "cron", "after", "jitter", "zone", "debounce",
    "at_most", "overlap", "priority", "retries",
];

/// Reads where a run's report goes and how many runs are kept.
fn report(
    t: &Table,
    key: &str,
    v: &toml::Value,
    options: &mut BTreeMap<String, serde_json::Value>,
) -> Result<(), String> {
    if key == "keep" {
        let runs = v
            .as_integer()
            .filter(|n| *n > 0)
            .ok_or("keep needs a whole number of runs, 1 or more")?;
        options.insert(key.into(), runs.into());
        return Ok(());
    }
    if t.contains_key("report_on") && t.contains_key("report_to") {
        return Err("report_to is another name for report_on, set one".into());
    }
    let named = text(t, key)?.unwrap_or_default();
    if named != "event"
        && !named
            .strip_prefix("issue:")
            .is_some_and(crate::repository_change::number)
    {
        return Err(format!("{key} needs event or issue:KEY"));
    }
    options.insert("report_on".into(), named.into());
    Ok(())
}

/// The work of an entry whose action is a table, which needs no machine.
fn own(t: &Table, issue: Option<&Table>, milestone: Option<&Table>) -> Result<Work, String> {
    let action = match (issue, milestone) {
        (Some(issue), None) => Action::Open(Box::new(Template::read(issue)?)),
        (None, Some(milestone)) => Action::Milestone(Box::new(Handover::read(milestone)?)),
        _ => return Err("set one of issue and milestone".into()),
    };
    let mut options = BTreeMap::new();
    for (key, v) in t {
        match key.as_str() {
            key if TIMING.contains(&key) => {}
            "issue" if issue.is_some() => {}
            "milestone" if milestone.is_some() => {}
            "report_on" | "report_to" | "keep" => report(t, key, v, &mut options)?,
            "run" | "skill" | "brief" | "workflow" => {
                return Err(format!("{key} cannot go with an issue or milestone table"));
            }
            _ => return Err(format!("unknown or inapplicable schedule key {key}")),
        }
    }
    Ok(Work { action, options })
}

fn work(t: &Table) -> Result<Work, String> {
    let table = |key: &str| t.get(key).and_then(toml::Value::as_table);
    if table("issue").is_some() || table("milestone").is_some() {
        return own(t, table("issue"), table("milestone"));
    }
    let word = |key| text(t, key).map(|v| v.map(str::to_owned));
    let action = match (
        word("run")?,
        word("skill")?,
        word("brief")?,
        word("issue")?,
        word("workflow")?,
    ) {
        (Some(cmd), None, None, None, None) => Action::Run(cmd),
        (None, skill, brief, None, None) if skill.is_some() || brief.is_some() => {
            Action::Session { skill, brief }
        }
        (None, None, None, Some(template), None) => Action::Issue(template),
        (None, None, None, None, Some(mode)) => {
            let run = match mode.as_str() {
                "run" => true,
                "wait" => false,
                _ => return Err("workflow needs run or wait".into()),
            };
            let milestone = match t.get("milestone") {
                Some(toml::Value::Integer(n)) if *n > 0 => n.to_string(),
                Some(toml::Value::String(s)) if !s.trim().is_empty() => s.trim().to_owned(),
                _ => return Err("workflow needs a milestone number or pattern".into()),
            };
            Action::Workflow { run, milestone }
        }
        _ => return Err("set one action using run, skill or brief, issue, or workflow".into()),
    };
    let mut options = BTreeMap::new();
    for (key, v) in t {
        match key.as_str() {
            key if TIMING.contains(&key) => continue,
            "run" | "skill" | "brief" | "issue" | "workflow" => continue,
            "timeout" => {
                duration(t, key)?;
            }
            "milestone" if matches!(action, Action::Workflow { .. }) => continue,
            "milestone"
                if matches!(action, Action::Issue(_))
                    && (v.as_integer().is_some_and(|i| i > 0)
                        || v.as_str().is_some_and(|s| !s.trim().is_empty())) => {}
            "plugins"
                if matches!(action, Action::Run(_) | Action::Session { .. })
                    && v.as_array().is_some_and(|a| {
                        a.iter()
                            .all(|s| s.as_str().is_some_and(|s| !s.trim().is_empty()))
                    }) => {}
            "allow" if matches!(action, Action::Session { .. }) => {
                if let Some(why) = super::allow::refusal(v) {
                    return Err(why);
                }
            }
            "labels" | "machines"
                if v.as_array().is_some_and(|list| {
                    list.iter()
                        .all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                }) => {}
            "program" | "agent" | "model" | "effort" | "account"
                if matches!(action, Action::Session { .. }) =>
            {
                text(t, key)?;
            }
            "checkout" if matches!(v.as_str(), Some("folder" | "worktree" | "readers")) => {}
            "checkout" => return Err("checkout takes folder, worktree or readers".into()),
            "machine" if t.contains_key("machines") => {
                return Err("choose machine or machines".into());
            }
            "machine" => {
                text(t, key)?;
            }
            "report_on" | "report_to" | "keep" => {
                report(t, key, v, &mut options)?;
                continue;
            }
            _ => return Err(format!("unknown or inapplicable schedule key {key}")),
        }
        options.insert(
            key.clone(),
            serde_json::to_value(v).map_err(|_| format!("invalid {key}"))?,
        );
    }
    Ok(Work { action, options })
}

fn one(t: &Table, defaults: &Table) -> Result<Schedule, String> {
    let at = text(t, "at")?;
    let mut options = t.clone();
    let timing = if let Some(on) = text(t, "on")? {
        if ["after", "at", "every", "cron"]
            .iter()
            .any(|k| t.contains_key(*k))
        {
            return Err("on cannot go with every, at, cron or after".into());
        }
        options.remove("on");
        Timing::On(super::Trigger::parse(on, &mut options)?)
    } else {
        match (text(t, "every")?, text(t, "cron")?, text(t, "after")?) {
            (Some(s), None, None) => Timing::every(s, at)?,
            (None, Some(s), None) if at.is_none() => Timing::cron(s)?,
            (None, None, Some(s)) if at.is_none() => Timing::After(s.to_owned()),
            (None, _, _) if at.is_some() => return Err("at goes with every".into()),
            _ => return Err("set exactly one of every, cron, after or on".into()),
        }
    };
    let number = |key: &str, default: u8, min: u8, max: u8| {
        t.get(key).map_or(Ok(default), |v| {
            v.as_integer()
                .and_then(|v| u8::try_from(v).ok())
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| format!("{key} needs an integer from {min} to {max}"))
        })
    };
    let jitter_ms = duration(t, "jitter")?;
    if matches!(timing, Timing::After(_) | Timing::On(_))
        && (jitter_ms > 0 || t.contains_key("zone"))
    {
        return Err("zone and jitter need every or cron".into());
    }
    let zone = text(t, "zone")?
        .or(text(defaults, "zone")?)
        .unwrap_or("UTC")
        .to_owned();
    let overlap = match text(t, "overlap")?.unwrap_or("queue") {
        "queue" => Overlap::Queue,
        "skip" => Overlap::Skip,
        "allow" => Overlap::Allow,
        _ => return Err("overlap needs queue, skip or allow".into()),
    };
    let work = work(&options)?;
    if let Action::Open(template) = &work.action {
        template.check(&timing)?;
    }
    Ok(Schedule {
        timing,
        zone,
        enabled: enabled(t)? && enabled(defaults)?,
        jitter_ms,
        debounce_ms: duration(t, "debounce")?,
        overlap,
        limit: text(t, "at_most")?.map(limit).transpose()?,
        priority: number("priority", 5, 1, 9)?,
        retries: number("retries", 0, 0, 10)?,
        work,
    })
}

fn validate(entries: &mut Definitions, problems: &mut Vec<String>) {
    let mut valid = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    for name in entries.keys() {
        if valid.contains(name) || invalid.contains(name) {
            continue;
        }
        let mut path = BTreeSet::new();
        let mut cursor = name;
        let why = loop {
            if valid.contains(cursor) {
                break None;
            }
            if !path.insert(cursor.clone()) {
                break Some(format!("after cycle through {cursor}"));
            }
            if invalid.contains(cursor) {
                break Some(format!("after names invalid schedule {cursor}"));
            }
            match entries.get(cursor).map(|s| &s.timing) {
                None => break Some(format!("after names missing schedule {cursor}")),
                Some(Timing::After(prev)) => cursor = prev,
                Some(_) => break None,
            }
        };
        if let Some(why) = why {
            problems.push(format!("schedule {name} {why}"));
            invalid.extend(path);
        } else {
            valid.extend(path);
        }
    }
    entries.retain(|k, _| !invalid.contains(k));
}

fn book(defaults: &Table, entries: Vec<&Table>) -> Book {
    let mut book = Book::default();
    let mut seen = BTreeSet::new();
    for (i, t) in entries.into_iter().enumerate() {
        let Ok(Some(name)) = text(t, "name") else {
            book.problems
                .push(format!("schedule entry {} needs a name", i + 1));
            continue;
        };
        if !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            book.problems.push(format!(
                "schedule entry {} name needs letters, digits, - or _",
                i + 1
            ));
            continue;
        }
        if !seen.insert(name) {
            book.entries.remove(name);
            book.problems
                .push(format!("schedule {name} is listed twice"));
            continue;
        }
        match one(t, defaults) {
            Ok(entry) => {
                book.entries.insert(name.into(), entry);
            }
            Err(why) => book.problems.push(format!("schedule {name} {why}")),
        }
    }
    validate(&mut book.entries, &mut book.problems);
    book
}

fn defaults(table: &Table) -> Result<Table, String> {
    let Some(v) = table.get("schedules") else {
        return Ok(Table::new());
    };
    let t = v.as_table().ok_or("schedules must be a table")?;
    if let Some(key) = t
        .keys()
        .find(|key| !matches!(key.as_str(), "enabled" | "zone"))
    {
        return Err(format!("unknown schedules key {key}"));
    }
    enabled(t).map_err(|s| format!("schedules.{s}"))?;
    text(t, "zone").map_err(|s| format!("schedules.{s}"))?;
    Ok(t.clone())
}

pub fn project(table: &Table) -> Book {
    match defaults(table) {
        Err(why) => Book {
            problems: vec![why],
            ..Book::default()
        },
        Ok(t) => {
            let Some(rows) = table.get("schedule") else {
                return Book::default();
            };
            let Some(rows) = rows.as_array() else {
                return Book {
                    problems: vec!["schedule must be [[schedule]] tables".into()],
                    ..Book::default()
                };
            };
            let mut errors = Vec::new();
            let entries = rows
                .iter()
                .enumerate()
                .filter_map(|(i, item)| match item.as_table() {
                    Some(row) if !row.contains_key("project") => Some(row),
                    Some(_) => {
                        errors.push(format!("schedule entry {} must omit project", i + 1));
                        None
                    }
                    None => {
                        errors.push(format!("schedule entry {} must be a table", i + 1));
                        None
                    }
                })
                .collect();
            let mut result = book(&t, entries);
            result.problems.extend(errors);
            result
        }
    }
}

pub fn personal(table: &Table) -> Result<Personal, String> {
    let defaults = defaults(table)?;
    let mut sets = BTreeMap::<_, Vec<_>>::new();
    if let Some(value) = table.get("schedule") {
        let rows = value
            .as_array()
            .ok_or("schedule must be [[schedule]] tables")?;
        for (index, entry) in rows.iter().enumerate() {
            let item = entry
                .as_table()
                .ok_or_else(|| format!("personal schedule entry {} needs a table", index + 1))?;
            let project = text(item, "project")?
                .ok_or_else(|| format!("personal schedule entry {} needs a project", index + 1))?;
            sets.entry(ProjectId::new(project)).or_default().push(item);
        }
    }
    let mut mine = Personal::new();
    for (project, rows) in sets {
        let entries = book(&defaults, rows);
        if !entries.problems.is_empty() {
            return Err(format!(
                "personal schedules for {project} in config.toml, {}",
                entries.problems.join(", ")
            ));
        }
        mine.insert(project, entries.entries);
    }
    Ok(mine)
}
