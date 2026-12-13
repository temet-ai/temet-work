//! The daemon's side of its health readings ([`temet_work_core::health`]): what the loop
//! counts, the `health` and `report_problem` commands, and the problems and log lines the
//! readings open and clear.

use std::time::Instant;

use temet_work_core::health::{Budgets, Health};
use temet_work_core::starts::Restarts;
use temet_work_core::{Command, Host, Reply};

/// The most characters a reported problem's line keeps.
const LINE_CHARS: usize = 300;

/// The loop's readings, and when its current stretch of work began.
#[derive(Debug, Default)]
pub struct Watch {
    health: Health,
    busy_from: Option<Instant>,
    restarts: Option<Restarts>,
    batches: u64,
    last_minute: Option<u64>,
    dirty: bool,
    computed: u64,
}

impl Watch {
    /// Readings against `budgets`.
    pub fn new(budgets: Budgets) -> Self {
        Self {
            health: Health::new(budgets),
            ..Self::default()
        }
    }

    /// Changes the budgets, as a saved machine file gives them.
    pub fn set_budgets(&mut self, budgets: Budgets) {
        if &budgets != self.health.budgets() {
            self.health.set_budgets(budgets);
        }
    }

    /// What the start records said at start, listed once the first batch has passed.
    pub fn set_restarts(&mut self, restarts: Restarts) {
        self.restarts = Some(restarts);
    }

    /// Marks the loop busy from now, after it waited.
    pub fn woke(&mut self) {
        self.busy_from = Some(Instant::now());
    }

    /// Counts the time since [`Watch::woke`] as busy, as the loop goes back to waiting.
    pub fn sleeps(&mut self, now_ms: u64) {
        if let Some(from) = self.busy_from.take() {
            let ms = u64::try_from(from.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.health.busy(now_ms, ms);
        }
    }

    /// Counts a view built since `from`.
    pub fn view_built(&mut self, now_ms: u64, from: Instant) {
        let ms = u64::try_from(from.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.health.view_built(now_ms, ms);
    }

    /// Counts a request answered, refused or not.
    pub fn answered(&mut self, now_ms: u64, command: &Command, reply: Option<&Reply>) {
        let refused = matches!(reply, Some(Reply::Refused { .. }));
        self.health.command(now_ms, command, refused);
    }

    /// Takes in a batch's events.
    pub fn events(&mut self, now_ms: u64, events: &[(u64, temet_work_core::Event)]) {
        self.health.events(now_ms, events);
    }

    /// The reply to `health` or `report_problem`; none for another command.
    pub fn answer(&mut self, now_ms: u64, host: &Host, command: &Command) -> Option<Reply> {
        match command {
            Command::Health => Some(Reply::Health {
                readings: self.health.readings(now_ms),
                work: host
                    .world()
                    .work_health()
                    .into_iter()
                    .map(|(id, item)| (id.to_string(), item))
                    .collect(),
                problems: host.problems().clone(),
            }),
            Command::ReportProblem {
                project,
                key,
                problem,
            } => Some(match report_refusal(key, problem.as_deref()) {
                Some(why) => Reply::Refused {
                    conflict: None,
                    why,
                },
                None => {
                    let line: Option<String> = problem
                        .as_ref()
                        .map(|p| p.chars().take(LINE_CHARS).collect());
                    self.health.report(now_ms, &project.0, key, line.as_deref());
                    self.dirty = true;
                    Reply::Done {
                        text: match problem {
                            Some(_) => format!("listed the problem {key} of {project}"),
                            None => format!("cleared the problem {key} of {project}"),
                        },
                    }
                }
            }),
            _ => None,
        }
    }

    /// How many times [`Watch::update`] has worked out the problems.
    pub fn computed(&self) -> u64 {
        self.computed
    }

    /// Opens and clears the problems the readings call for in `host`, logging a line for each,
    /// at most once a minute but at once after a report; from the second batch it also lists
    /// what the start records said.
    pub fn update(&mut self, now_ms: u64, host: &mut Host) {
        self.batches += 1;
        if self.batches == 2
            && let Some(restarts) = self.restarts.take()
        {
            self.health.set_restarts(restarts);
            self.dirty = true;
        }
        let minute = now_ms / 60_000;
        if !self.dirty && self.last_minute == Some(minute) {
            return;
        }
        if self.last_minute != Some(minute) {
            let current = host.world().work_problems(now_ms);
            let gone = host
                .problems()
                .keys()
                .filter(|k| {
                    k.starts_with(temet_work_core::work_health::KEY) && !current.contains_key(*k)
                })
                .cloned()
                .collect::<Vec<_>>();
            for key in gone {
                host.set_problem(&key, None);
            }
            for (key, line) in current {
                if host.problems().get(&key) != Some(&line) {
                    host.set_problem(&key, Some(line));
                }
            }
        }
        self.last_minute = Some(minute);
        self.dirty = false;
        self.computed += 1;
        let changed = self.health.update(now_ms);
        for (key, line) in changed.opened {
            eprintln!("temet-workd: warning: over budget: {key}: {line}");
            host.set_problem(&key, Some(line));
        }
        for (key, now) in changed.cleared {
            eprintln!("temet-workd: back within budget: {key}: {now}");
            host.set_problem(&key, None);
        }
    }
}

/// Why a `report_problem` is refused: its key is empty, too long or has a character other
/// than `A-Za-z0-9._/@:-`, or its line is empty.
fn report_refusal(key: &str, problem: Option<&str>) -> Option<String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._/@:-".contains(c);
    if key.is_empty() || key.chars().count() > 100 || !key.chars().all(allowed) {
        return Some(format!(
            "a problem's key is 1 to 100 of A-Za-z0-9._/@:-, not \"{key}\""
        ));
    }
    if problem.is_some_and(|p| p.trim().is_empty()) {
        return Some("a problem's line says what is wrong; leave it out to clear it".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::ids::ProjectId;

    #[test]
    fn problems_are_reported_worked_out_and_answered() {
        cases![
            a_reported_problem_is_listed_in_the_host_and_cleared_from_it,
            the_problems_are_worked_out_once_a_minute_and_at_once_after_a_report,
            a_report_with_a_bad_key_is_refused,
            the_restarts_at_start_are_listed_after_the_first_batch_so_they_are_told,
            health_answers_with_the_readings_and_the_hosts_problems,
            work_limits_change_once_per_minute_even_when_a_client_reports,
        ];
    }

    fn a_reported_problem_is_listed_in_the_host_and_cleared_from_it() {
        let mut host = Host::new(Default::default(), Vec::new());
        let mut watch = Watch::new(Budgets::default());
        let report = |problem: Option<&str>| Command::ReportProblem {
            project: ProjectId::new("ankh"),
            key: "git/mac".into(),
            problem: problem.map(str::to_string),
        };
        let reply = watch.answer(1, &host, &report(Some("120 git processes a minute")));
        assert!(matches!(reply, Some(Reply::Done { .. })), "{reply:?}");
        watch.update(1, &mut host);
        assert_eq!(
            host.problems()
                .get("client: ankh git/mac")
                .map(String::as_str),
            Some("120 git processes a minute")
        );
        watch.answer(2, &host, &report(None));
        watch.update(2, &mut host);
        assert!(host.problems().is_empty());
    }

    fn the_problems_are_worked_out_once_a_minute_and_at_once_after_a_report() {
        let mut host = Host::new(Default::default(), Vec::new());
        let mut watch = Watch::new(Budgets::default());
        for i in 0..1_000 {
            watch.update(60_000 + i, &mut host);
        }
        assert_eq!(watch.computed(), 1);
        watch.update(120_000, &mut host);
        assert_eq!(watch.computed(), 2);
        watch.answer(
            120_001,
            &host,
            &Command::ReportProblem {
                project: ProjectId::new("ankh"),
                key: "git/mac".into(),
                problem: Some("120 git processes a minute".into()),
            },
        );
        watch.update(120_002, &mut host);
        watch.update(120_003, &mut host);
        assert_eq!(watch.computed(), 3);
        assert!(host.problems().contains_key("client: ankh git/mac"));
    }

    fn a_report_with_a_bad_key_is_refused() {
        let host = Host::new(Default::default(), Vec::new());
        let mut watch = Watch::new(Budgets::default());
        let reply = watch.answer(
            1,
            &host,
            &Command::ReportProblem {
                project: ProjectId::new("ankh"),
                key: "the clock tower".into(),
                problem: Some("stopped".into()),
            },
        );
        assert!(matches!(reply, Some(Reply::Refused { .. })), "{reply:?}");
    }

    fn the_restarts_at_start_are_listed_after_the_first_batch_so_they_are_told() {
        let mut host = Host::new(Default::default(), Vec::new());
        let mut watch = Watch::new(Budgets::default());
        let text: String = (0..5u64)
            .map(|i| format!("{}\tstarted\tabc\n", 1_000 + i))
            .collect();
        watch.set_restarts(Restarts::of(&text, 2_000));
        watch.update(2_000, &mut host);
        assert!(host.problems().is_empty());
        watch.update(2_001, &mut host);
        assert!(host.problems().contains_key("health: daemon starts"));
    }

    fn work_limits_change_once_per_minute_even_when_a_client_reports() {
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};
        use temet_work_core::ids::{AgentId, GroupId, IssueId, MachineId};
        use temet_work_core::model::{Reading, Role, SessionRequests};
        use temet_work_core::{Effect, Event, Outcome, Part, World};

        #[derive(Clone, Default)]
        struct Meter {
            reading: Arc<Mutex<Option<SessionRequests>>>,
            notices: Arc<Mutex<Vec<String>>>,
        }

        impl Part for Meter {
            fn id(&self) -> &'static str {
                "meter"
            }

            fn readings(&self) -> BTreeMap<AgentId, Reading> {
                [(
                    AgentId::new("carrot"),
                    Reading {
                        context_tokens: 1,
                        context_window: None,
                        total_tokens: 1,
                        cost_cents: None,
                        requests: *self.reading.lock().unwrap(),
                    },
                )]
                .into()
            }

            fn delivers_notices(&self) -> bool {
                true
            }

            fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
                use temet_work_core::notice::Notice;
                let Effect::Notify {
                    notice: Notice::Problem { key, .. },
                } = effect
                else {
                    return Outcome::NotMine;
                };
                if key.starts_with(temet_work_core::work_health::KEY) {
                    self.notices.lock().unwrap().push(key.clone());
                }
                Outcome::done()
            }
        }

        let project = ProjectId::new("watch");
        let issue = IssueId::new("watch", "1");
        let world = World::replay(&[
            Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: "Light the lamps".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::AgentStarted {
                agent: AgentId::new("carrot"),
                group: GroupId::new("watch"),
                role: Role::Author,
                issue: Some(issue),
                machine: MachineId::new("lancre"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            },
        ])
        .0;
        let meter = Meter::default();
        let mut host = Host::new(world, vec![Box::new(meter.clone())]);
        let mut watch = Watch::new(Budgets::default());
        let problems = |host: &Host| {
            host.problems()
                .keys()
                .filter(|k| k.starts_with(temet_work_core::work_health::KEY))
                .count()
        };
        let count = || meter.notices.lock().unwrap().len();
        let sample = |hour, at_ms| {
            *meter.reading.lock().unwrap() = Some(SessionRequests {
                total: 201,
                hour: Some(hour),
                step: None,
                at_ms,
            });
        };
        host.advance(0).unwrap();
        watch.update(0, &mut host);
        sample(201, 60_000);
        host.advance(60_000).unwrap();
        watch.update(60_000, &mut host);
        assert_eq!(problems(&host), 1);
        host.advance(60_001).unwrap();
        watch.update(60_001, &mut host);
        assert_eq!(count(), 1);
        assert_eq!(watch.computed(), 2);

        sample(200, 60_002);
        host.advance(60_002).unwrap();
        let report = Command::ReportProblem {
            project,
            key: "storage".into(),
            problem: Some("full".into()),
        };
        watch.answer(60_002, &host, &report).unwrap();
        watch.update(60_002, &mut host);
        assert!(host.problems().contains_key("client: watch storage"));
        assert_eq!(problems(&host), 1);
        watch.update(119_999, &mut host);
        assert_eq!(watch.computed(), 3);
        watch.update(120_000, &mut host);
        assert_eq!(problems(&host), 0);
        host.advance(120_001).unwrap();
        assert_eq!(count(), 1);

        let old = Reply::Health {
            readings: Vec::new(),
            problems: Default::default(),
            work: Default::default(),
        };
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("\"work\""));
        assert_eq!(serde_json::from_str::<Reply>(&json).unwrap(), old);
    }

    fn health_answers_with_the_readings_and_the_hosts_problems() {
        let mut host = Host::new(Default::default(), Vec::new());
        host.set_problem("disk on mac", Some("2.0 GB free".into()));
        let mut watch = Watch::new(Budgets::default());
        let Some(Reply::Health {
            readings, problems, ..
        }) = watch.answer(1, &host, &Command::Health)
        else {
            panic!("a health reply");
        };
        assert_eq!(readings.len(), 3);
        assert!(problems.contains_key("disk on mac"));
    }
}
