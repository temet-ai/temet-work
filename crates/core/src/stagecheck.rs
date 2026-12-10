//! The check of a workflow's stages against each other: what one stage is told to judge by,
//! to do or to answer, read beside what the stages around it are told. A function of the
//! stage texts alone.

use serde::{Deserialize, Serialize};

use crate::stagetext::StageText;

/// One place in a stage's text: its source, the line in it, and what it says there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cite {
    /// The part's source.
    pub source: String,
    /// The line in the part, from 1.
    pub line: usize,
    /// The words, cut at 100 characters.
    pub quote: String,
}

impl std::fmt::Display for Cite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{} \"{}\"", self.source, self.line, self.quote)
    }
}

/// What kind of conflict a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A stage judges by something other than an earlier stage produced, or reopens what
    /// it settled, or does what an earlier stage does.
    Reopens,
    /// A rule in one place says the opposite of a rule in another.
    Contradicts,
    /// Work can be sent back with no cap and no rule for work that has not changed.
    NoExit,
    /// A situation the text raises and nowhere answers.
    Unanswered,
}

impl Kind {
    /// The kind in words.
    pub fn word(self) -> &'static str {
        match self {
            Self::Reopens => "reopens",
            Self::Contradicts => "contradicts",
            Self::NoExit => "no exit",
            Self::Unanswered => "unanswered",
        }
    }
}

/// A conflict between stages, with the place in the text of each side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The kind.
    pub kind: Kind,
    /// The stages it is between.
    pub stages: Vec<String>,
    /// Each side's place.
    pub cites: Vec<Cite>,
    /// The finding in a sentence that names each side's path and line.
    pub why: String,
}

impl Finding {
    /// What identifies the finding across two checks: its kind and the text of each cite.
    pub fn key(&self) -> String {
        let cites: Vec<String> = self.cites.iter().map(|c| c.to_string()).collect();
        format!(
            "{}|{}|{}",
            self.kind.word(),
            self.stages.join(","),
            cites.join("|")
        )
    }
}

/// A part's text with whitespace folded and markup dropped, lower-cased beside it, and the
/// line each byte came from.
struct Folded {
    text: String,
    lower: String,
    lines: Vec<usize>,
}

impl Folded {
    fn of(source: &str) -> Self {
        let mut text = String::new();
        let mut lines = Vec::new();
        let mut line = 1;
        let mut gap = true;
        for c in source.chars() {
            if c == '\n' {
                line += 1;
            }
            if c == '`' || c == '*' {
                continue;
            }
            let c = match c {
                '\u{2019}' | '\u{2018}' => '\'',
                '\u{201c}' | '\u{201d}' => '"',
                c => c,
            };
            if c.is_whitespace() {
                if !gap {
                    text.push(' ');
                    lines.push(line);
                }
                gap = true;
                continue;
            }
            gap = false;
            let mut buf = [0u8; 4];
            for _ in 0..c.encode_utf8(&mut buf).len() {
                lines.push(line);
            }
            text.push(c);
        }
        let lower = text.to_ascii_lowercase();
        Self { text, lower, lines }
    }

    fn before(&self, at: usize, n: usize) -> &str {
        let mut from = at.saturating_sub(n);
        while !self.lower.is_char_boundary(from) {
            from -= 1;
        }
        &self.lower[from..at]
    }

    fn quote(&self, at: usize, len: usize) -> String {
        let mut from = at.saturating_sub(30);
        while !self.text.is_char_boundary(from) {
            from -= 1;
        }
        let mut to = (at + len + 40).min(self.text.len());
        while !self.text.is_char_boundary(to) {
            to += 1;
        }
        let cut: String = self.text[from..to].chars().take(100).collect();
        cut.trim().to_string()
    }
}

/// Each place in `stage` where one of `phrases` is said, with `refuse` skipping a place the
/// words before it negate.
fn places(stage: &StageText, phrases: &[&str], negated_by: &[&str]) -> Vec<Cite> {
    let mut out = Vec::new();
    for part in &stage.parts {
        let folded = Folded::of(&part.text);
        for phrase in phrases {
            for (at, _) in folded.lower.match_indices(phrase) {
                let before = folded.before(at, 24);
                if negated_by.iter().any(|n| before.contains(n)) {
                    continue;
                }
                out.push(Cite {
                    source: part.source.clone(),
                    line: folded.lines.get(at).copied().unwrap_or(1),
                    quote: folded.quote(at, phrase.len()),
                });
            }
        }
    }
    out
}

fn said(stage: &StageText, phrases: &[&str]) -> bool {
    !places(stage, phrases, &[]).is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    Plan,
    PlanReview,
    Implement,
    Review,
    Arbiter,
    Other,
}

fn is(stage: &StageText) -> Is {
    let name = stage.stage.to_ascii_lowercase();
    if name.contains("arbit") {
        Is::Arbiter
    } else if name.contains("plan-review") || name.contains("plan review") {
        Is::PlanReview
    } else if name.contains("review") {
        Is::Review
    } else if name.contains("plan") || name.contains("refine") {
        Is::Plan
    } else if name.contains("implement") || name.contains("author") {
        Is::Implement
    } else {
        Is::Other
    }
}

const PLAN_REVIEW_DECIDES: &[&str] = &[
    "plan review decides the plan against the issue",
    "decides the plan against the issue",
    "judge the plan against the issue",
    "judges the plan against the issue",
];

const REVIEW_OVERRIDES: &[&str] = &["the plan sanctions it", "the plan allows it"];

const REVIEW_WRITES_THE_FIX: &[&str] = &[
    "fix you have in mind",
    "say what to do",
    "and what to do",
    "what to do about it",
    "how to fix it",
];

const REVIEW_LEAVES_THE_FIX: &[&str] = &[
    "without writing the fix",
    "without saying how to fix",
    "never write the fix",
    "does not write the fix",
    "do not write the fix",
    "says what is wrong without",
];

const FILES_AN_ISSUE: &[&str] = &[
    "file an issue",
    "file a new issue",
    "file it as an issue",
    "file a follow-up issue",
    "file one with",
];

const NEVER_FILES: &[&str] = &[
    "never file",
    "never filed as a new issue",
    "do not file an issue",
    "does not file an issue",
    "never opens a new issue",
    "never in a new issue",
];

const SENDS_BACK: &[&str] = &[
    "once more",
    "one more round",
    "another round",
    "back to the author",
    "rule fix",
];

const CAPS: &[&str] = &[
    "at most one",
    "at most two",
    "only one round",
    "no more than one",
    "never a second",
    "is capped",
];

const UNCHANGED: &[&str] = &[
    "has not changed",
    "have not changed",
    "work is unchanged",
    "unchanged work",
    "unchanged since",
    "no new commit",
    "nothing has changed",
];

const ASKS_THE_AUTHOR: &[&str] = &["ask the author"];

const AUTHOR_GONE: &[&str] = &[
    "has closed",
    "has ended",
    "is closed",
    "is gone",
    "no longer running",
    "is not running",
    "has gone",
];

const WAITS_IN_BACKGROUND: &[&str] = &["run_in_background", "wait: false", "in the background"];

const FINISHES_FIRST: &[&str] = &[
    "before you end your turn",
    "before ending your turn",
    "end your turn only when",
    "do not end your turn",
    "in the foreground",
];

/// The three standards a review may judge by: the issue's `## Asked`, its done-when, the plan.
fn standards(stage: &StageText) -> Vec<(Vec<&'static str>, Cite)> {
    let mut out = Vec::new();
    for part in &stage.parts {
        let folded = Folded::of(&part.text);
        for (at, _) in folded.lower.match_indices(" against ") {
            let end = folded.lower[at..]
                .find(". ")
                .map_or(folded.lower.len(), |e| at + e);
            let sentence = &folded.lower[at..end];
            let before = folded.before(at, 40);
            if !(before.contains("judge") || before.contains("check") || before.contains("review"))
            {
                continue;
            }
            let mut set = Vec::new();
            if sentence.contains("## asked") {
                set.push("the issue's ## Asked");
            }
            if sentence.contains("done-when") || sentence.contains("done when") {
                set.push("the done-when");
            }
            if sentence.contains("the plan") {
                set.push("the plan");
            }
            if !set.is_empty() {
                out.push((
                    set,
                    Cite {
                        source: part.source.clone(),
                        line: folded.lines.get(at).copied().unwrap_or(1),
                        quote: folded.quote(at, 20),
                    },
                ));
            }
        }
    }
    out
}

fn finding(kind: Kind, stages: Vec<String>, cites: Vec<Cite>, what: &str) -> Finding {
    let at: Vec<String> = cites.iter().map(|c| c.to_string()).collect();
    let why = format!("{what}: {}", at.join(" against "));
    Finding {
        kind,
        stages,
        cites,
        why,
    }
}

/// Every conflict between `stages`, which are in the order a workflow runs them.
pub fn check(stages: &[StageText]) -> Vec<Finding> {
    let mut out = Vec::new();
    let kinds: Vec<Is> = stages.iter().map(is).collect();

    for (n, later) in stages.iter().enumerate() {
        if !matches!(kinds[n], Is::Review | Is::Arbiter) {
            continue;
        }
        let overrides: Vec<Cite> = places(later, REVIEW_OVERRIDES, &[])
            .into_iter()
            .filter(|c| c.quote.to_ascii_lowercase().contains("even "))
            .collect();
        for (m, earlier) in stages.iter().enumerate().take(n) {
            if kinds[m] != Is::PlanReview {
                continue;
            }
            let settles = places(earlier, PLAN_REVIEW_DECIDES, &[]);
            if let (Some(o), Some(s)) = (overrides.first(), settles.first()) {
                out.push(finding(
                    Kind::Reopens,
                    vec![earlier.stage.clone(), later.stage.clone()],
                    vec![s.clone(), o.clone()],
                    &format!(
                        "{} reopens what {} settled, a plan it passed",
                        later.stage, earlier.stage
                    ),
                ));
            }
        }
        let has_plan = kinds[..n]
            .iter()
            .any(|k| matches!(k, Is::Plan | Is::PlanReview));
        if has_plan
            && !said(later, REVIEW_LEAVES_THE_FIX)
            && let Some(w) = places(later, REVIEW_WRITES_THE_FIX, &[]).into_iter().next()
        {
            out.push(finding(
                Kind::Reopens,
                vec![later.stage.clone()],
                vec![w],
                &format!(
                    "{} is told to supply the fix, which the plan stage produced and the reviewer took no part in",
                    later.stage
                ),
            ));
        }
    }

    let reviews: Vec<&StageText> = stages
        .iter()
        .zip(&kinds)
        .filter(|(_, k)| **k == Is::Review)
        .map(|(s, _)| s)
        .collect();
    let judged: Vec<(&StageText, Vec<&'static str>, Cite)> = reviews
        .iter()
        .flat_map(|s| {
            standards(s)
                .into_iter()
                .map(move |(set, cite)| (*s, set, cite))
        })
        .collect();
    if let Some((first, other)) = judged.iter().find_map(|a| {
        judged
            .iter()
            .find(|b| a.1 != b.1 && a.2.source != b.2.source)
            .map(|b| (a, b))
    }) {
        out.push(finding(
            Kind::Reopens,
            vec![first.0.stage.clone(), other.0.stage.clone()],
            vec![first.2.clone(), other.2.clone()],
            &format!(
                "review is given different standards, {} and {}",
                first.1.join(" and "),
                other.1.join(" and ")
            ),
        ));
    }

    {
        let (filing, never) = (FILES_AN_ISSUE, NEVER_FILES);
        let hits: Vec<(&StageText, Cite)> = stages
            .iter()
            .flat_map(|s| {
                places(s, filing, &["never", "not ", "n't"])
                    .into_iter()
                    .map(move |c| (s, c))
            })
            .collect();
        let bans: Vec<(&StageText, Cite)> = stages
            .iter()
            .flat_map(|s| places(s, never, &[]).into_iter().map(move |c| (s, c)))
            .collect();
        if let (Some((s, a)), Some((t, b))) = (hits.first(), bans.first()) {
            let mut names = vec![s.stage.clone()];
            if t.stage != s.stage {
                names.push(t.stage.clone());
            }
            out.push(finding(
                Kind::Contradicts,
                names,
                vec![a.clone(), b.clone()],
                "one rule tells a session to file an issue and another never to",
            ));
        }
    }

    for (n, s) in stages.iter().enumerate() {
        if matches!(kinds[n], Is::Arbiter | Is::Review | Is::PlanReview)
            && !said(s, UNCHANGED)
            && !said(s, CAPS)
            && let Some(c) = places(s, SENDS_BACK, &[]).into_iter().next()
        {
            out.push(finding(
                Kind::NoExit,
                vec![s.stage.clone()],
                vec![c],
                &format!(
                    "{} sends work back with no cap and no rule for work that has not changed since the last ruling",
                    s.stage
                ),
            ));
        }
        if matches!(kinds[n], Is::PlanReview | Is::Review)
            && !said(s, AUTHOR_GONE)
            && let Some(c) = places(s, ASKS_THE_AUTHOR, &[]).into_iter().next()
        {
            out.push(finding(
                Kind::Unanswered,
                vec![s.stage.clone()],
                vec![c],
                &format!(
                    "{} says to ask the author and nowhere says what to do when the author's session has closed",
                    s.stage
                ),
            ));
        }
        if !said(s, FINISHES_FIRST)
            && let Some(c) = places(s, WAITS_IN_BACKGROUND, &[]).into_iter().next()
        {
            out.push(finding(
                Kind::Unanswered,
                vec![s.stage.clone()],
                vec![c],
                &format!(
                    "{} lets a session's work run in the background and nowhere says to finish it before the turn ends",
                    s.stage
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
#[path = "stagecheck_tests.rs"]
mod tests;
