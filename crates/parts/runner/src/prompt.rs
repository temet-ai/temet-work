//! Private files for the first turn of an interactive terminal.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::{Held, NotUp, Program, Start};
use temet_work_world::launch::{AgentFile, InitialInput};

#[cfg(test)]
thread_local! {
    pub(super) static CALLS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) struct Request {
    pub dir: PathBuf,
    pub identity: String,
    pub task: String,
    pub role: &'static str,
    pub input: InitialInput,
    /// Whether a resumed start continues another stage's session, and so takes this stage's
    /// definition with its message in its program.
    pub continues: bool,
}

pub(super) struct Prompt {
    path: PathBuf,
    file: File,
    linked: bool,
}

fn private(dir: &Path) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.mode() & 0o7777 != 0o700 {
        return Err(io::Error::other(
            "expected a private directory with mode 0700",
        ));
    }
    Ok(())
}

impl Prompt {
    fn create(dir: &Path, identity: &str, task: &str) -> io::Result<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        private(dir)?;
        let directory = File::open(dir)?;
        directory.lock()?;
        let path = dir.join(format!("{identity}.prompt"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let mut prompt = Self {
            path,
            file,
            linked: true,
        };
        prompt.file.lock()?;
        if prompt.file.metadata()?.uid() != dir.symlink_metadata()?.uid() {
            return Err(io::Error::other("unexpected prompt directory owner"));
        }
        #[cfg(test)]
        CALLS.with_borrow_mut(|v| v.push("write"));
        prompt.file.write_all(task.as_bytes())?;
        Ok(prompt)
    }

    pub fn read(mut self) -> io::Result<String> {
        self.file.rewind()?;
        #[cfg(test)]
        CALLS.with_borrow_mut(|v| v.push("unlink"));
        fs::remove_file(&self.path)?;
        self.linked = false;
        let mut text = String::new();
        #[cfg(test)]
        CALLS.with_borrow_mut(|v| v.push("read"));
        self.file.read_to_string(&mut text)?;
        Ok(text)
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if self.linked {
            #[cfg(test)]
            CALLS.with_borrow_mut(|v| v.push("discard"));
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(super) fn reclaim(dir: &Path) -> io::Result<()> {
    match private(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    }
    let directory = File::open(dir)?;
    directory.lock()?;
    #[cfg(test)]
    CALLS.with_borrow_mut(|v| v.push("scan"));
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "prompt")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && entry.file_type()?.is_file()
            && let Ok(file) = File::open(&path)
            && file.try_lock().is_ok()
        {
            #[cfg(test)]
            CALLS.with_borrow_mut(|v| v.push("reclaim"));
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

impl Request {
    /// Starts `start` as the agent file the request names, if any.
    pub fn define(&self, runner: &Held, start: &mut Start) -> Result<(), NotUp> {
        let Some(def) = &self.input.definition else {
            return Ok(());
        };
        resolve(runner, start, def).map_err(|why| NotUp {
            why: format!(
                "cannot load {} definition {} on {}: {why}",
                self.role,
                def.path.display(),
                start.machine.as_deref().unwrap_or("this machine")
            ),
            sent: false,
        })
    }

    pub fn prepare(self, runner: &Held, start: &mut Start) -> Result<Prompt, NotUp> {
        self.define(runner, start)?;
        let file = Prompt::create(&self.dir, &self.identity, &self.task).map_err(|e| NotUp {
            why: format!("cannot write first prompt in {}: {e}", self.dir.display()),
            sent: false,
        })?;
        start.labels.insert("first".into(), self.identity);
        Ok(file)
    }
}

const LOOKUP: &str = r#"set -eu
for file do
    if test -f "$file"; then
        test ! -L "$file" || exit 1
        awk '
            { sub(/\r$/, "") }
            NR == 1 { if ($0 != "---") exit 1; next }
            /^---[[:space:]]*$/ { if (name != "") print name; exit }
            /^name:[[:space:]]*/ { sub(/^name:[[:space:]]*/, ""); name = $0 }
        ' "$file"
        exit
    fi
    echo :checkout
done"#;

fn resolve(runner: &Held, start: &mut Start, def: &AgentFile) -> Result<(), String> {
    let mut argv = vec![
        "sh".into(),
        "-c".into(),
        LOOKUP.into(),
        "role-file".into(),
        start.cwd.join(&def.path).to_string_lossy().into_owned(),
    ];
    if let Some(root) = &def.checkout {
        argv.push(root.join(&def.path).to_string_lossy().into_owned());
    }
    let output = runner
        .exec(
            start.machine.as_deref(),
            &Program {
                argv,
                env: Vec::new(),
            },
        )
        .map_err(|e| e.to_string())?;
    let mut lines = output.lines();
    let first = lines.next();
    let fallback = first == Some(":checkout");
    let name = if fallback { lines.next() } else { first }
        .unwrap_or_default()
        .trim();
    let name = name
        .strip_prefix('"')
        .and_then(|n| n.strip_suffix('"'))
        .or_else(|| name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')))
        .unwrap_or(name);
    if name.is_empty()
        || name.starts_with('-')
        || lines.next().is_some()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err("missing file or invalid frontmatter name".into());
    }
    let mut args = def.options.clone();
    let slot = args
        .iter_mut()
        .find(|s| s.is_empty())
        .ok_or("missing agent name option")?;
    *slot = name.into();
    if fallback {
        let root = def
            .checkout
            .as_ref()
            .ok_or("no checkout for this machine")?;
        args.extend([def.add_dir.clone(), root.to_string_lossy().into_owned()]);
    }
    start.program.insert_options(args);
    Ok(())
}
