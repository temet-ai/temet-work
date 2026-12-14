use super::*;
use crate::repository_change::Detail;
use crate::{Command, Reply};

const TRIAGE: &str = "[[schedule]]\nname='triage'\non='opened'\nnumber='re:^(?P<n>[0-9]+)$'\n\
                      skill='guild:triage'\n\
                      brief='Issue {event.number} of {repo}, {match.n} and {event.milestone}.'\n";

fn say(h: &mut Host, now: u64, line: &str) -> Reply {
    let words: Vec<_> = line.split(' ').map(str::to_owned).collect();
    let verb = Verb::parse(&words, || panic!("no input")).expect(line);
    let command = Command::Schedule {
        project: watch(),
        verb,
    };
    h.schedule_command(now, None, &command)
        .expect("a schedule command")
        .expect("the host goes on")
}

fn told(h: &mut Host, now: u64, line: &str) -> String {
    match say(h, now, line) {
        Reply::Done { text } => text,
        other => panic!("{line}: {other:?}"),
    }
}

fn refused(h: &mut Host, now: u64, line: &str) -> String {
    match say(h, now, line) {
        Reply::Refused { why, .. } => why,
        other => panic!("{line}: {other:?}"),
    }
}

#[test]
fn schedule_test_previews_without_starting() {
    let runs = Runs::default();
    let hook = "[[schedule]]\nname='lamps'\non='merged'\nbranch='release/*'\nrun='light'\n";
    let echo = "[[schedule]]\nname='echo'\nafter='bells'\nissue='rota.md'\n";
    let mut h = runs.host(world(&format!("{TRIAGE}{hook}{echo}{BELL}\ndebounce='1h'")));
    h.flush(1).unwrap();
    h.take_batch();
    let kept = h.world().clone();
    for (line, parts) in [
        (
            "test triage --event opened number=12",
            [
                "this opened change starts it",
                "{match.n} is 12",
                "/guild:triage\n  Issue 12 of ankh-morpork/watch, 12 and .",
                "these have no value: event.milestone",
                "nothing keeps it waiting now",
            ]
            .as_slice(),
        ),
        (
            "test triage --event opened number=12 milestone=Snuff",
            &["12 and Snuff."],
        ),
        (
            "test triage --event opened number=late",
            &["does not start it: number late matches no pattern"],
        ),
        (
            "test triage --event closed number=12",
            &["does not start it: it starts on opened"],
        ),
        (
            "test lamps --event merged number=12",
            &["does not start it: the change has no branch"],
        ),
        (
            "test lamps --event merged number=12 branch=release/4",
            &[
                "would run the command light",
                "TEMET_WORK_EVENT_BRANCH=release/4",
            ],
        ),
        (
            "test lamps",
            &[
                "it waits for merged, branch matching release/*",
                "give --event",
            ],
        ),
        (
            "test bells",
            &[
                "its next time is 1970-01-01 06:30",
                "would run the command ring",
            ],
        ),
        (
            "test bells --event opened number=12",
            &["it does not start on opened changes"],
        ),
        (
            "test echo",
            &[
                "it runs when bells ends",
                "would open an issue from rota.md",
            ],
        ),
    ] {
        let text = told(&mut h, 2, line);
        for part in parts {
            assert!(text.contains(part), "{line}: {part:?} in {text}");
        }
        assert!(text.ends_with("nothing was started\n"), "{line}: {text}");
    }
    assert!(refused(&mut h, 2, "test gong").contains("watch has no schedule gong"));
    assert_eq!(*h.world(), kept, "a preview changes nothing");
    let batch = h.flush(2).unwrap();
    assert!(batch.batch.events.is_empty() && batch.jobs.is_empty());
    assert!(runs.take().is_empty());

    h.handle(3, Event::Held).unwrap();
    let text = told(&mut h, 3, "test triage --event opened number=12");
    assert!(text.contains("it would wait: the daemon is held"), "{text}");
    assert!(runs.take().is_empty());
}

#[test]
fn schedule_run_now_uses_the_queue() {
    let runs = Runs::default();
    let spec = format!(
        "{BELL}\ndebounce='1h'\nretries=1\n\
         [[schedule]]\nname='gong'\nevery='day'\nat='02:00'\nrun='strike'\noverlap='skip'\n\
         [[schedule]]\nname='drum'\nevery='day'\nat='03:00'\nrun='beat'\nat_most='1/h'\n{CLOSE}debounce='1h'"
    );
    let mut h = runs.host(world(&spec));
    let mut follower = runs.host(world(&spec));
    follower.set_claims(Some(Claims::default()));
    for (at, e) in h.flush(0).unwrap().batch.events {
        follower.follow(at, &e).unwrap();
    }

    let text = told(&mut h, 1, "run bells");
    let batch = h.flush(1).unwrap();
    let [run]: [Run; 1] = runs.take().try_into().expect("one start");
    let first = run.id;
    assert_eq!(text, format!("run {first} of bells is starting"));
    assert_eq!(run.input.causes, [Cause::Person]);
    assert!(run.input.payload.is_none());
    assert_eq!(
        entry(&h, "bells").next.unwrap().wake_ms,
        390 * MIN,
        "its own time stays"
    );
    for (at, e) in batch.batch.events {
        follower.follow(at, &e).unwrap();
    }
    follower.flush(1).unwrap();
    assert!(runs.take().is_empty(), "a follower starts nothing");
    assert_eq!(h.world().schedule_queues, follower.world().schedule_queues);

    for _ in 0..2 {
        let text = told(&mut h, 2, "run bells");
        assert_eq!(
            text,
            format!("one run of bells waits: run {first} has not ended")
        );
    }
    assert_eq!(
        entry(&h, "bells").waiting.as_ref().unwrap().causes,
        [Cause::Person],
        "asking twice keeps one waiter"
    );
    h.handle(3, done("bells", first, true)).unwrap();
    h.flush(3).unwrap();
    assert_eq!(runs.take().len(), 1);

    told(&mut h, 4, "run gong");
    h.flush(4).unwrap();
    let gong = runs.take().remove(0).id;
    let why = refused(&mut h, 5, "run gong");
    assert!(why.contains(&format!("run {gong} has not ended")), "{why}");

    told(&mut h, 6, "run drum");
    h.flush(6).unwrap();
    let drum = runs.take().remove(0).id;
    h.handle(7, done("drum", drum, true)).unwrap();
    let text = told(&mut h, 8, "run drum");
    assert_eq!(
        text,
        "one run of drum waits until 1970-01-01 01:00: it starts at most 1 time(s) an hour"
    );

    h.handle(9, closed("x", "12", "Lamps")).unwrap();
    h.flush(9).unwrap();
    assert!(runs.take().is_empty());
    told(&mut h, 10, "run bell");
    h.flush(10).unwrap();
    let bell = runs.take().remove(0);
    assert_eq!(
        bell.input.causes,
        [Cause::Signal("x".into()), Cause::Person]
    );
    assert_eq!(bell.lookup("event.number").as_deref(), Some("12"));

    h.handle(11, Event::Held).unwrap();
    assert!(refused(&mut h, 11, "run bell").contains("the daemon is held"));
    h.handle(12, Event::Resumed).unwrap();
    h.handle(12, change("bell", Change::Switched { off: true }))
        .unwrap();
    assert!(refused(&mut h, 12, "run bell").contains("bell is off"));
    let failed = done("bell", bell.id, false);
    h.handle(13, failed).unwrap();
    assert!(entry(&h, "bell").waiting.is_none());
    let mut absent = Host::new(world(BELL), vec![]);
    absent.flush(0).unwrap();
    let why = refused(&mut absent, 1, "run bells");
    assert!(why.contains("bells could not start"), "{why}");
    h.flush(14).unwrap();
    assert!(runs.take().is_empty());

    let mut other = Claims {
        global: true,
        ..Claims::default()
    };
    other
        .others
        .insert(crate::Stream::Project(watch()), "yard".into());
    h.set_claims(Some(other));
    let before = h.world().applied;
    assert!(refused(&mut h, 15, "run bells").contains("is worked by yard"));
    assert_eq!(h.world().applied, before);

    let mut full = world(BELL);
    full.apply(&Event::MachineSet {
        machine: crate::ids::MachineId::new(crate::world::LOCAL),
        limits: crate::machine::Limits {
            commands: Some(0),
            ..Default::default()
        },
    });
    let mut full = runs.host(full);
    full.flush(0).unwrap();
    let text = told(&mut full, 1, "run bells");
    assert!(text.starts_with("one run of bells waits: "), "{text}");
    assert!(text.contains("no free slot"), "{text}");
    full.flush(2).unwrap();
    assert!(runs.take().is_empty());
}

#[test]
fn schedule_gallery_lists_and_copies_six_entries() {
    let names = [
        "morning-cleanup",
        "morning-report",
        "docs-check",
        "triage",
        "release-notes",
        "disk-sweep",
    ];
    let starts = [
        "every weekday 05:00-07:00",
        "every weekday 07:00-09:00",
        "mon 06:00-09:00",
        "on opened",
        "on merged",
        "on low_disk",
    ];
    let skills = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/skills");
    let guide = std::fs::read_to_string(skills.join("temet-schedules/SKILL.md")).unwrap();
    let (_, example) = guide.split_once("<<'TOML'\n").unwrap();
    let (example, _) = example.split_once("TOML\n").unwrap();
    let example: String = example
        .lines()
        .map(|line| format!("{}\n", line.trim_start()))
        .collect();
    gallery::definition("lamps", &example).unwrap();
    let runs = Runs::default();
    let mut h = runs.host(world(""));
    let listed = told(&mut h, 1, "gallery");
    let lines: Vec<_> = listed.lines().collect();
    assert_eq!(lines.len(), 6, "{listed}");
    let mut whole = String::new();
    for ((name, when), line) in names.iter().zip(starts).zip(lines) {
        assert!(line.starts_with(&format!("{name}: {when}; ")), "{line}");
        let block = told(&mut h, 1, &format!("copy {name}"));
        let book = super::super::project(&block.parse().unwrap());
        assert!(book.problems.is_empty(), "{name}: {:?}", book.problems);
        let [(found, schedule)] = book.entries.iter().collect::<Vec<_>>()[..] else {
            panic!("{name} has one schedule");
        };
        assert_eq!(found, name);
        let wanted = format!("temet-work:{name}");
        assert!(
            matches!(&schedule.work.action, Action::Session { skill: Some(skill), .. } if *skill == wanted),
            "{name}: {:?}",
            schedule.work.action
        );
        assert_eq!(schedule.work.list("plugins"), ["temet-work@temet-ai"]);
        let allow: &[&str] = match *name {
            "morning-cleanup" => &["tidy"],
            "docs-check" => &["file"],
            "triage" => &["labels", "milestone"],
            _ => &[],
        };
        assert_eq!(schedule.work.list("allow"), allow, "{name}");
        let skill = skills.join(name).join("SKILL.md");
        let text = std::fs::read_to_string(&skill).unwrap();
        assert!(
            text.starts_with(&format!("---\nname: {name}\n")),
            "{skill:?}"
        );
        assert_eq!(
            schedule.work.option("model"),
            None,
            "the project's own model"
        );
        let mine = gallery::personal_block("watch", &block);
        let personal = super::super::personal(&mine.parse().unwrap()).unwrap();
        assert_eq!(personal[&watch()][*name], *schedule, "{mine}");
        whole.push_str(&block);
    }
    assert!(refused(&mut h, 1, "copy rota").contains("the gallery has no entry rota"));
    assert!(h.flush(1).unwrap().batch.events.is_empty());

    let mut h = runs.host(world(&whole));
    h.flush(1).unwrap();
    h.handle(
        2,
        notice(
            "m",
            Detail::Merged {
                number: "57".into(),
                branch: Some("release/4.1".into()),
            },
        ),
    )
    .unwrap();
    h.handle(
        3,
        notice(
            "n",
            Detail::Merged {
                number: "58".into(),
                branch: Some("issue-9".into()),
            },
        ),
    )
    .unwrap();
    h.flush(4).unwrap();
    let [run]: [Run; 1] = runs.take().try_into().expect("the release branch alone");
    assert_eq!(run.name, "release-notes");
    let text = crate::schedule_run::prompt(&run, "", "ankh-morpork/watch", "", "", "r");
    assert!(
        text.contains("Draft release 4.1 of ankh-morpork/watch, merged by pull request 57."),
        "{text}"
    );
}
