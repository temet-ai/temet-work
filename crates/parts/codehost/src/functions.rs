//! On-demand functions of one commit in a shared bare repository.

use crate::copy::Copy;
use std::collections::VecDeque;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod parse;

#[cfg(test)]
mod tests;

const MIB: usize = 1024 * 1024;
const BATCH: usize = 8 * MIB;
const MAX_OBJECTS: usize = 256;

#[derive(Debug)]
pub(crate) struct Index {
    pub files: Box<[File]>,
    bytes: usize,
}

#[derive(Debug)]
pub(crate) struct File {
    pub path: Box<str>,
    pub blob: Box<str>,
    pub size: usize,
    pub functions: Box<[Definition]>,
}

#[derive(Debug)]
pub(crate) struct Definition {
    pub name: Box<str>,
    pub start: usize,
    pub end: usize,
    pub span: Range<usize>,
    pub digest: [u8; 32],
    pub calls: Vec<Call>,
}

impl Definition {
    pub fn leaf(&self) -> &str {
        self.name.rsplit(['.', ':']).next().unwrap_or(&self.name)
    }
}

#[derive(Debug)]
pub(crate) struct Call {
    pub name: Box<str>,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
struct Entry {
    dir: PathBuf,
    commit: String,
    index: Arc<Index>,
}

#[derive(Debug)]
pub(crate) struct Cache {
    entries: VecDeque<Entry>,
    bytes: usize,
    limit: usize,
    count: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            limit: 64 * MIB,
            count: 8,
        }
    }
}

pub(crate) fn cached(
    cache: &Mutex<Cache>,
    dir: &Path,
    commit: &str,
    build: impl FnOnce(usize) -> Result<Index, String>,
) -> Result<Arc<Index>, String> {
    let lock = || {
        cache
            .lock()
            .map_err(|_| "the function index lock is poisoned")
    };
    let limit = {
        let cache = lock()?;
        if let Some(hit) = cache
            .entries
            .iter()
            .find(|e| e.dir == dir && e.commit == commit)
        {
            return Ok(Arc::clone(&hit.index));
        }
        cache.limit
    };
    let overhead = size_of::<Entry>() + size_of::<Index>() + dir.as_os_str().len() + commit.len();
    let mut index = build(limit.saturating_sub(overhead))?;
    index.bytes += overhead;
    if index.bytes > limit {
        return Err(format!("function index exceeds its {limit} byte limit"));
    }
    let index = Arc::new(index);
    let mut cache = lock()?;
    while cache.entries.len() >= cache.count || cache.bytes + index.bytes > limit {
        let Some(old) = cache.entries.pop_front() else {
            break;
        };
        cache.bytes -= old.index.bytes;
    }
    cache.bytes += index.bytes;
    cache.entries.push_back(Entry {
        dir: dir.to_owned(),
        commit: commit.to_owned(),
        index: Arc::clone(&index),
    });
    Ok(index)
}

struct Budget(usize);

impl Budget {
    fn take(&mut self, bytes: usize) -> Result<(), String> {
        self.0 = self
            .0
            .checked_sub(bytes)
            .ok_or("function index exceeds the cache byte limit")?;
        Ok(())
    }
}

struct Blob<'a> {
    path: &'a str,
    id: &'a str,
    size: usize,
}

fn blob(row: &[u8]) -> Result<Option<Blob<'_>>, String> {
    let tab = row
        .iter()
        .position(|b| *b == b'\t')
        .ok_or("missing tree path")?;
    let (meta, path) = row.split_at(tab);
    let meta = std::str::from_utf8(meta).map_err(|_| "invalid tree metadata")?;
    let mut fields = meta.split_ascii_whitespace();
    if !matches!(fields.next(), Some("100644" | "100755")) || fields.next() != Some("blob") {
        return Ok(None);
    }
    let Some(id) = fields
        .next()
        .filter(|s| s.bytes().all(|c| c.is_ascii_hexdigit()))
    else {
        return Err("invalid blob id".into());
    };
    let path = &path[1..];
    if ![b".rs".as_slice(), b".js", b".mjs"]
        .iter()
        .any(|ext| path.ends_with(ext))
    {
        return Ok(None);
    }
    let path = std::str::from_utf8(path).map_err(|_| "source path is not UTF-8")?;
    let size = fields
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("missing blob size")?;
    if size > BATCH {
        return Err(format!("a source file exceeds the {BATCH} byte limit"));
    }
    Ok(Some(Blob { path, id, size }))
}

trait Objects {
    fn listing(&self, commit: &str) -> Result<Vec<u8>, String>;
    fn read_batch(&self, ids: Vec<u8>, limit: usize) -> Result<Vec<u8>, String>;
}

impl Objects for Copy<'_> {
    fn listing(&self, commit: &str) -> Result<Vec<u8>, String> {
        self.bounded_read(&["ls-tree", "-r", "-l", "-z", commit], None, 64 * MIB)
    }

    fn read_batch(&self, ids: Vec<u8>, limit: usize) -> Result<Vec<u8>, String> {
        self.bounded_read(&["cat-file", "--batch"], Some(ids), limit)
    }
}

pub(crate) fn build(copy: &Copy<'_>, commit: &str, limit: usize) -> Result<Index, String> {
    index(copy, commit, limit).map_err(|e| format!("cannot index commit {commit}: {e}"))
}

fn index(copy: &impl Objects, commit: &str, limit: usize) -> Result<Index, String> {
    let mut files = Vec::new();
    let mut budget = Budget(limit);
    let mut parsers = parse::Parsers::new()?;
    let tree = copy.listing(commit)?;
    let mut batch = Vec::new();
    let mut size = 0;
    let mut flush = |batch: &mut Vec<Blob<'_>>, size| -> Result<(), String> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::new();
        for item in batch.iter() {
            ids.extend_from_slice(item.id.as_bytes());
            ids.push(b'\n');
        }
        let reply = copy.read_batch(ids, size + batch.len() * 96)?;
        let mut remaining = reply.as_slice();
        for item in batch.drain(..) {
            let header = format!("{} blob {}\n", item.id, item.size);
            let body = remaining
                .strip_prefix(header.as_bytes())
                .filter(|b| b.get(item.size) == Some(&b'\n'))
                .ok_or("bad object in the source batch")?;
            let source = &body[..item.size];
            remaining = &body[item.size + 1..];
            if source.contains(&0) {
                continue;
            }
            let functions = parsers.definitions(item.path, source, &mut budget)?;
            if functions.is_empty() {
                continue;
            }
            budget.take(size_of::<File>() + item.path.len() + item.id.len())?;
            files.push(File {
                path: item.path.into(),
                blob: item.id.into(),
                size: item.size,
                functions,
            });
        }
        if !remaining.is_empty() {
            return Err("trailing data after the requested blobs".into());
        }
        Ok(())
    };
    for row in tree.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let Some(item) = blob(row)? else { continue };
        if batch.len() == MAX_OBJECTS || size + item.size > BATCH {
            flush(&mut batch, size)?;
            size = 0;
        }
        size += item.size;
        batch.push(item);
    }
    flush(&mut batch, size)?;
    Ok(Index {
        files: files.into_boxed_slice(),
        bytes: limit - budget.0,
    })
}
