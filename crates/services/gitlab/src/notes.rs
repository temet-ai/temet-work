//! The notes of an issue or a merge request, and the lists a look for recent ones reads,
//! for the tracker and the code host alike.

#[cfg(not(feature = "tracker"))]
use ::codehost::schedule_report as report;
#[cfg(feature = "tracker")]
use ::tracker::schedule_report as report;
use report::{Comment, Item, PAGE, PAGES, Recent, has_line};
use serde_json::Value;
use std::time::Duration;

use crate::glab::{Failure, Transport, classify, encode};

/// How long one call may take before `glab` is stopped.
const LIMIT: Duration = Duration::from_secs(45);

fn api(t: &mut dyn Transport, args: &[&str]) -> Result<Value, Failure> {
    let mut all = vec!["api"];
    all.extend_from_slice(args);
    let out = t.glab_within(&all, LIMIT).map_err(classify)?;
    serde_json::from_str(&out).map_err(|e| Failure::Other(format!("glab api: {e}")))
}

fn digits(key: &str) -> Result<(), Failure> {
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(Failure::NotFound(format!("{key} is no number")))
    }
}

/// The path of the notes of `key`, where `kind` is `issues` or `merge_requests`.
fn path(project: &str, kind: &str, key: &str) -> Result<String, Failure> {
    digits(key)?;
    Ok(format!("projects/{}/{kind}/{key}/notes", encode(project)))
}

pub fn post(
    t: &mut dyn Transport,
    project: &str,
    kind: &str,
    key: &str,
    text: &str,
) -> Result<String, Failure> {
    let at = path(project, kind, key)?;
    let body = format!("body={text}");
    api(t, &["-X", "POST", &at, "--raw-field", &body])?["id"]
        .as_u64()
        .map(|id| id.to_string())
        .ok_or_else(|| Failure::Other("GitLab gave the note no id".into()))
}

pub fn edit(
    t: &mut dyn Transport,
    project: &str,
    kind: &str,
    key: &str,
    id: &str,
    text: &str,
) -> Result<(), Failure> {
    digits(id)?;
    let at = format!("{}/{id}", path(project, kind, key)?);
    let body = format!("body={text}");
    api(t, &["-X", "PUT", &at, "--raw-field", &body]).map(|_| ())
}

/// The notes of `key` that `glab`'s account wrote, with `marker` or with `id`.
pub fn find(
    t: &mut dyn Transport,
    project: &str,
    kind: &str,
    key: &str,
    marker: &str,
    id: Option<&str>,
) -> Result<Vec<Comment>, Failure> {
    let at = path(project, kind, key)?;
    let listed = if let Some(id) = id {
        digits(id)?;
        match api(t, &[&format!("{at}/{id}")]) {
            Ok(one) => vec![one],
            Err(Failure::NotFound(_)) => Vec::new(),
            Err(e) => return Err(e),
        }
    } else {
        let (all, more) = pages(t, &format!("{at}?sort=desc&order_by=created_at"))?;
        if more {
            return Err(Failure::Other(format!(
                "{project} {key} has more than {} notes",
                PAGES * PAGE
            )));
        }
        all
    };
    let found: Vec<_> = listed
        .iter()
        .filter(|n| has_line(n["body"].as_str().unwrap_or_default(), marker))
        .collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let me = api(t, &["user"])?;
    let me = me["username"]
        .as_str()
        .ok_or_else(|| Failure::Other("GitLab did not say whose token it is".into()))?;
    Ok(found
        .into_iter()
        .filter(|n| n.pointer("/author/username").and_then(Value::as_str) == Some(me))
        .filter_map(|n| {
            Some(Comment {
                id: n["id"].as_u64()?.to_string(),
                text: n["body"].as_str()?.to_owned(),
            })
        })
        .collect())
}

/// The issues, or the merge requests, of `project` made at or after `since_ms`.
pub fn recent(
    t: &mut dyn Transport,
    project: &str,
    kind: &str,
    since_ms: u64,
) -> Result<Recent, Failure> {
    let since = i64::try_from(since_ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .ok_or_else(|| Failure::Other("no such time".into()))?;
    let (listed, more) = pages(
        t,
        &format!(
            "projects/{}/{kind}?scope=all&state=all&created_after={since}&order_by=created_at\
             &sort=desc",
            encode(project)
        ),
    )?;
    Ok(Recent {
        items: listed
            .iter()
            .filter_map(|i| {
                Some(Item {
                    key: i["iid"].as_u64()?.to_string(),
                    created_ms: i["created_at"]
                        .as_str()
                        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                        .and_then(|t| u64::try_from(t.as_millisecond()).ok()),
                    body: i["description"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect(),
        more,
    })
}

fn pages(t: &mut dyn Transport, route: &str) -> Result<(Vec<Value>, bool), Failure> {
    let mut all = Vec::new();
    for page in 1..=PAGES {
        let Value::Array(listed) = api(t, &[&format!("{route}&per_page={PAGE}&page={page}")])?
        else {
            return Err(Failure::Other(format!("glab api {route}: not a list")));
        };
        let last = listed.len() < PAGE;
        all.extend(listed);
        if last {
            return Ok((all, false));
        }
    }
    Ok((all, true))
}
