//! The contract every mirror service runs: the same steps against the fake in
//! this crate and against each service, on a stand-in service that holds one
//! open issue, one open milestone and one open pull request that can merge.

use temet_work_core::Commands as _;

use std::sync::Arc;

use serde_json::Value;
use temet_work_core::work::block_on;
use temet_work_core::write::{ImageContent, LabelAction, Progress, Write, Written};
use temet_work_core::{Command, Outcome, Part, World};

use crate::{After, Mirror, Mirrors, RETRY_MS, WriteContext};

/// What a service's tests supply so the contract can drive it.
pub trait Harness {
    /// The repository, `OWNER/NAME`, as the service is asked for it.
    fn repo(&self) -> String;

    /// An open issue of the repository.
    fn issue(&self) -> u64;

    /// An open milestone of the repository.
    fn milestone(&self) -> u64;

    /// An open pull request of the repository that can merge.
    fn pull(&self) -> u64;

    /// Has the stand-in make the next write and then send no answer, as a
    /// write whose answer timed out after it reached the service.
    fn lose_next_answer(&mut self);

    /// How many mutation writes reached the stand-in so far.
    fn writes(&self) -> usize;
}

/// Drives a recovered creation through dependency and workflow settlement.
pub fn issue_write(
    mirror: Arc<dyn Mirror>,
    repo: &str,
    lost: bool,
    refused: bool,
) -> Result<(), String> {
    use temet_work_core::ids::{IssueId, ProjectId};
    use temet_work_core::{Event, Host};
    let mut world = World::default();
    let project = ProjectId::new("watch");
    world.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: mirror.id().into(),
        name: repo.into(),
        code_host: None,
        repo: None,
    });
    let id = "kettle";
    let write: Write=serde_json::from_value(serde_json::json!({
        "kind":"issue","title":"feat: replace the kettle",
        "body":"Filed by session watch-1.\n## What it is for\n## What changes\n## Done when\n## Out of scope",
        "depends_on":[7,7],"workflow":{"until":"plan-review"}
    })).unwrap();
    let command = Command::Write {
        repo: repo.into(),
        id: id.into(),
        write,
        guard: Default::default(),
    };
    ensure(
        submit_command(&mut world, 1, &command)? == 1,
        "first submission",
    )?;
    ensure(
        submit_command(&mut world, 1, &command)? == 0,
        "duplicate submission",
    )?;
    let mut part = Mirrors::default();
    part.add(mirror);
    step_part(&mut part, &mut world, 1)?;
    if lost {
        step_part(&mut part, &mut world, 1 + RETRY_MS)?;
    }
    let record = &world.writes[id];
    ensure(
        record.progress == Progress::Pending,
        "creation ended the write",
    )?;
    let receipt = record.creation.as_ref().ok_or("missing receipt")?;
    let issue = IssueId::new("watch", receipt.issue.to_string());
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut host = Host::new(
        world,
        vec![Box::new(part), Box::new(ReadBack(reads.clone()))],
    );
    let mut saves = 0;
    for now in [11000, 21000, 31000, 41000, 51000] {
        let batch = host.flush(now)?.batch;
        saves += batch
            .events
            .iter()
            .filter(|(_, e)| matches!(e, Event::WorkflowSet { .. }))
            .count();
    }
    let world = host.world();
    ensure(
        saves == 1
            && world.workflows[&issue].runs
            && world.workflows[&issue].until.as_deref() == Some("plan-review"),
        "workflow save",
    )?;
    let record = &world.writes[id];
    let entry = crate::pending_entry(id, record);
    ensure(
        entry["issue"] == record.creation.as_ref().unwrap().issue && entry["url"].is_string(),
        "missing receipt in pending",
    )?;
    if refused {
        ensure(
            matches!(&record.progress,Progress::Failed{issue:Some(_),url:Some(_),why,..} if why.contains("#7")),
            "missing partial failure",
        )?;
    } else {
        ensure(
            matches!(record.progress, Progress::Done { .. }),
            "issue write incomplete",
        )?;
    }
    ensure(world.events(None, &command)?.is_empty(), "resend")?;
    ensure(host.flush(61000)?.batch.events.is_empty(), "idle events")?;
    ensure(
        reads.load(std::sync::atomic::Ordering::Relaxed) == 1,
        "read the new issue once",
    )
}

struct ReadBack(Arc<std::sync::atomic::AtomicUsize>);
impl Part for ReadBack {
    fn id(&self) -> &'static str {
        "read-back"
    }
    fn carry_out(&mut self, e: &temet_work_core::Effect, _: &World, _: u64) -> Outcome {
        let temet_work_core::Effect::ReadIssue { issue } = e else {
            return Outcome::NotMine;
        };
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Outcome::Done {
            events: vec![temet_work_core::Event::IssueSynced {
                issue: issue.clone(),
                title: "feat: replace the kettle".into(),
                milestone: None,
                labels: None,
                order: 1,
                from_outside: false,
                closed: false,
                depends_on: vec![],
            }],
            effects: vec![],
        }
    }
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

fn step_part(part: &mut Mirrors, world: &mut World, now_ms: u64) -> Result<(), String> {
    let due = part.due(world, now_ms);
    for e in &due.events {
        world.apply_at(now_ms, e);
    }
    for work in due.work {
        let note = work.wait();
        match part.settled(note, world, now_ms) {
            Outcome::Done { events, .. } => {
                for e in &events {
                    world.apply_at(now_ms, e);
                }
            }
            Outcome::NotMine => (),
            other => return Err(format!("settled gave {other:?}")),
        }
    }
    Ok(())
}

fn read_state(part: &mut Mirrors, world: &World, repo: &str) -> Result<Value, String> {
    let answer = part
        .read(
            world,
            &Command::Repo {
                repo: repo.to_string(),
            },
        )
        .ok_or_else(|| "the mirror part did not answer repo".to_string())??;
    let raw = answer.wait()?;
    serde_json::from_str(&raw).map_err(|e| format!("repo state was not JSON: {e}"))
}

fn submit_command(world: &mut World, now_ms: u64, command: &Command) -> Result<usize, String> {
    let events = world.events(None, command)?;
    for e in &events {
        world.apply_at(now_ms, e);
    }
    Ok(events.len())
}

fn submit(
    world: &mut World,
    now_ms: u64,
    repo: &str,
    id: &str,
    write: Write,
) -> Result<usize, String> {
    submit_command(
        world,
        now_ms,
        &Command::Write {
            guard: Default::default(),
            repo: repo.into(),
            id: id.into(),
            write,
        },
    )
}

struct Driver<'a> {
    part: Mirrors,
    world: World,
    harness: &'a mut dyn Harness,
    repo: String,
    now_ms: u64,
}

impl<'a> Driver<'a> {
    fn step(&mut self) -> Result<(), String> {
        step_part(&mut self.part, &mut self.world, self.now_ms)
    }

    fn state(&mut self) -> Result<Value, String> {
        read_state(&mut self.part, &self.world, &self.repo)
    }

    fn edit(&mut self, id: &str, write: Write) -> Result<Command, String> {
        use temet_work_core::version::{self, Guard, MirrorObject};
        let mut repo = self.repo.clone();
        let mut guard = Guard::default();
        if let Some(object) = MirrorObject::edited(&write) {
            let state = self.state()?;
            let (list, field, id) = match object {
                MirrorObject::Issue(number) => ("issues", "number", number),
                MirrorObject::Milestone(number) => ("milestones", "number", number),
                MirrorObject::Label(id) => ("labels", "id", id),
            };
            let record = state[list]
                .as_array()
                .into_iter()
                .flatten()
                .find(|record| record[field].as_u64() == Some(id))
                .ok_or_else(|| format!("no version for {list} {id}"))?;
            guard.expect = Some(
                serde_json::from_value(record["version"].clone())
                    .map_err(|error| error.to_string())?,
            );
            let (canonical, mark) = self
                .part
                .mirror_mark(&self.world, &repo, object)
                .ok_or("repository was not observed")?;
            repo = canonical;
            self.world.mirror_marks.insert(
                version::mirror_key(&repo, object),
                mark.ok_or("object was not observed")?,
            );
        }
        Ok(Command::Write {
            repo,
            id: id.into(),
            write,
            guard,
        })
    }

    /// Runs one write through the real [`Mirrors`] part with duplicate-id checks
    /// before and after settlement, optionally losing the first answer to verify recovery.
    fn drive_write(
        &mut self,
        id: &str,
        write: Write,
        lose_answer: bool,
        expected_mutations: usize,
    ) -> Result<Written, String> {
        let before = self.harness.writes();
        let command = self.edit(id, write)?;
        let count = submit_command(&mut self.world, self.now_ms, &command)
            .map_err(|e| format!("{id}: initial submit failed: {e}"))?;
        ensure(count == 1, &format!("{id}: expected one WriteAsked"))?;
        let mut competing = command.clone();
        if let Command::Write {
            id: competing_id,
            guard,
            ..
        } = &mut competing
            && guard.expect.is_some()
        {
            *competing_id = format!("{id}-next");
            let refused = self
                .world
                .versioned_events(None, &competing)
                .expect_err("stale edit");
            ensure(
                refused.current.is_some() && self.harness.writes() == before,
                "a stale edit was not refused before it reached the service",
            )?;
        }
        let repeat_pending = submit_command(&mut self.world, self.now_ms + 1, &command)
            .map_err(|e| format!("{id}: pending repeat failed: {e}"))?;
        ensure(
            repeat_pending == 0,
            &format!("{id}: pending repeat emitted a second WriteAsked"),
        )?;
        ensure(
            self.world.writes[id].progress == Progress::Pending,
            &format!("{id}: expected pending progress before run"),
        )?;
        if lose_answer {
            self.harness.lose_next_answer();
            self.now_ms += 10;
            self.step()?;
            ensure(
                self.world.writes[id].progress == Progress::Pending,
                &format!("{id}: should stay pending after lost answer"),
            )?;
            self.now_ms += RETRY_MS;
            self.step()?;
        } else {
            self.now_ms += 10;
            self.step()?;
        }
        let done = match &self.world.writes[id].progress {
            Progress::Done { done } => done.clone(),
            other => return Err(format!("{id}: expected Done, got {other:?}")),
        };
        ensure(
            self.harness.writes() == before + expected_mutations,
            &format!(
                "{id}: expected {} mutations, saw {}",
                expected_mutations,
                self.harness.writes() - before
            ),
        )?;
        let repeat_done = submit_command(&mut self.world, self.now_ms + 1, &command)
            .map_err(|e| format!("{id}: done repeat failed: {e}"))?;
        ensure(
            repeat_done == 0,
            &format!("{id}: done repeat emitted a WriteAsked"),
        )?;
        self.now_ms += 10;
        self.step()?;
        ensure(
            self.harness.writes() == before + expected_mutations,
            &format!("{id}: done repeat sent another mutation"),
        )?;
        ensure(
            self.world.writes[id].progress == Progress::Done { done: done.clone() },
            &format!("{id}: repeat changed terminal progress"),
        )?;
        Ok(done)
    }
}

/// Runs the contract. Returns the first step that failed, in words.
pub fn check(mirror: Arc<dyn Mirror>, harness: &mut dyn Harness) -> Result<(), String> {
    let repo = harness.repo();
    let state = block_on(mirror.state(&repo)).map_err(|f| format!("the state: {}", f.why))?;
    for key in [
        "repo",
        "url",
        "read_at_ms",
        "following",
        "default_branch",
        "branches",
        "checks",
        "milestones",
        "issues",
        "closed",
        "pulls",
        "labels",
    ] {
        ensure(state.get(key).is_some(), &format!("the state has no {key}"))?;
    }
    ensure(
        state.get("pending").is_none(),
        "the service gave pending, which is the part's",
    )?;

    let first = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
        title: "The Watch needs a new kettle".into(),
        body: "Nobby broke it.".into(),
        labels: Vec::new(),
        milestone: None,
    };
    let first_ctx = WriteContext {
        id: "direct-issue-1".into(),
        image_branch: None,
    };
    let before = harness.writes();
    let made = block_on(mirror.write(&repo, &first, &first_ctx))
        .map_err(|f| format!("a new issue: {}", f.why))?;
    let Written::Issue { issue: number, .. } = made else {
        return Err(format!("a new issue gave {made:?}"));
    };
    ensure(
        harness.writes() == before + 1,
        "a new issue reached the service more than once",
    )?;
    let state = block_on(mirror.state(&repo)).map_err(|f| format!("the state: {}", f.why))?;
    ensure(
        state["issues"]
            .as_array()
            .is_some_and(|l| l.iter().any(|i| i["number"] == number)),
        "the state after a new issue does not hold it",
    )?;

    let second = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
        title: "Who took the Watch's kettle".into(),
        body: "Not Nobby, this time.".into(),
        labels: Vec::new(),
        milestone: None,
    };
    let second_ctx = WriteContext {
        id: "direct-issue-2".into(),
        image_branch: None,
    };
    ensure(
        matches!(
            block_on(mirror.find(&repo, &second, 0, &second_ctx)),
            Ok(None)
        ),
        "an issue never made was found",
    )?;
    harness.lose_next_answer();
    match block_on(mirror.write(&repo, &second, &second_ctx)) {
        Err(f) if f.after == After::Unknown => (),
        other => return Err(format!("a write whose answer was lost gave {other:?}")),
    }
    match block_on(mirror.find(&repo, &second, 0, &second_ctx)) {
        Ok(Some(Written::Issue { issue, .. })) if issue != number => (),
        other => {
            return Err(format!(
                "the issue whose answer was lost was not found: {other:?}"
            ));
        }
    }

    let issue = harness.issue();
    let labels = Write::Labels {
        issue,
        labels: Vec::new(),
    };
    let ctx = WriteContext::default();
    match block_on(mirror.write(&repo, &labels, &ctx)) {
        Ok(Written::Labels { issue: n, .. }) if n == issue => (),
        other => return Err(format!("setting labels gave {other:?}")),
    }
    let moved = Write::Move {
        issue,
        milestone: None,
    };
    match block_on(mirror.write(&repo, &moved, &ctx)) {
        Ok(Written::Move {
            issue: n,
            milestone: None,
        }) if n == issue => (),
        other => {
            return Err(format!(
                "taking an issue out of its milestone gave {other:?}"
            ));
        }
    }

    let pull = harness.pull();
    let merge = Write::Merge {
        pull,
        method: None,
        sha: None,
    };
    let merged = match block_on(mirror.write(&repo, &merge, &ctx)) {
        Ok(m @ Written::Merge { .. }) => m,
        other => return Err(format!("a merge gave {other:?}")),
    };
    match block_on(mirror.find(&repo, &merge, 0, &ctx)) {
        Ok(Some(found)) if found == merged => (),
        other => return Err(format!("a merge made was not found as made: {other:?}")),
    }
    match block_on(mirror.write(&repo, &merge, &ctx)) {
        Err(f) if f.after == After::Refused => (),
        other => {
            return Err(format!("a second merge of one pull request gave {other:?}"));
        }
    }

    let milestone = harness.milestone();
    let mut part = Mirrors::default();
    part.add(Arc::clone(&mirror));
    let mut driver = Driver {
        part,
        world: World::default(),
        harness,
        repo,
        now_ms: 10_000,
    };
    driver.step()?;

    for lose_answer in [false, true] {
        let tag = if lose_answer { "lost" } else { "ok" };

        let title = format!("Watch parade {tag}");
        let made = driver.drive_write(
            &format!("parade-{tag}"),
            Write::Milestone {
                title: title.clone(),
                description: "Report to Vimes".into(),
                due: Some("2028-02-29".into()),
            },
            lose_answer,
            1,
        )?;
        let Written::Milestone {
            milestone: parade, ..
        } = made
        else {
            return Err(format!("unexpected milestone result {made:?}"));
        };
        let state = driver.state()?;
        ensure(
            state["milestones"].as_array().is_some_and(|ms| {
                ms.iter().any(|m| {
                    m["number"] == parade
                        && m["title"] == title
                        && m["due_on"] == "2028-02-29T00:00:00Z"
                        && m["description"] == "Report to Vimes"
                })
            }),
            "repo missing new milestone",
        )?;
        let make_name = format!("area: kettle-{tag}");
        let make_written = driver.drive_write(
            &format!("c-label-make-{tag}"),
            Write::Label {
                action: LabelAction::Make,
                name: make_name.clone(),
                label_id: None,
                new_name: None,
                color: Some("#12ab34".into()),
            },
            lose_answer,
            1,
        )?;
        let Written::Label {
            action: LabelAction::Make,
            label_id,
            name: made_name,
            color: Some(made_color),
            ..
        } = make_written
        else {
            return Err(format!("label make ({tag}) gave {make_written:?}"));
        };
        ensure(
            made_name == make_name && made_color.eq_ignore_ascii_case("#12ab34"),
            &format!("label make ({tag}) returned unexpected fields"),
        )?;
        let state = driver.state()?;
        ensure(
            state["labels"].as_array().is_some_and(|ls| {
                ls.iter()
                    .any(|l| l["id"] == label_id && l["name"] == make_name)
            }),
            &format!("repo state missing created label ({tag})"),
        )?;

        let renamed_to = format!("area: teapot-{tag}");
        let rename_written = driver.drive_write(
            &format!("c-label-rename-{tag}"),
            Write::Label {
                action: LabelAction::Rename,
                name: make_name.clone(),
                label_id: Some(label_id),
                new_name: Some(renamed_to.clone()),
                color: None,
            },
            lose_answer,
            1,
        )?;
        ensure(
            matches!(
                &rename_written,
                Written::Label {
                    action: LabelAction::Rename,
                    label_id: id,
                    name,
                    previous_name: Some(prev),
                    ..
                } if *id == label_id && *name == renamed_to && *prev == make_name
            ),
            &format!("label rename ({tag}) gave {rename_written:?}"),
        )?;
        let state = driver.state()?;
        ensure(
            state["labels"].as_array().is_some_and(|ls| {
                ls.iter()
                    .any(|l| l["id"] == label_id && l["name"] == renamed_to)
            }),
            &format!("repo state missing renamed label ({tag})"),
        )?;

        let recolour_written = driver.drive_write(
            &format!("c-label-recolour-{tag}"),
            Write::Label {
                action: LabelAction::Recolour,
                name: renamed_to.clone(),
                label_id: Some(label_id),
                new_name: None,
                color: Some("abcdef".into()),
            },
            lose_answer,
            1,
        )?;
        ensure(
            matches!(
                &recolour_written,
                Written::Label {
                    action: LabelAction::Recolour,
                    label_id: id,
                    color: Some(c),
                    ..
                } if *id == label_id && c.eq_ignore_ascii_case("#abcdef")
            ),
            &format!("label recolour ({tag}) gave {recolour_written:?}"),
        )?;
        let state = driver.state()?;
        ensure(
            state["labels"].as_array().is_some_and(|ls| {
                ls.iter().any(|l| {
                    l["id"] == label_id
                        && l["color"]
                            .as_str()
                            .is_some_and(|c| c.eq_ignore_ascii_case("#abcdef"))
                })
            }),
            &format!("repo state missing recoloured label ({tag})"),
        )?;

        let delete_written = driver.drive_write(
            &format!("c-label-delete-{tag}"),
            Write::Label {
                action: LabelAction::Delete,
                name: renamed_to.clone(),
                label_id: Some(label_id),
                new_name: None,
                color: None,
            },
            lose_answer,
            1,
        )?;
        ensure(
            matches!(
                &delete_written,
                Written::Label {
                    action: LabelAction::Delete,
                    label_id: id,
                    ..
                } if *id == label_id
            ),
            &format!("label delete ({tag}) gave {delete_written:?}"),
        )?;
        let state = driver.state()?;
        ensure(
            state["labels"]
                .as_array()
                .is_some_and(|ls| !ls.iter().any(|l| l["id"] == label_id)),
            &format!("repo state still holds deleted label ({tag})"),
        )?;

        let m_title = format!("Watch Shift {tag}");
        let m_due = if lose_answer {
            "2027-01-15"
        } else {
            "2026-12-31"
        };
        let milestone_written = driver.drive_write(
            &format!("c-milestone-edit-{tag}"),
            Write::MilestoneEdit {
                milestone,
                title: Some(m_title.clone()),
                description: Some(format!("Duty roster {tag}")),
                due_on: Some(m_due.into()),
            },
            lose_answer,
            1,
        )?;
        ensure(
            matches!(
                &milestone_written,
                Written::MilestoneEdit {
                    milestone: n,
                    title: Some(t),
                    due_on: Some(d),
                    ..
                } if *n == milestone && *t == m_title && d.starts_with(m_due)
            ),
            &format!("milestone edit ({tag}) gave {milestone_written:?}"),
        )?;
        let state = driver.state()?;
        ensure(
            state["milestones"].as_array().is_some_and(|ms| {
                ms.iter()
                    .any(|m| m["number"] == milestone && m["title"] == m_title)
            }),
            &format!("repo state missing edited milestone ({tag})"),
        )?;

        let i_title = format!("Sam Vimes's dry boots ({tag})");
        let i_body = format!("Patched sole {tag}\nRelated: #3");
        let issue_written = driver.drive_write(
            &format!("c-issue-edit-{tag}"),
            Write::IssueEdit {
                issue,
                title: Some(i_title.clone()),
                body: Some(i_body.clone()),
            },
            lose_answer,
            1,
        )?;
        ensure(
            matches!(
                &issue_written,
                Written::IssueEdit {
                    issue: n,
                    title: Some(t),
                    body: Some(b),
                    ..
                } if *n == issue && *t == i_title && *b == i_body
            ),
            &format!("issue edit ({tag}) gave {issue_written:?}"),
        )?;
        let state = driver.state()?;
        ensure(
            state["issues"].as_array().is_some_and(|is| {
                is.iter()
                    .any(|i| i["number"] == issue && i["title"] == i_title && i["body"] == i_body)
            }),
            &format!("repo state missing edited issue ({tag})"),
        )?;

        let img_before = driver.harness.writes();
        let img_id = format!("c-image-{tag}");
        let img_write = Write::Image {
            content: ImageContent::new("AQIDBA=="),
            extension: "png".into(),
            alt: Some(format!("boot {tag}")),
        };
        let count = submit(
            &mut driver.world,
            driver.now_ms,
            &driver.repo,
            &img_id,
            img_write.clone(),
        )?;
        ensure(count == 1, &format!("{img_id}: expected one WriteAsked"))?;
        ensure(
            submit(
                &mut driver.world,
                driver.now_ms + 1,
                &driver.repo,
                &img_id,
                img_write.clone(),
            )? == 0,
            &format!("{img_id}: pending repeat emitted WriteAsked"),
        )?;
        if lose_answer {
            driver.harness.lose_next_answer();
            driver.now_ms += 10;
            driver.step()?;
            ensure(
                driver.world.writes[&img_id].progress == Progress::Pending,
                &format!("{img_id}: should stay pending after lost answer"),
            )?;
            let after_lost = driver.harness.writes();
            driver.now_ms += RETRY_MS;
            driver.step()?;
            ensure(
                driver.harness.writes() == after_lost,
                &format!("{img_id}: recovery sent another image mutation"),
            )?;
        } else {
            driver.now_ms += 10;
            driver.step()?;
            ensure(
                driver.harness.writes() > img_before,
                &format!("{img_id}: expected an image mutation"),
            )?;
        }
        let img_done = match &driver.world.writes[&img_id].progress {
            Progress::Done { done } => done.clone(),
            other => return Err(format!("{img_id}: expected Done, got {other:?}")),
        };
        let Written::Image {
            branch,
            path,
            url,
            markdown,
        } = &img_done
        else {
            return Err(format!("image ({tag}) gave {img_done:?}"));
        };
        ensure(
            branch == "temet-images"
                && path.starts_with("images/")
                && path.ends_with(".png")
                && url.contains(&format!("/blob/temet-images/{path}?raw=true"))
                && markdown == &format!("![boot {tag}]({url})"),
            &format!("image ({tag}) gave unexpected metadata: {img_done:?}"),
        )?;
        let after_done = driver.harness.writes();
        ensure(
            submit(
                &mut driver.world,
                driver.now_ms + 1,
                &driver.repo,
                &img_id,
                img_write,
            )? == 0,
            &format!("{img_id}: done repeat emitted WriteAsked"),
        )?;
        driver.now_ms += 10;
        driver.step()?;
        ensure(
            driver.harness.writes() == after_done,
            &format!("{img_id}: done repeat sent another image mutation"),
        )?;
    }

    Ok(())
}

/// Checks that two reads return the same complete compact snapshot.
pub fn check_open(
    mirror: &dyn Mirror,
    repo: &str,
    expected: &crate::OpenRows,
) -> Result<(), String> {
    for name in [repo.to_string(), repo.to_ascii_uppercase()] {
        let found = block_on(mirror.open_rows(&name)).map_err(|e| e.why)?;
        ensure(
            &found == expected,
            "the compact listings or generation changed",
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn check_fake_rows() {
    use crate::{Call, Failure, IssueRow, MilestoneRow, OpenRows, RowLabel, fake::FakeMirror};

    struct Legacy;

    impl Mirror for Legacy {
        fn id(&self) -> &'static str {
            "legacy"
        }
        fn state<'a>(&'a self, _: &'a str) -> Call<'a, Value> {
            panic!("state read")
        }
        fn write<'a>(&'a self, _: &'a str, _: &'a Write, _: &'a WriteContext) -> Call<'a, Written> {
            panic!("write")
        }
        fn find<'a>(
            &'a self,
            _: &'a str,
            _: &'a Write,
            _: u64,
            _: &'a WriteContext,
        ) -> Call<'a, Option<Written>> {
            panic!("lookup")
        }
    }

    let repo = "ankh-morpork/watch";
    for error in [
        block_on(Legacy.open_rows(repo)).unwrap_err(),
        block_on(Legacy.closed_rows(repo, 3, 1)).unwrap_err(),
    ] {
        assert_eq!(error.after, After::Refused);
        assert!(error.why.contains("legacy") && error.why.contains("does not support"));
    }
    let fake = Arc::new(FakeMirror::default());
    let mut part = Mirrors::default();
    part.add(fake.clone());
    step_part(&mut part, &mut World::default(), 0).unwrap();
    assert_eq!(fake.row_reads(), (0, 0));
    assert!(
        block_on(fake.open_rows(repo))
            .unwrap_err()
            .why
            .contains("no complete")
    );
    let mut expected = OpenRows {
        generation: 1,
        issues: vec![],
        milestones: vec![],
    };
    let sync = |rows: &OpenRows| {
        fake.sync_rows(repo, Ok((rows.issues.clone(), rows.milestones.clone())))
            .unwrap()
    };
    sync(&expected);
    check_open(fake.as_ref(), repo, &expected).unwrap();
    let mut issue = IssueRow {
        number: 12,
        title: "A new kettle".into(),
        milestone: Some(3),
        labels: vec![RowLabel {
            name: "watch".into(),
            color: "#113355".into(),
        }],
        state: "open".into(),
        updated_at: Some("2026-12-01T10:00:00Z".into()),
        closed_at: None,
        mark: "kettle".into(),
    };
    expected.generation += 1;
    expected.issues.push(issue.clone());
    expected.milestones.push(MilestoneRow {
        number: 3,
        title: "Night Watch".into(),
        state: "open".into(),
        due_on: None,
        open: 1,
        closed: 0,
        updated_at: None,
        mark: "night".into(),
    });
    sync(&expected);
    sync(&expected);
    let error = Failure::new(After::Unknown, "lost the last page", None);
    assert_eq!(fake.sync_rows(repo, Err(error.clone())), Err(error.clone()));
    check_open(fake.as_ref(), repo, &expected).unwrap();
    expected.issues.clear();
    expected.milestones.clear();
    expected.generation += 1;
    sync(&expected);
    check_open(fake.as_ref(), repo, &expected).unwrap();
    assert_eq!(fake.row_reads(), (7, 0));
    assert_eq!(
        (fake.reads(), fake.pulls(), fake.finds(), fake.made().len()),
        (0, 0, 0, 0)
    );

    issue.state = "closed".into();
    issue.closed_at = Some("2026-12-02T12:00:00Z".into());
    let closed = vec![issue];
    fake.set_closed_rows(repo, 3, 100, Ok(closed.clone()));
    assert_eq!(block_on(fake.closed_rows(repo, 3, 100)), Ok(closed));
    assert_eq!(fake.row_reads(), (7, 1));
    fake.set_closed_rows(repo, 3, 100, Err(error.clone()));
    assert_eq!(block_on(fake.closed_rows(repo, 3, 100)), Err(error));
    assert_eq!(fake.row_reads(), (7, 2));
}
