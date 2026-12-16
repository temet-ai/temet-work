use super::{Copies, Copy, Point, Repo, short, text, under};
use crate::functions::{Definition, File, Index};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::ops::RangeInclusive;
use std::sync::Arc;

fn visible<'a>(index: &'a Index, hide: &'a [String]) -> impl Iterator<Item = &'a File> {
    index
        .files
        .iter()
        .filter(move |f| !hide.iter().any(|h| under(&f.path, h.trim_end_matches('/'))))
}

fn select<'a>(
    index: &'a Index,
    hide: &'a [String],
    query: &str,
    callers: bool,
) -> Result<(&'a File, &'a Definition), String> {
    let missing = || format!("no function matches {query}");
    if let Some((path, line)) = query.rsplit_once(':')
        && !path.ends_with(':')
    {
        let line = line
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("give a positive line after the file name")?;
        let file = visible(index, hide)
            .find(|f| f.path.as_ref() == path.strip_prefix("./").unwrap_or(path))
            .ok_or_else(missing)?;
        return file
            .functions
            .iter()
            .filter(|f| (f.start..=f.end).contains(&line))
            .min_by_key(|f| f.span.len())
            .map(|f| (file, f))
            .ok_or_else(missing);
    }
    let mut matches = visible(index, hide)
        .flat_map(|file| file.functions.iter().map(move |f| (file, f)))
        .filter(|(_, f)| f.name.as_ref() == query || f.leaf() == query);
    let first = matches.next().ok_or_else(missing)?;
    if !callers && let Some(second) = matches.next() {
        let mut reason =
            format!("{query} matches several functions. Give a qualified name or FILE:LINE");
        for (file, f) in [first, second].into_iter().chain(matches) {
            let _ = write!(reason, "\n{}:{} {}", file.path, f.start, f.name);
        }
        return Err(reason);
    }
    Ok(first)
}

/// A whole definition at a commit or the visible calls to its leaf name.
pub fn code(
    copies: Arc<Copies>,
    repo: Repo,
    query: String,
    callers: bool,
    at: Option<String>,
    hide: Vec<String>,
) -> Result<String, String> {
    let what = repo.what();
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&at.map_or(Point::Default, Point::Commit), &what)?;
        let index = copy.function_index(&commit)?;
        let (file, definition) = select(&index, &hide, &query, callers)
            .map_err(|e| format!("{what} at {}: {e}", short(&commit)))?;
        if callers {
            let leaf = definition.leaf();
            let mut sites = BTreeSet::new();
            for file in visible(&index, &hide) {
                for f in &file.functions {
                    for call in &f.calls {
                        if call.name.as_ref() == leaf {
                            sites.insert((&file.path, call.line, call.column, &f.name));
                        }
                    }
                }
            }
            if sites.is_empty() {
                return Ok(format!(
                    "no callers of {leaf} in {what} at {}\n",
                    short(&commit)
                ));
            }
            let mut out = String::new();
            for (path, line, column, owner) in sites {
                let _ = writeln!(out, "{path}:{line}:{column} {owner}");
            }
            return Ok(out);
        }
        let bytes = copy
            .bounded_read(&["cat-file", "blob", &file.blob], None, file.size)
            .map_err(|e| format!("cannot read {} at {}: {e}", file.path, short(&commit)))?;
        let body = bytes
            .get(definition.span.clone())
            .ok_or("source is shorter than its indexed definition")?;
        Ok(format!(
            "{}:{}-{} {} at {}\n{}\n",
            file.path,
            definition.start,
            definition.end,
            definition.name,
            short(&commit),
            String::from_utf8_lossy(body)
        ))
    })
}

/// The remote tip to compare with the default branch.
pub enum FunctionHead {
    /// A pull request number and the ref its code host gives it.
    Pull { number: String, head: String },
    /// A branch name relative to refs/heads.
    Branch(String),
}

pub(super) fn comparison(
    copy: &Copy<'_>,
    what: &str,
    tip: &FunctionHead,
) -> Result<(String, String), String> {
    let (head, description) = match tip {
        FunctionHead::Pull { number, head } => (
            copy.resolve(
                &Point::Pull {
                    number: number.clone(),
                    head: head.clone(),
                },
                what,
            )?,
            format!("pull request {number}"),
        ),
        FunctionHead::Branch(branch) => (copy.branch(branch)?, format!("branch {branch}")),
    };
    let main = copy.resolve(&Point::Default, what)?;
    let base = text(copy.read(&["merge-base", &main, &head]).map_err(|e| {
        format!("{description} of {what} shares no history with its default branch: {e}")
    })?)
    .trim()
    .to_owned();
    Ok((base, head))
}

/// A changed definition with its inclusive line ranges on each side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionChange {
    pub path: String,
    pub name: String,
    /// Absent for a new function.
    pub before: Option<RangeInclusive<usize>>,
    /// Absent for a removed function.
    pub after: Option<RangeInclusive<usize>>,
}

/// The merge base, remote tip and the functions that differ between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TouchedFunctions {
    pub base: String,
    pub head: String,
    pub changes: Vec<FunctionChange>,
}

/// Added, edited and removed definitions ordered by path and qualified name.
pub fn touched_functions(
    copies: Arc<Copies>,
    repo: &Repo,
    tip: &FunctionHead,
    hide: &[String],
) -> Result<TouchedFunctions, String> {
    repo.with(&copies, |copy| {
        let (base, head) = comparison(copy, &repo.what(), tip)?;
        changes_at(copy, base, head, hide, &mut None)
    })
}

pub(super) fn changes_at(
    copy: &Copy<'_>,
    base: String,
    head: String,
    hide: &[String],
    files: &mut Option<Vec<String>>,
) -> Result<TouchedFunctions, String> {
    let paths = copy.bounded_read(
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            &base,
            &head,
            "--",
        ],
        None,
        64 * 1024 * 1024,
    )?;
    let paths = paths.split(|b| *b == 0).collect::<BTreeSet<_>>();
    if hide.is_empty() {
        *files = Some(temet_work_world::history::names(
            paths
                .iter()
                .filter(|p| !p.is_empty())
                .filter_map(|p| std::str::from_utf8(p).ok().map(str::to_owned)),
        ));
    }
    let before = copy.function_index(&base)?;
    let after = copy.function_index(&head)?;
    let mut groups = BTreeMap::new();
    for (side, index) in [&before, &after].into_iter().enumerate() {
        for file in visible(index, hide).filter(|f| paths.contains(f.path.as_bytes())) {
            for f in &file.functions {
                let pair = groups
                    .entry((&file.path, &f.name))
                    .or_insert_with(|| [Vec::new(), Vec::new()]);
                pair[side].push(f);
            }
        }
    }
    let mut changes = Vec::new();
    for ((path, name), [left, right]) in groups {
        let mut same = BTreeMap::<_, VecDeque<_>>::new();
        for (i, f) in right.iter().enumerate() {
            same.entry(f.digest).or_default().push_back(i);
        }
        let mut matched = vec![false; right.len()];
        let mut old = Vec::new();
        for f in left {
            if let Some(i) = same.get_mut(&f.digest).and_then(VecDeque::pop_front) {
                matched[i] = true;
            } else {
                old.push(f)
            }
        }
        let mut new = right
            .into_iter()
            .zip(matched)
            .filter_map(|(f, unchanged)| (!unchanged).then_some(f));
        let mut old = old.into_iter();
        let range = |f: &Definition| f.start..=f.end;
        loop {
            let before = old.next().map(range);
            let after = new.next().map(range);
            if before.is_none() && after.is_none() {
                break;
            }
            changes.push(FunctionChange {
                path: path.to_string(),
                name: name.to_string(),
                before,
                after,
            });
        }
    }
    Ok(TouchedFunctions {
        base,
        head,
        changes,
    })
}
