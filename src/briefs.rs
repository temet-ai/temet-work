//! `temet-work brief print` and `brief check`: what each stage of an issue's workflow tells a
//! session, read from the instruction files of a checkout and the daemon's world, and the
//! conflicts between the stages. The gate's check of an offering reads the same texts.

use std::path::{Path, PathBuf};

use temet_work_core::stagecheck::{self, Finding};
use temet_work_core::stagetext::{Files, Parts, StageText};

/// The files of a work folder a session's runtime loads or a stage's text comes from, by folder:
/// every `.md` under each.
const WORK_FOLDERS: [&str; 3] = [".claude/rules", ".claude/agents", ".temet-work/briefs"];

/// The single files of a work folder that count, first.
const WORK_FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", ".temet/flow.toml"];

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("git did not start: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, base, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.push(rel.to_string_lossy().into_owned());
        }
    }
}

/// The work folder files at `root`, as the working tree has them, or at commit `at`.
pub fn work_files(root: &Path, at: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let mut paths: Vec<String> = Vec::new();
    match at {
        None => {
            for f in WORK_FILES {
                if root.join(f).is_file() {
                    paths.push(f.to_string());
                }
            }
            for dir in WORK_FOLDERS {
                let mut found = Vec::new();
                walk(&root.join(dir), root, &mut found);
                found.sort();
                paths.extend(found.into_iter().filter(|p| p.ends_with(".md")));
            }
        }
        Some(commit) => {
            let listed = git(root, &["ls-tree", "-r", "--name-only", commit])?;
            for f in WORK_FILES {
                if listed.lines().any(|l| l == f) {
                    paths.push(f.to_string());
                }
            }
            for dir in WORK_FOLDERS {
                let mut found: Vec<&str> = listed
                    .lines()
                    .filter(|l| l.starts_with(&format!("{dir}/")) && l.ends_with(".md"))
                    .collect();
                found.sort_unstable();
                paths.extend(found.into_iter().map(str::to_string));
            }
        }
    }
    let mut out = Vec::new();
    for path in paths {
        let text = match at {
            None => std::fs::read_to_string(root.join(&path)),
            Some(commit) => {
                git(root, &["show", &format!("{commit}:{path}")]).map_err(std::io::Error::other)
            }
        };
        if let Ok(text) = text {
            out.push((path, text));
        }
    }
    Ok(out)
}

/// The config folder's files a Claude Code session loads: `CLAUDE.md` and the rules.
pub fn config_files(dir: &Path) -> Vec<(String, String)> {
    let shown = |rel: &str| match std::env::var("HOME") {
        Ok(home) if dir.starts_with(&home) => {
            format!(
                "~/{}/{rel}",
                dir.strip_prefix(&home).unwrap_or(dir).display()
            )
        }
        _ => format!("{}/{rel}", dir.display()),
    };
    let mut paths = Vec::new();
    if dir.join("CLAUDE.md").is_file() {
        paths.push("CLAUDE.md".to_string());
    }
    let mut rules = Vec::new();
    walk(&dir.join("rules"), dir, &mut rules);
    rules.sort();
    paths.extend(rules.into_iter().filter(|p| p.ends_with(".md")));
    paths
        .into_iter()
        .filter_map(|p| Some((shown(&p), std::fs::read_to_string(dir.join(&p)).ok()?)))
        .collect()
}

/// The config folder a session on this machine loads: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
        .unwrap_or_default()
}

/// The instruction files of the checkout at `root`, at commit `at` or as the folder has them,
/// and of `config`.
pub fn files(root: &Path, at: Option<&str>, config: &Path) -> Result<Files, String> {
    Ok(Files {
        config: config_files(config),
        work: work_files(root, at)?,
    })
}

/// What reads what the stage check needs beyond the world: the instruction files of a folder,
/// and the texts TemeT builds for a stage.
pub trait StageSource: Send + Sync {
    /// The instruction files of the checkout at `folder`, and of this machine's config folder.
    fn files(&self, folder: &str) -> Result<Files, String> {
        files(Path::new(folder), None, &config_dir())
    }

    /// The parts of stage `stage` of issue `issue` of `repo` as TemeT builds them in `folder`.
    fn built(
        &self,
        repo: &str,
        issue: &str,
        folder: &str,
        stage: &str,
    ) -> Result<Vec<StageText>, String>;
}

/// `temet prompt REPO ISSUE FOLDER --stage STAGE --json`, run as a child process.
pub struct Temet;

impl StageSource for Temet {
    fn built(
        &self,
        repo: &str,
        issue: &str,
        folder: &str,
        stage: &str,
    ) -> Result<Vec<StageText>, String> {
        let out = std::process::Command::new("temet")
            .args(["prompt", repo, issue, folder, "--stage", stage, "--json"])
            .output()
            .map_err(|e| format!("temet prompt did not start: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "temet prompt {repo} {issue}: {}",
                err.lines().next().unwrap_or("no message")
            ));
        }
        temet_work_core::stagetext::from_prompt(&String::from_utf8_lossy(&out.stdout))
    }
}

/// `parts`' stages with what `source` builds for each added, and a line for each stage it
/// could not read, naming the stage.
pub fn with_built(parts: Parts, source: &dyn StageSource) -> (Vec<StageText>, Vec<String>) {
    let Some(folder) = parts.folder.as_deref().filter(|_| !parts.repo.is_empty()) else {
        return (
            parts.stages,
            vec!["every stage: the project has no repository or checkout for temet prompt".into()],
        );
    };
    let mut names: Vec<String> = parts
        .stages
        .iter()
        .map(|s| s.stage.trim_end_matches(" (arbiter)").to_string())
        .collect();
    names.dedup();
    let mut unread = Vec::new();
    let mut stages = parts.stages;
    for name in names {
        match source.built(&parts.repo, &parts.issue.key, folder, &name) {
            Ok(built) => stages = temet_work_core::stagetext::with_built(stages, built),
            Err(why) => unread.push(format!("{name}: {why}")),
        }
    }
    (stages, unread)
}

/// The stages as text: each stage under its name, each part under its source.
pub fn text(stages: &[StageText], only: Option<&str>) -> Result<String, String> {
    let shown: Vec<&StageText> = stages
        .iter()
        .filter(|s| only.is_none_or(|o| s.stage == o || s.stage.starts_with(&format!("{o} "))))
        .collect();
    if shown.is_empty() {
        let names: Vec<&str> = stages.iter().map(|s| s.stage.as_str()).collect();
        return Err(format!(
            "no stage {}; the stages are {}",
            only.unwrap_or(""),
            names.join(", ")
        ));
    }
    let mut out = String::new();
    for s in shown {
        out.push_str(&format!("==> {} <==\n\n", s.stage));
        for p in &s.parts {
            out.push_str(&format!("-- {} --\n{}\n\n", p.source, p.text.trim_end()));
        }
    }
    Ok(out)
}

/// The stages as JSON: a list of `{stage, parts: [{source, text}]}`.
pub fn json(stages: &[StageText], only: Option<&str>) -> Result<String, String> {
    let shown: Vec<&StageText> = stages
        .iter()
        .filter(|s| only.is_none_or(|o| s.stage == o || s.stage.starts_with(&format!("{o} "))))
        .collect();
    serde_json::to_string(&shown).map_err(|e| e.to_string())
}

/// The findings, each with the path and line of each side, or that there are none.
pub fn report(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "no conflicts between the stages\n".into();
    }
    let mut out = String::new();
    for f in findings {
        out.push_str(&format!(
            "{} [{}]: {}\n",
            f.kind.word(),
            f.stages.join(", "),
            f.why
        ));
    }
    out
}

/// The check of `stages`.
pub fn check(stages: &[StageText]) -> Vec<Finding> {
    stagecheck::check(stages)
}

/// What answers a `brief_parts` command with the daemon's reply text.
pub trait Daemon {
    /// Sends `command` and gives the text it answered, or why it was refused.
    fn ask(&self, command: temet_work_core::Command) -> Result<String, String>;
}

const USAGE: &str = "usage: temet-work brief ISSUE --stage STAGE [--json]\n       temet-work brief print ISSUE [--stage STAGE] [--json]\n       temet-work brief check PROJECT [--at COMMIT]";

/// The value after `flag` in `args`, and `args` without both.
fn take(args: &[String], flag: &str) -> Result<(Vec<String>, Option<String>), String> {
    let Some(at) = args.iter().position(|a| a == flag) else {
        return Ok((args.to_vec(), None));
    };
    let value = args
        .get(at + 1)
        .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?
        .clone();
    let mut rest = args.to_vec();
    rest.drain(at..=at + 1);
    Ok((rest, Some(value)))
}

/// `temet-work brief print|check ...`: the text printed. `root` is the checkout whose instruction
/// files are read, `config` the config folder, and `source` what TemeT builds.
pub fn run(
    args: &[String],
    daemon: &dyn Daemon,
    root: &Path,
    config: &Path,
    source: &dyn StageSource,
) -> Result<String, String> {
    use temet_work_core::ids::{IssueId, ProjectId};
    let (args, stage) = take(args, "--stage")?;
    let (args, at) = take(&args, "--at")?;
    let as_json = args.iter().any(|a| a == "--json");
    let args: Vec<&String> = args.iter().filter(|a| *a != "--json").collect();
    let read = |project: ProjectId, issue: Option<IssueId>, at: Option<&str>| {
        let files = files(root, at, config)?;
        let reply = daemon.ask(temet_work_core::Command::BriefParts {
            project,
            issue,
            files,
        })?;
        serde_json::from_str::<Parts>(&reply).map_err(|e| format!("the daemon's reply: {e}"))
    };
    match args.as_slice() {
        [issue] if at.is_none() && stage.is_some() => {
            daemon.ask(temet_work_core::Command::Preview {
                issue: issue.to_string(),
                stage: stage.unwrap_or_default(),
                json: as_json,
            })
        }
        [verb, issue] if *verb == "print" => {
            if at.is_some() {
                return Err(format!("brief print takes no --at\n{USAGE}"));
            }
            let id = IssueId::parse(issue)
                .ok_or_else(|| format!("{issue} is not an issue; write project#key\n{USAGE}"))?;
            let parts = read(id.project.clone(), Some(id), None)?;
            let (stages, unread) = with_built(parts, source);
            let mut out = if as_json {
                json(&stages, stage.as_deref())?
            } else {
                text(&stages, stage.as_deref())?
            };
            if !as_json {
                for why in unread {
                    out.push_str(&format!("(TemeT's own text was not read for {why})\n"));
                }
            }
            Ok(out)
        }
        [verb, project] if *verb == "check" => {
            if stage.is_some() || as_json {
                return Err(format!("brief check takes only --at\n{USAGE}"));
            }
            let parts = read(ProjectId::new(project.as_str()), None, at.as_deref())?;
            let stages = if at.is_some() {
                parts.stages
            } else {
                with_built(parts, source).0
            };
            Ok(report(&check(&stages)))
        }
        _ => Err(USAGE.into()),
    }
}
