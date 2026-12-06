//! The config half of a corpus manifest (temet-work#385): the instruction files
//! a runtime loads from its config folder on a machine, listed by path, SHA-256
//! and size, with their text for the files whose text is kept.
//!
//! [`script`] is the program ([`program`]): `sh -c SCRIPT`, run to its end on
//! the folder's machine with [`crate::Runner::exec_within`], as the programs in
//! [`crate::prepare`] are. It enters the folder, runs one `find -L` for each of
//! the runtime's [`Rule`]s (the same rules [`Rule::matches`] applies to the
//! code host's listing of the work half), and prints each file it found:
//!
//! | Line | Meaning |
//! |---|---|
//! | `gone` | the folder is not there; nothing else follows |
//! | `failed WHAT` | the read cannot be made, as `WHAT` says; nothing else follows |
//! | `F SHA256 SIZE PATH` | a file, `PATH` from the folder with `/` |
//! | `T BASE64` | the file's bytes, on the line after its `F` line |
//! | `-` | in place of `T`: the file takes more than the limit, so no bytes follow |
//! | `end` | the last line: the listing is whole |
//!
//! The bytes travel in base64, one line for a file, because a runner gives a
//! program's standard output as text: a file that is not UTF-8 still arrives
//! as it is, its hash is checked, and it is then listed as not kept. A path with
//! a newline in it is not listed. The script keeps to POSIX `sh` and tools on
//! Linux and macOS (`find`, `sort`, `wc`, `tr`, `cut`, `base64`, and
//! `sha256sum` or else `shasum -a 256`). An unreadable path, including one
//! whose newline prevents it being represented, fails the complete listing.
//!
//! [`read`] turns what the program printed into the [`Half`] and the texts to
//! keep, and [`done`] into the part's outcome. A text of a file is never in an
//! event, a log line, a problem or a `Debug` of anything here: the manifest
//! holds paths, hashes and sizes only, and the texts leave in
//! [`Effect::KeepTexts`], which prints keys.

use std::collections::BTreeMap;

use temet_work_core::corpus::{CorpusFile, Dir, Half, Rule, Side, Subject, Texts, hash_of, unkept};
use temet_work_core::ids::ProjectId;
use temet_work_core::records::TEXT_BYTES;
use temet_work_core::{Effect, Event, Outcome, World};

use crate::Program;

/// The longest reason a program's own `failed` line gives, in characters.
const WHY_CHARS: usize = 200;

/// `s` as one word for `sh`, in single quotes.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The program that lists the files `rules` take in `dir`, and prints the text
/// of each that takes at most [`TEXT_BYTES`].
pub fn program(dir: &Dir, rules: &[Rule]) -> Program {
    Program {
        argv: vec!["sh".into(), "-c".into(), script(dir, rules)],
        env: Vec::new(),
    }
}

/// The `sh` script of [`program`], keeping to [`TEXT_BYTES`].
pub fn script(dir: &Dir, rules: &[Rule]) -> String {
    script_limited(dir, rules, TEXT_BYTES)
}

/// The `sh` script of [`program`], printing the text of each file of at most
/// `limit` bytes and `-` for a bigger one. A folder [`Dir::Home`] names is under
/// `$HOME`.
pub fn script_limited(dir: &Dir, rules: &[Rule], limit: usize) -> String {
    let mut out = String::from("set -u\n");
    match dir {
        Dir::Path(p) => {
            let p = quote(p);
            out.push_str(&format!("[ -d {p} ] || {{ echo gone; exit 0; }}\n"));
            out.push_str(&format!(
                "cd -- {p} 2>/dev/null || {{ echo 'failed cannot enter the folder'; exit 0; }}\n"
            ));
        }
        Dir::Home(rel) => {
            let rel = quote(rel);
            out.push_str("[ -n \"${HOME:-}\" ] || { echo 'failed HOME is not set'; exit 0; }\n");
            out.push_str(&format!(
                "[ -d \"$HOME\"/{rel} ] || {{ echo gone; exit 0; }}\n"
            ));
            out.push_str(&format!(
                "cd -- \"$HOME\"/{rel} 2>/dev/null || {{ echo 'failed cannot enter the folder'; exit 0; }}\n"
            ));
        }
    }
    out.push_str(
        "if command -v sha256sum >/dev/null 2>&1; then sum='sha256sum'\n\
         elif command -v shasum >/dev/null 2>&1; then sum='shasum -a 256'\n\
         else echo 'failed neither sha256sum nor shasum is on PATH'; exit 0; fi\n\
         command -v base64 >/dev/null 2>&1 || { echo 'failed base64 is not on PATH'; exit 0; }\n",
    );
    out.push_str("files=$(\n");
    for rule in rules {
        let at = if rule.dir.is_empty() {
            ".".to_string()
        } else {
            format!("./{}", rule.dir)
        };
        let depth = if rule.deep { "" } else { " -maxdepth 1" };
        out.push_str(&format!(
            "if [ -e {0} ]; then find -L {0}{depth} -type f -name {1} 2>/dev/null || exit 1; fi\n",
            quote(&at),
            quote(&rule.name)
        ));
    }
    out.push_str(
        ") || { echo 'failed cannot list instruction files'; exit 0; }\n\
         files=$(printf '%s\\n' \"$files\" | sort -u) || { echo 'failed cannot sort instruction files'; exit 0; }\n\
         printf '%s\\n' \"$files\" | while IFS= read -r p; do\n\
         \t[ -n \"$p\" ] || continue\n",
    );
    out.push_str(&format!(
        "\tp=${{p#./}}\n\
         \t[ -f \"$p\" ] || {{ echo 'failed a listed instruction file is unavailable'; exit 0; }}\n\
         \tsize=$(wc -c < \"$p\") || {{ echo 'failed cannot size an instruction file'; exit 0; }}\n\
         \thash=$($sum < \"$p\") || {{ echo 'failed cannot hash an instruction file'; exit 0; }}\n\
         \thash=${{hash%% *}}\n\
         \tprintf 'F %s %s %s\\n' \"$hash\" \"$size\" \"$p\"\n\
         \tif [ \"$size\" -le {limit} ]; then\n\
         \t\tbody=$(base64 < \"$p\") || {{ echo 'failed cannot read an instruction file'; exit 0; }}\n\
         \t\tprintf 'T '\n\
         \t\tprintf '%s' \"$body\" | tr -d '\\n'\n\
         \t\tprintf '\\n'\n\
         \telse\n\
         \t\tprintf -- '-\\n'\n\
         \tfi\n\
         done\n\
         echo end\n"
    ));
    out
}

/// One file the program listed.
#[derive(Clone, PartialEq, Eq)]
pub struct Found {
    /// Its path from the folder, with `/`.
    pub path: String,
    /// The SHA-256 of its bytes the program printed, in hex.
    pub sha256: String,
    /// Its size in bytes, as the program printed it.
    pub size: u64,
    /// Its bytes, when the program printed them and they hash to `sha256` and
    /// are `size` long; none for a file over the limit and for bytes that do
    /// not check.
    pub text: Option<Vec<u8>>,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Found")
            .field("path", &self.path)
            .field("sha256", &self.sha256)
            .field("size", &self.size)
            .field(
                "text",
                &self.text.as_ref().map(|t| format!("{} bytes", t.len())),
            )
            .finish()
    }
}

/// Reads what the program of [`script`] printed. An error says why the listing
/// cannot be used, never quoting a file.
pub fn parse(stdout: &[u8]) -> Result<Vec<Found>, String> {
    let stdout = stdout.strip_suffix(b"\n").unwrap_or(stdout);
    if let Some(why) = stdout
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"failed "))
    {
        return Err(String::from_utf8_lossy(why)
            .chars()
            .filter(|c| !c.is_control())
            .take(WHY_CHARS)
            .collect());
    }
    let mut lines = stdout.split(|b| *b == b'\n');
    let first = lines
        .by_ref()
        .find(|l| !l.iter().all(u8::is_ascii_whitespace))
        .ok_or("it printed nothing")?;
    if first == b"gone" {
        return Err("gone".into());
    }
    let mut found = Vec::new();
    let mut header = Some(first);
    loop {
        let Some(line) = header.take().or_else(|| lines.next()) else {
            return Err("its listing ended early".into());
        };
        if line == b"end" {
            return Ok(found);
        }
        let Some(rest) = line.strip_prefix(b"F ") else {
            return Err("its output is not a listing of files".into());
        };
        let mut parts = rest.splitn(3, |b| *b == b' ');
        let (Some(sha256), Some(size), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err("a file's line in its listing is not whole".into());
        };
        let sha256 = std::str::from_utf8(sha256)
            .ok()
            .filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .ok_or("a file's hash in its listing is not a SHA-256")?
            .to_string();
        let size: u64 = std::str::from_utf8(size)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or("a file's size in its listing is not a number")?;
        let body = lines.next().ok_or("its listing ended early")?;
        // A path that is not text cannot be named; its file is left out.
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        let text = body
            .strip_prefix(b"T ")
            .and_then(unbase64)
            .filter(|t| t.len() as u64 == size && hash_of(t) == sha256);
        found.push(Found {
            path: path.to_string(),
            sha256,
            size,
            text,
        });
    }
}

/// The bytes `s`, in base64 with `=` padding, makes; none when it is not.
fn unbase64(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut bits = 0u32;
    let mut have = 0u32;
    let mut padded = false;
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padded = true;
                continue;
            }
            b' ' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        if padded {
            return None;
        }
        bits = (bits << 6) | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    // A last group that holds one character cannot be a byte.
    (have < 6).then_some(out)
}

/// What a read of a config folder gave: the half for the manifest, and the
/// texts of its kept files by path.
#[derive(Clone, PartialEq, Eq)]
pub struct Read {
    /// The half, its files in path order.
    pub half: Half,
    /// The text of each file the half lists as kept, by its path.
    pub texts: BTreeMap<String, String>,
}

impl std::fmt::Debug for Read {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Read")
            .field("half", &self.half)
            .field("texts", &self.texts.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The half `result` makes for `dir`: what the program printed, or why it could
/// not run. `place` follows the folder in a reason, as ` on mac`. A file is kept
/// when its text came and checks, is UTF-8 and takes at most `limit` bytes; any
/// other is listed with its hash and size and not kept. A folder that is not
/// there, a program that failed and a listing that cannot be read give a half
/// that lists nothing and says why.
pub fn read(dir: &Dir, place: &str, result: Result<&str, String>, limit: usize) -> Read {
    let from = dir.to_string();
    let why = |why: String| Read {
        half: Half {
            from: from.clone(),
            files: Vec::new(),
            why: Some(why),
        },
        texts: BTreeMap::new(),
    };
    let out = match result {
        Ok(out) => out,
        Err(e) => return why(format!("cannot read {dir}{place}: {e}")),
    };
    let mut found = match parse(out.as_bytes()) {
        Ok(found) => found,
        Err(e) if e == "gone" => return why(format!("{dir}{place} is not there")),
        Err(e) => return why(format!("cannot read {dir}{place}: {e}")),
    };
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let mut files = Vec::new();
    let mut texts = BTreeMap::new();
    for f in found {
        let text = f
            .text
            .filter(|_| f.size <= limit as u64)
            .and_then(|t| String::from_utf8(t).ok());
        files.push(CorpusFile {
            path: f.path.clone(),
            sha256: f.sha256,
            size: f.size,
            kept: text.is_some(),
        });
        if let Some(text) = text {
            texts.insert(f.path, text);
        }
    }
    Read {
        half: Half {
            from,
            files,
            why: None,
        },
        texts,
    }
}

/// The outcome of a read: the half as an event, and the texts of the kept
/// files `world` has no mark for ([`unkept`]) to keep under `project`, none
/// when there are none.
pub fn done(world: &World, subject: Subject, project: &ProjectId, read: Read) -> Outcome {
    let Read { half, texts } = read;
    let pairs: Vec<(String, String)> = unkept(world, project, &half.files)
        .into_iter()
        .filter_map(|f| texts.get(&f.path).map(|t| (f.key(), t.clone())))
        .collect();
    let effects = if pairs.is_empty() {
        Vec::new()
    } else {
        vec![Effect::KeepTexts {
            project: project.clone(),
            texts: Texts(pairs),
        }]
    };
    Outcome::Done {
        events: vec![Event::CorpusRead {
            subject,
            side: Side::Config,
            half,
        }],
        effects,
    }
}
