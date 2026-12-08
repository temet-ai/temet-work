//! A host in the test's own process on every part's fake: the tracker part, runner part
//! and runtimes the test gives, and a fake code host whose writes it can read.

#![allow(dead_code)]

use codehost::FakeCodeHost;
use runner::fake::{FakeRunner, Starts};
use temet_work::config::Config;
use temet_work_core::{Host, World};

/// A host on `world` with `trackers`, `runners` running `fake`, `runtimes` and
/// `code_host`, the machine file `config` applied and `daemon_host` naming it.
#[allow(clippy::too_many_arguments)]
pub fn host_on_trackers(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    trackers: tracker::Trackers,
    mut runners: runner::Runners,
    fake: FakeRunner,
    code_host: FakeCodeHost,
) -> (Host, Starts) {
    let starts = fake.starts();
    runners.add(Box::new(fake));
    let mut code_hosts = codehost::CodeHosts::default().every(0);
    code_hosts.add(Box::new(code_host));
    let mut host = Host::new(
        world,
        vec![
            Box::new(trackers),
            Box::new(runners),
            Box::new(runtimes),
            Box::new(code_hosts),
        ],
    );
    host.set_daemon_host(daemon_host.map(String::from));
    for event in Config::parse(config).expect("config").events(host.world()) {
        host.handle(0, event).expect("config event");
    }
    (host, starts)
}
