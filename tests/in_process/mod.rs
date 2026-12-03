//! A daemon's start in the test's own process, as `temet-workd --once` runs
//! it ([`temet_work::starting`]), on an event log in the test's folder: for
//! tests of what a start does with its machine file and what it loads, which
//! need neither a process nor a database of their own.

#![allow(dead_code)]

use std::path::Path;

use temet_work_core::{Event, World};

/// Writes `events` as the event log in `dir`, which a start there loads.
pub fn written(dir: &Path, events: &[Event]) {
    let (mut log, _) = jsonl::store::Log::open(&dir.join("events.jsonl")).expect("a log");
    for event in events {
        log.append(1, event).expect("logged");
    }
}

/// One round of a daemon in this process, as `temet-workd --once` runs it,
/// on the event log in `dir` and the machine file `config`, held when `hold`:
/// what `status` prints after it and the settings it names as replaced, or
/// why the start was refused.
pub fn round_here(dir: &Path, config: &str, hold: bool) -> Result<(String, Vec<String>), String> {
    // The parts' services are made in the runtime and run on it, as in the daemon.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime");
    let _in = runtime.enter();
    let log = dir.join("events.jsonl");
    let file = dir.join("config.toml");
    std::fs::write(&file, config).expect("a config");
    let parts = temet_work::parts_with(Some(&log));
    let keep = temet_work::keep(&log, temet_work_core::host::catalog(&parts))?;
    let now = temet_work::daemon::now_ms();
    let starting = temet_work::starting(&keep, &log, parts, &file, config)?;
    let (mut host, replaced) = starting.begin(true, hold, &file, now)?;
    let text = temet_work::round(&mut host, &keep, now)?;
    Ok((text, replaced))
}

/// The world a daemon starts from on the event log in `dir`.
pub fn loaded(dir: &Path) -> World {
    let (host, _) = temet_work::start(&dir.join("events.jsonl"), Vec::new()).expect("a start");
    host.world().clone()
}
