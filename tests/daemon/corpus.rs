//! A loop agent's corpus manifest through the real parts: the Claude Code
//! harness, the runner part running the config half's script for real in
//! `sh`, and the code-host part reading the work half from a fixture git
//! repository (temet-work#385).

use std::path::Path;
use std::process::Command as Process;
use std::sync::Arc;

use codehost::CodeHosts;
use runner::{Delivery, Feed, Runner, RunnerError, Start, TerminalId};
use temet_work_core::corpus::hash_of;
use temet_work_core::records::key_of;
use temet_work_core::{Event, ObjectKey};

use super::*;

/// The fake runner, except that a script that lists the config folder runs for
/// real, on this machine.
struct Local(FakeRunner);

impl Runner for Local {
    fn id(&self) -> &'static str {
        self.0.id()
    }
    fn is_default(&self) -> bool {
        self.0.is_default()
    }
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.0.start(start)
    }
    fn exec(
        &self,
        machine: Option<&str>,
        program: &runner::Program,
    ) -> Result<String, RunnerError> {
        if !program.argv.iter().any(|a| a.contains("find -L")) {
            return self.0.exec(machine, program);
        }
        let out = Process::new(&program.argv[0])
            .args(&program.argv[1..])
            .envs(program.env.iter().cloned())
            .output()
            .map_err(|e| RunnerError::Other(e.to_string()))?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
    fn send(&self, t: &TerminalId, text: &str, idle: bool) -> Result<Delivery, RunnerError> {
        self.0.send(t, text, idle)
    }
    fn enter(&self, t: &TerminalId) -> Result<(), RunnerError> {
        self.0.enter(t)
    }
    fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
        self.0.screen(t)
    }
    fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
        self.0.stop(t)
    }
    fn feed(&self) -> Arc<dyn Feed> {
        self.0.feed()
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let at = root.join(path);
    std::fs::create_dir_all(at.parent().expect("a parent")).expect("folder");
    std::fs::write(at, text).expect("file");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Process::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Sam Vimes")
        .env("GIT_AUTHOR_EMAIL", "vimes@example.com")
        .env("GIT_COMMITTER_NAME", "Sam Vimes")
        .env("GIT_COMMITTER_EMAIL", "vimes@example.com")
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

const CLAUDE_MD: &str = "Sam Vimes writes the tests first.\n";
const RULE: &str = "Name things after the Watch.\n";
const MEMORY: &str = "- the clock is slow\n";
const SKILL: &str = "---\nname: dig\n---\nDig.\n";
const AGENTS_MD: &str = "Test data takes names from Discworld.\n";

fn entry(path: &str, text: &str) -> (String, String, u64) {
    (path.into(), hash_of(text.as_bytes()), text.len() as u64)
}

#[test]
fn an_agents_manifest_lists_the_files_its_fixture_holds() {
    let dir = test_folder("corpus");
    let _ = std::fs::remove_dir_all(&dir);
    // The account's config folder: what Claude Code loads from it, the author's
    // memory under the slug of its folder, and a file nothing loads. It has no
    // agents folder.
    let config = dir.join("claude-night");
    let slug = "-srv-worktrees-ankh-1";
    write(&config, "CLAUDE.md", CLAUDE_MD);
    write(&config, "rules/style/names.md", RULE);
    write(
        &config,
        &format!("projects/{slug}/memory/MEMORY.md"),
        MEMORY,
    );
    write(&config, "skills/dig/SKILL.md", SKILL);
    write(&config, "history.jsonl", "{}\n");
    // The project's repository, whose default branch holds AGENTS.md and no
    // .claude/rules.
    let origin = dir.join("origin");
    std::fs::create_dir_all(&origin).expect("origin");
    git(&origin, &["init", "--quiet", "-b", "main"]);
    write(&origin, "AGENTS.md", AGENTS_MD);
    write(&origin, "src/lib.rs", "// the clock\n");
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "--quiet", "-m", "The first commit"]);
    let head = git(&origin, &["rev-parse", "HEAD"]);

    let file = format!(
        "{}\n[[account]]\nid = \"night\"\nruntime = \"claude\"\nfolder = \"{}\"\n\n\
         [settings]\naccount = [\"night\"]\n",
        on_claude(),
        config.display()
    );
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("home");
    let mut runtimes = harness::Harnesses::default().with_home(&home);
    runtimes.add(Box::new(claude::harness::Claude));
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(FakeTracker {
        issues: vec![tracked("city/ankh", "1", 1)],
        ..FakeTracker::default()
    }));
    let mut runners = runner::Runners::default();
    let fake = fake_runner();
    let starts = fake.starts();
    runners.add(Box::new(Local(fake)));
    let mut code_hosts = CodeHosts::default().every(0).copies(dir.join("copies"));
    let mut fake_host = codehost::FakeCodeHost::default();
    fake_host
        .clones
        .insert("city/ankh".into(), origin.to_string_lossy().into_owned());
    code_hosts.add(Box::new(fake_host));
    let mut host = Host::new(
        world(),
        vec![
            Box::new(trackers),
            Box::new(runners),
            Box::new(runtimes),
            Box::new(code_hosts),
        ],
    );
    for event in Config::parse(&file).expect("config").events(host.world()) {
        host.handle(0, event).expect("config event");
    }
    host.handle(
        0,
        Event::ProjectFileRead {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            commit: head.clone(),
            text: None,
            briefs: Default::default(),
        },
    )
    .expect("the project file");
    host.advance(0).expect("sync");
    plan_one_check(&mut host, &starts);

    let author = &host.world().agents[&AgentId::new("author-1")];
    assert_eq!(author.base.as_deref(), Some(head.as_str()));
    let corpus = author.corpus.as_ref().expect("a manifest");
    let list = |half: &Option<temet_work_core::corpus::Half>| -> Vec<(String, String, u64)> {
        let half = half.as_ref().expect("a half");
        assert_eq!(half.why, None, "{half:?}");
        assert!(half.files.iter().all(|f| f.kept));
        half.files
            .iter()
            .map(|f| (f.path.clone(), f.sha256.clone(), f.size))
            .collect()
    };
    // Exactly what is there: no agents folder, no .claude/rules.
    assert_eq!(
        list(&corpus.config),
        vec![
            entry("CLAUDE.md", CLAUDE_MD),
            entry(&format!("projects/{slug}/memory/MEMORY.md"), MEMORY),
            entry("rules/style/names.md", RULE),
            entry("skills/dig/SKILL.md", SKILL),
        ]
    );
    assert_eq!(list(&corpus.work), vec![entry("AGENTS.md", AGENTS_MD)]);
    // The first batch holds each text once, whole, under its hash.
    let put = host.take_batch().changes.put;
    let project = temet_work_core::ids::ProjectId::new("ankh");
    for text in [CLAUDE_MD, RULE, MEMORY, SKILL, AGENTS_MD] {
        let key = ObjectKey::Text(project.clone(), key_of(&hash_of(text.as_bytes())));
        assert!(
            matches!(put.get(&key), Some(temet_work_core::Object::Text(t))
                if t.text.as_deref() == Some(text)),
            "{text:?}"
        );
    }
    // The fake runner cannot answer the account's sign-in check; nothing else
    // is wrong, and the manifest reads raised no problem.
    let problems = host.problems();
    assert!(
        problems
            .keys()
            .all(|k| !k.contains("corpus") && !k.contains("config folder")),
        "{problems:?}"
    );
}
