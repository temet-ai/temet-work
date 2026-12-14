//! A project whose schedule reports on issue 12, the comments its tracker keeps, and runs
//! of the schedule driven to their end.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use temet_work_core::ids::ProjectId;
use temet_work_core::schedule::{Cause, Change, ResultOfRun};
pub use temet_work_core::schedule_report::fake::Bells;
use temet_work_core::schedule_report::fake::{begin, changed, end};
use temet_work_core::schedule_report::{FakeThreads, TextOf, has_line};
use temet_work_core::{Event, Host, Part};
use tracker::{FakeTracker, TrackedIssue, Trackers};

/// The comments, and the calls made for them.
pub type Threads = Arc<Mutex<FakeThreads>>;

const REPO: &str = "ankh-morpork/watch";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

/// The project and its schedule `bell`.
pub fn project() -> [Event; 2] {
    let bell = "[[schedule]]\nname='bell'\non='closed'\nrun='ring'\noverlap='allow'\nretries=0\n\
                report_on='issue:12'";
    [
        Event::ProjectAdded {
            project: watch(),
            tracker: "fake".into(),
            name: REPO.into(),
            code_host: None,
            repo: None,
        },
        Event::ProjectFileRead {
            project: watch(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: BTreeMap::from([(temet_work_core::flow::FILE.into(), bell.into())]),
        },
    ]
}

/// The tracker part over `threads`, with `texts` to read a report from.
pub fn desk(threads: &Threads, texts: TextOf) -> Box<dyn Part> {
    let mut fake = FakeTracker {
        threads: Arc::clone(threads),
        ..FakeTracker::default()
    };
    fake.issues.push((
        REPO.into(),
        TrackedIssue {
            meta: None,
            key: "12".into(),
            title: "Light the lamps".into(),
            body: String::new(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
    ));
    let mut part = Trackers::default();
    part.add(Box::new(fake));
    part.schedule_texts(texts);
    Box::new(part)
}

/// Runs `bell` to its end, and gives the line its report's comment carries.
pub fn ran(h: &mut Host, at: u64) -> String {
    let cause = Cause::Signal(format!("yard-{at}"));
    h.handle(at, changed(&watch(), "bell", Change::Triggered { cause }))
        .unwrap();
    let e = begin(h, &watch(), "bell", at).unwrap();
    let e = end(h, e, ResultOfRun::Passed, at).unwrap();
    format!("<!-- temet-work:run {} -->", e.id)
}

/// The calls made since the last look.
pub fn calls(threads: &Threads) -> Vec<&'static str> {
    std::mem::take(&mut threads.lock().unwrap().calls)
}

/// Whether there is one comment, and it holds the report of the run `line` names.
pub fn holds(threads: &Threads, line: &str) -> bool {
    matches!(&threads.lock().unwrap().kept[..],
        [(_, _, one)] if has_line(&one.text, line) && one.text.contains("The run passed."))
}
