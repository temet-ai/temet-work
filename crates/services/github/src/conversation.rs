//! The comments of an issue or a pull request, which GitHub keeps under one route, and the
//! lists a look for recent issues and pull requests reads.

#[cfg(not(feature = "tracker"))]
use ::codehost::schedule_report as report;
#[cfg(feature = "tracker")]
use ::tracker::schedule_report as report;
use report::{Comment, Item, PAGE, PAGES, Recent, has_line};
use serde_json::{Value, json};

use crate::rest::{Api, Error, Kind};

fn digits(key: &str) -> Result<(), Error> {
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(Error::new(Kind::NotFound, format!("{key} is no number")))
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// Adds a comment to `number`, once GitHub says that it is a pull request, or an issue.
pub async fn post(
    api: &Api,
    repo: &str,
    number: &str,
    pull: bool,
    body: &str,
) -> Result<String, Error> {
    digits(number)?;
    let route = format!("/repos/{repo}/issues/{number}");
    let on = api.get_once(&route).await?;
    if on.get("pull_request").is_some() != pull {
        let kind = if pull { "pull request" } else { "issue" };
        return Err(Error::new(
            Kind::NotFound,
            format!("{repo} has no {kind} {number}"),
        ));
    }
    let made = api
        .post(&format!("{route}/comments"), &json!({ "body": body }))
        .await?;
    made["id"]
        .as_u64()
        .map(|id| id.to_string())
        .ok_or_else(|| Error::new(Kind::Invalid, "GitHub gave the comment no id"))
}

pub async fn edit(api: &Api, repo: &str, id: &str, body: &str) -> Result<(), Error> {
    digits(id)?;
    api.patch(
        &format!("/repos/{repo}/issues/comments/{id}"),
        &json!({ "body": body }),
    )
    .await
    .map(|_| ())
}

/// The comments of `number` that this token's account wrote, with `marker` or with `id`.
pub async fn find(
    api: &Api,
    repo: &str,
    number: &str,
    marker: &str,
    id: Option<&str>,
) -> Result<Vec<Comment>, Error> {
    digits(number)?;
    let listed = if let Some(id) = id {
        digits(id)?;
        match api
            .get_once(&format!("/repos/{repo}/issues/comments/{id}"))
            .await
        {
            Ok(one) => vec![one],
            Err(e) if e.kind == Kind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        }
    } else {
        let route = format!("/repos/{repo}/issues/{number}/comments?per_page={PAGE}");
        let (all, more) = pages(api, &route, |_| true).await?;
        if more {
            return Err(Error::new(
                Kind::Invalid,
                format!("{repo} {number} has more than {} comments", PAGES * PAGE),
            ));
        }
        all
    };
    let on = format!("/issues/{number}");
    let found: Vec<_> = listed
        .iter()
        .filter(|c| c["issue_url"].as_str().is_some_and(|u| u.ends_with(&on)))
        .filter(|c| has_line(c["body"].as_str().unwrap_or_default(), marker))
        .collect();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let me = api
        .graphql("query { viewer { login } }", &json!({}))
        .await?;
    let me = me
        .pointer("/data/viewer/login")
        .or_else(|| me.pointer("/viewer/login"))
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new(Kind::Invalid, "GitHub did not say whose token it is"))?;
    Ok(found
        .into_iter()
        .filter(|c| c.pointer("/user/login").and_then(Value::as_str) == Some(me))
        .filter_map(|c| {
            Some(Comment {
                id: c["id"].as_u64()?.to_string(),
                text: text(&c["body"]),
            })
        })
        .collect())
}

fn created(item: &Value) -> Option<u64> {
    let at: jiff::Timestamp = item["created_at"].as_str()?.parse().ok()?;
    u64::try_from(at.as_millisecond()).ok()
}

/// The issues, or the pull requests, of `repo` made at or after `since_ms`, newest first.
pub async fn recent(api: &Api, repo: &str, pull: bool, since_ms: u64) -> Result<Recent, Error> {
    let kind = if pull { "pulls" } else { "issues" };
    let route =
        format!("/repos/{repo}/{kind}?state=all&sort=created&direction=desc&per_page={PAGE}");
    let young = |item: &Value| created(item).is_none_or(|at| at >= since_ms);
    let (listed, more) = pages(api, &route, young).await?;
    Ok(Recent {
        items: listed
            .iter()
            .filter(|i| young(i) && i.get("pull_request").is_none())
            .filter_map(|i| {
                Some(Item {
                    key: i["number"].as_u64()?.to_string(),
                    created_ms: created(i),
                    body: text(&i["body"]),
                })
            })
            .collect(),
        more,
    })
}

/// At most [`PAGES`] pages of `route`, up to the first whose last entry `further` refuses,
/// and whether more remain.
async fn pages(
    api: &Api,
    route: &str,
    further: impl Fn(&Value) -> bool,
) -> Result<(Vec<Value>, bool), Error> {
    let mut all = Vec::new();
    for page in 1..=PAGES {
        let Value::Array(listed) = api.get_once(&format!("{route}&page={page}")).await? else {
            return Err(Error::new(Kind::Invalid, format!("{route} is not a list")));
        };
        let last = listed.len() < PAGE || !listed.last().is_some_and(&further);
        all.extend(listed);
        if last {
            return Ok((all, false));
        }
    }
    Ok((all, true))
}
