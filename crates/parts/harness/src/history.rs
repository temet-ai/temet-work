use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;
pub use temet_work_world::project_reads::{History, ProjectSession};

pub struct Roots(BTreeSet<PathBuf>);

fn normalized(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut missing = Vec::new();
    let mut current = path;
    loop {
        match current.canonicalize() {
            Ok(mut resolved) => {
                for name in missing.into_iter().rev() {
                    resolved.push(name);
                }
                return Some(resolved);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                missing.push(current.file_name()?);
                current = current.parent()?;
            }
            Err(_) => return None,
        }
    }
}

impl Roots {
    pub fn new(paths: &BTreeSet<PathBuf>) -> Self {
        Self(
            paths
                .iter()
                .filter_map(|p| normalized(p))
                .filter(|p| p.parent().is_some())
                .collect(),
        )
    }

    pub fn matches(&self, cwd: &str) -> bool {
        let path = Path::new(cwd);
        !path.components().any(|c| c == Component::ParentDir)
            && normalized(path).is_some_and(|p| self.0.iter().any(|root| p.starts_with(root)))
    }
}

impl crate::Harnesses {
    pub fn project_sessions(
        &self,
        machine: &str,
        paths: &BTreeSet<PathBuf>,
    ) -> Result<History, String> {
        let roots = Roots::new(paths);
        if roots.0.is_empty() {
            return Err("no usable project folders".into());
        }
        let mut result = History::default();
        let mut success = false;
        for adapter in &self.adapters {
            let Some(read) = adapter.project_sessions(&roots) else {
                continue;
            };
            let name = adapter.id();
            match read {
                Ok(history) => {
                    success = true;
                    result
                        .errors
                        .extend(history.errors.into_iter().map(|e| format!("{name}: {e}")));
                    for mut row in history.sessions {
                        row.machine = machine.into();
                        row.runtime = name.into();
                        result.sessions.push(row);
                    }
                }
                Err(why) => result.errors.push(format!("{name}: {why}")),
            }
        }
        if !success {
            return Err(if result.errors.is_empty() {
                "no session readers in this build".into()
            } else {
                result.errors.join(", ")
            });
        }
        result.order();
        let mut bytes = 0;
        result.sessions.retain(|s| {
            bytes += serde_json::to_vec(s).map_or(usize::MAX / 2, |v| v.len() + 1);
            bytes <= 1024 * 1024
        });
        if bytes > 1024 * 1024 {
            result.errors.push("session list truncated".into());
        }
        Ok(result)
    }
}

#[derive(Default)]
pub struct Transcript {
    pub row: ProjectSession,
    pub latest: Option<i64>,
    links: BTreeSet<String>,
    truncated: bool,
}

impl Transcript {
    pub fn prompt(&mut self, text: &str) {
        if self.row.first_prompt.is_empty() && !text.trim().is_empty() {
            let end = text.floor_char_boundary(16 * 1024);
            self.truncated |= end < text.len();
            self.row.first_prompt = text[..end].into();
        }
    }

    pub fn links(&mut self, line: &str) {
        static LINK: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
            r#"https?://[a-zA-Z0-9.-]+(?::[0-9]+)?/(?:[a-zA-Z0-9_.~-]+/)+(?:pull|merge_requests)/[0-9]+\b"#).unwrap()
        });
        for link in LINK.find_iter(line) {
            if self.links.len() >= 64 || link.len() > 2048 {
                self.truncated = true;
                break;
            }
            self.links.insert(link.as_str().to_owned());
        }
    }
}

const MAX_ENTRIES: usize = 32_768;
const FILE_LIMIT: u64 = 32 * 1024 * 1024;
const SCAN_LIMIT: u64 = 256 * 1024 * 1024;

pub fn scan(
    dir: &Path,
    depth: usize,
    prefix: &str,
    record: impl Fn(&mut Transcript, &Value) -> bool,
) -> Result<History, String> {
    let mut history = History::default();
    let mut folders = vec![(dir.to_owned(), depth)];
    let mut files = Vec::new();
    let mut entries = 0;
    let mut incomplete = false;
    'folders: while let Some((folder, level)) = folders.pop() {
        let contents = match std::fs::read_dir(&folder) {
            Ok(c) => c,
            Err(e) if folder == dir && e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(history);
            }
            Err(_) if folder == dir => return Err("cannot open session history".into()),
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        for entry in contents {
            entries += 1;
            if entries > MAX_ENTRIES {
                incomplete = true;
                break 'folders;
            }
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                incomplete = true;
                continue;
            };
            if level > 0 && kind.is_dir() {
                folders.push((entry.path(), level - 1));
            }
            if level == 0
                && kind.is_file()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|s| s.starts_with(prefix) && s.ends_with(".jsonl"))
            {
                let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
                    incomplete = true;
                    continue;
                };
                files.push((modified, entry.path()));
            }
        }
    }
    files.sort_unstable();
    let mut left = SCAN_LIMIT;
    let mut bytes = 0;
    let mut readable = false;
    for (modified, path) in files.into_iter().rev() {
        if left == 0 || bytes >= 2 * 1024 * 1024 {
            incomplete = true;
            break;
        }
        let Ok(file) = std::fs::File::open(path) else {
            incomplete = true;
            continue;
        };
        let mut reader = BufReader::new(file.take(left.min(FILE_LIMIT)));
        let mut line = Vec::new();
        let mut session = Transcript::default();
        let mut rejected = false;
        loop {
            line.clear();
            let Ok(n) = reader
                .by_ref()
                .take(4 * 1024 * 1024 + 1)
                .read_until(b'\n', &mut line)
            else {
                incomplete = true;
                break;
            };
            left -= n as u64;
            if n == 0 {
                incomplete |= reader.get_ref().limit() == 0;
                break;
            }
            if n > 4 * 1024 * 1024 {
                incomplete = true;
                break;
            }
            let Ok(value) = serde_json::from_slice(&line) else {
                continue;
            };
            readable = true;
            if !record(&mut session, &value) {
                rejected = true;
                break;
            }
        }
        if rejected || session.row.session_id.is_empty() || session.row.folder.is_empty() {
            continue;
        }
        session.row.last_active_ms = session.latest.unwrap_or_else(|| {
            modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64
        });
        session.row.pull_requests = session.links.into_iter().collect();
        incomplete |= session.truncated;
        bytes += serde_json::to_vec(&session.row)
            .map_err(|e| e.to_string())?
            .len();
        history.sessions.push(session.row);
    }
    if incomplete {
        if !readable {
            return Err("could not read session history within limits".into());
        }
        history
            .errors
            .push("session history incomplete or truncated".into());
    }
    history.order();
    Ok(history)
}

#[test]
fn project_sessions_return_summaries_from_both_runtimes() {
    use crate::{Brief, Harness, Harnesses, Program};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Reader(&'static str, &'static str, Arc<AtomicUsize>);
    impl Harness for Reader {
        fn id(&self) -> &'static str {
            self.0
        }
        fn program(&self, _: &Brief) -> Program {
            panic!("no start")
        }
        fn project_sessions(&self, roots: &Roots) -> Option<Result<History, String>> {
            self.2.fetch_add(1, Ordering::SeqCst);
            let mut history = History::default();
            for line in self.1.lines() {
                let row: ProjectSession = serde_json::from_str(line).unwrap();
                if roots.matches(&row.folder) {
                    history.sessions.push(row);
                }
            }
            Some(Ok(history))
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let mut part = Harnesses::default();
    let first = r#"{"runtime":"","machine":"","folder":"/srv/watch/yard","session_id":"12","first_prompt":"Find the lamp","pull_requests":["https://example.com/ankh/watch/pull/12"],"cost_cents":120,"last_active_ms":12}
{"runtime":"","machine":"","folder":"/srv/watch/yard","session_id":"12","first_prompt":"Earlier","pull_requests":[],"cost_cents":100,"last_active_ms":10}"#;
    let second = r#"{"runtime":"","machine":"","folder":"/srv/watch","session_id":"12","first_prompt":"Light it","pull_requests":[],"cost_cents":null,"last_active_ms":15}
{"runtime":"","machine":"","folder":"/srv/watchmen","session_id":"14","first_prompt":"Outside","pull_requests":[],"cost_cents":null,"last_active_ms":16}"#;
    part.add(Box::new(Reader("watch", first, calls.clone())));
    part.add(Box::new(Reader("guild", second, calls.clone())));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let rows = part
        .project_sessions("ankh", &["/srv/watch".into()].into())
        .unwrap()
        .sessions;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|s| s.machine == "ankh" && s.session_id == "12")
    );
    assert_eq!(rows[0].runtime, "guild");
    assert_eq!(rows[0].folder, "/srv/watch");
    assert_eq!(rows[0].first_prompt, "Light it");
    assert_eq!(rows[0].last_active_ms, 15);
    assert_eq!(rows[0].cost_cents, None);
    assert_eq!(rows[1].runtime, "watch");
    assert_eq!(rows[1].folder, "/srv/watch/yard");
    assert_eq!(rows[1].first_prompt, "Find the lamp");
    assert_eq!(rows[1].last_active_ms, 12);
    assert_eq!(rows[1].cost_cents, Some(120));
    assert_eq!(
        rows[1].pull_requests,
        ["https://example.com/ankh/watch/pull/12"]
    );
}
