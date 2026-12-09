//! The status page's HTML, made from the public view alone. Every text goes through
//! [`escape`], an address is a link only when it is an `http` or `https` one
//! ([`link`]), and each time is written in UTC in a `<time datetime>`.

use std::fmt::Write as _;

use temet_work_core::public::{PublicPull, PublicView, Waiting};
use temet_work_core::view::StageWord;

/// `text` with every character that HTML gives a meaning written as a
/// reference: the one function that puts text on the page.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `text`, already HTML, as a link to `url` when `url` is an `http` or
/// `https` address; as it is otherwise.
fn link_html(html: &str, url: Option<&str>, class: &str) -> String {
    match url {
        Some(url) if url.starts_with("https://") || url.starts_with("http://") => {
            format!(r#"<a class="{class}" href="{}">{html}</a>"#, escape(url))
        }
        _ => format!(r#"<span class="{class}">{html}</span>"#),
    }
}

/// `text`, escaped, as a link to `url` when `url` is an `http` or `https`
/// address; as plain text otherwise.
pub fn link(text: &str, url: Option<&str>) -> String {
    match url {
        Some(url) if url.starts_with("https://") || url.starts_with("http://") => {
            format!(r#"<a href="{}">{}</a>"#, escape(url), escape(text))
        }
        _ => escape(text),
    }
}

/// The whole page for `view`, with its body.
pub fn page(view: Option<&PublicView>) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<meta name=\"referrer\" content=\"no-referrer\">\n<title>temet-work status</title>\n\
<link rel=\"stylesheet\" href=\"/page.css\">\n<script src=\"/page.js\" defer></script>\n\
</head>\n<body>\n<header><h1>temet-work status</h1>\
<span id=\"live\" class=\"stale\">not live yet</span></header>\n\
<main id=\"page\">\n{}</main>\n</body>\n</html>\n",
        body(view)
    )
}

/// Days since 1970 as a civil date, and the seconds into that day.
fn civil(ms: u64) -> (u64, u64, u64, u64) {
    let secs = ms / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day, rest)
}

/// A time as `YYYY-MM-DD HH:MM UTC`.
pub fn utc(ms: u64) -> String {
    let (year, month, day, rest) = civil(ms);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// A time as a `<time>` element: its instant for the script, and the UTC
/// time as its text until the script writes the reader's own.
fn time(ms: u64, kind: &str) -> String {
    let (year, month, day, rest) = civil(ms);
    format!(
        "<time datetime=\"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z\" data-show=\"{kind}\">{}</time>",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        utc(ms)
    )
}

/// The stage's icon and word, as the desktop app's StageTag shows them
/// (Blueprint's 16 px icons, `app/assets/icons/16`, Apache License 2.0).
fn tag(word: StageWord) -> (&'static str, &'static str) {
    match word {
        StageWord::New => (include_str!("../../app/assets/icons/16/inbox.svg"), "new"),
        StageWord::Refining => (
            include_str!("../../app/assets/icons/16/edit.svg"),
            "refining",
        ),
        StageWord::Ready => (
            include_str!("../../app/assets/icons/16/clipboard.svg"),
            "ready",
        ),
        StageWord::Working => (
            include_str!("../../app/assets/icons/16/code.svg"),
            "working",
        ),
        StageWord::InReview => (
            include_str!("../../app/assets/icons/16/eye-open.svg"),
            "in review",
        ),
        StageWord::Fixing => (
            include_str!("../../app/assets/icons/16/wrench.svg"),
            "fixing",
        ),
        StageWord::Arbitration => (
            include_str!("../../app/assets/icons/16/take-action.svg"),
            "with arbiter",
        ),
        StageWord::Merging => (
            include_str!("../../app/assets/icons/16/git-merge.svg"),
            "merging",
        ),
        StageWord::Done => (include_str!("../../app/assets/icons/16/tick.svg"), "done"),
        StageWord::Unknown => ("", "unknown"),
    }
}

/// The stage as the app shows it: its icon and its word.
fn stage(word: StageWord) -> String {
    let (icon, text) = tag(word);
    format!(
        "<span class=\"stage stage-{}\">{}{text}</span>",
        word.name(),
        icon.trim()
            .replacen("<svg ", "<svg aria-hidden=\"true\" ", 1)
    )
}

fn pulls(pulls: &[PublicPull]) -> String {
    pulls
        .iter()
        .map(|p| {
            let state = if p.merged { "merged" } else { "open" };
            format!(
                "<span class=\"pull\">{} <span class=\"state {state}\">{state}</span></span>",
                link(&format!("PR {}#{}", p.repo, p.number), p.url.as_deref())
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

/// One label and its value.
fn field(label: &str, value: &str) -> String {
    format!("<span class=\"field\"><span class=\"label\">{label}</span> {value}</span>")
}

/// One line of what waits on a person: whose it is, then its labels and
/// values, in two cells so the labels line up down the box.
fn line(name: &str, fields: &str) -> String {
    format!("<li>{name}<span class=\"fields\">{fields}</span></li>")
}

/// What the person running temet-work is to be asked about a problem.
const DETAILS: &str = "details with the person running temet-work";

/// One line of what waits on a person, under its project's name.
fn waiting(project: &str, w: &Waiting) -> Option<String> {
    Some(match w {
        Waiting::Decision {
            issue,
            url,
            number,
            question,
            taken,
            cost,
            overturned,
        } => {
            let mut fields = vec![
                field(&format!("Decision {number}"), &escape(question)),
                field("Chosen", &escape(taken)),
            ];
            if let Some(cost) = cost {
                fields.push(field("Cost to overturn", cost.name()));
            }
            if *overturned {
                fields.push(field("Overturned", "by a person"));
            }
            line(&link(issue, url.as_deref()), &fields.concat())
        }
        Waiting::Merge {
            issue,
            url,
            repo,
            number,
            pull_url,
        } => line(
            &link(issue, url.as_deref()),
            &field(
                "Approved, for a person to merge",
                &link(&format!("PR {repo}#{number}"), pull_url.as_deref()),
            ),
        ),
        Waiting::Problem {
            issue: Some(issue),
            url,
        } => line(&link(issue, url.as_deref()), &field("Problem", DETAILS)),
        Waiting::Problem { issue: None, .. } => line(
            &format!("<span>{}</span>", escape(project)),
            &field("Problem", DETAILS),
        ),
        Waiting::Stopped {
            issue,
            url,
            since_ms,
        } => line(
            &link(issue, url.as_deref()),
            &field(
                "Agent stopped",
                &since_ms.map_or_else(
                    || "by a person".into(),
                    |t| format!("{} · starts again when a person starts it", time(t, "at")),
                ),
            ),
        ),
        Waiting::Unknown => return None,
    })
}

/// The page's body for `view`, which the stream sends and the script swaps in.
/// It reads only the public view.
pub fn body(view: Option<&PublicView>) -> String {
    let Some(view) = view else {
        return "<p class=\"note\">Waiting for the daemon's first view.</p>\n".into();
    };
    let mut lines = Vec::new();
    if view.held {
        let since = view
            .held_since
            .map_or_else(String::new, |t| format!("since {} · ", time(t, "at")));
        lines.push(line(
            "<span>temet-work</span>",
            &field(
                "Held",
                &format!("{since}takes no new work until a person resumes it"),
            ),
        ));
    }
    if view.daemon_problems > 0 {
        let n = view.daemon_problems;
        lines.push(line(
            "<span>temet-work</span>",
            &field(
                if n == 1 { "Problem" } else { "Problems" },
                &if n == 1 {
                    DETAILS.to_string()
                } else {
                    format!("{n} · {DETAILS}")
                },
            ),
        ));
    }
    for p in &view.projects {
        lines.extend(p.waiting.iter().filter_map(|w| waiting(&p.id.0, w)));
    }
    let mut out = String::new();
    if !lines.is_empty() {
        let _ = writeln!(
            out,
            "<section class=\"panel waiting\"><div class=\"in\">\n<h2>Waiting on a person</h2>\n<ul class=\"lines\">"
        );
        for line in lines {
            let _ = writeln!(out, "{line}");
        }
        let _ = writeln!(out, "</ul>\n</div></section>");
    }
    let mut shown = false;
    for p in &view.projects {
        if p.open.is_empty() && p.done.is_empty() {
            continue;
        }
        shown = true;
        let issues = p
            .issues_url
            .as_deref()
            .map_or_else(String::new, |u| format!(" {}", link("all issues", Some(u))));
        let _ = writeln!(
            out,
            "<section class=\"panel project\"><div class=\"in\">\n<h2>{}<span class=\"aside\">{issues}</span></h2>",
            escape(&p.id.0)
        );
        if !p.open.is_empty() {
            let _ = writeln!(out, "<h3>Open</h3>\n<ul class=\"rows open\">");
            for i in &p.open {
                let changed = i.updated_ms.map_or_else(String::new, |t| time(t, "at"));
                let _ = writeln!(
                    out,
                    "<li><span class=\"cell\">{}<span class=\"pulls\">{}</span></span>{}<span class=\"when\">{changed}</span></li>",
                    link_html(
                        &format!(
                            "<span class=\"id\">{}</span> <span class=\"title\">{}</span>",
                            escape(&i.id),
                            escape(&i.title)
                        ),
                        i.url.as_deref(),
                        "issue"
                    ),
                    pulls(&i.pulls),
                    stage(i.stage)
                );
            }
            let _ = writeln!(out, "</ul>");
        }
        if !p.done.is_empty() {
            let _ = writeln!(
                out,
                "<h3>Done in the last 14 days</h3>\n<ul class=\"rows done\">"
            );
            for d in &p.done {
                let ago = match d.days_ago {
                    0 => "less than a day ago".to_string(),
                    1 => "1 day ago".to_string(),
                    n => format!("{n} days ago"),
                };
                let (year, month, day, rest) = civil(d.done_ms);
                let _ = writeln!(
                    out,
                    "<li>{}<span class=\"when\"><time datetime=\"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z\" data-show=\"ago\">{ago}</time></span></li>",
                    link_html(
                        &format!(
                            "<span class=\"id\">{}</span> <span class=\"title\">{}</span>",
                            escape(&d.id),
                            escape(&d.title)
                        ),
                        d.url.as_deref(),
                        "issue"
                    ),
                    rest / 3600,
                    rest % 3600 / 60,
                    rest % 60
                );
            }
            let _ = writeln!(out, "</ul>");
        }
        let _ = writeln!(out, "</div></section>");
    }
    if !shown {
        let _ = writeln!(
            out,
            "<p class=\"note\">No open issues, and none done in the last 14 days.</p>"
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_draws_no_empty_waiting_section_and_carries_each_times_instant() {
        cases![
            nothing_waiting_draws_no_waiting_section,
            a_time_carries_its_instant_for_the_script,
        ];
    }

    fn nothing_waiting_draws_no_waiting_section() {
        let view = PublicView::default();
        let html = body(Some(&view));
        assert!(!html.contains("Waiting on a person"), "{html}");
        let held = PublicView {
            held: true,
            ..PublicView::default()
        };
        assert!(body(Some(&held)).contains("Waiting on a person"));
    }

    fn a_time_carries_its_instant_for_the_script() {
        assert_eq!(
            time(1_795_000_000_000, "at"),
            "<time datetime=\"2026-11-18T11:06:40Z\" data-show=\"at\">2026-11-18 11:06 UTC</time>"
        );
    }
}
