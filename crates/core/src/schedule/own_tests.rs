use super::{DAY, closed, entry, watch, world};
use crate::ids::{IssueId, MilestoneId, ProjectId};
use crate::milestone_run::{Action as Move, RunState};
use crate::schedule::{Action, Change, Draft, ResultOfRun, project};
use crate::schedule_issue::{Answer, Ask, Last, Seen, Step};
use crate::schedule_milestone::OpenIssues;
use crate::schedule_run::{Execution, Phase};
use crate::{Due, Effect, Event, Host, Note, Outcome, Part, Work, World};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// What becomes of the next create.
pub(crate) enum Lose {
    /// The issue is made and the answer lost.
    Made,
    /// The answer is lost and no issue was made.
    Unmade,
    /// The tracker says no.
    Refused,
}

/// What [`Desk`] was asked, and how it answers.
#[derive(Default)]
pub(crate) struct Book {
    pub drafts: Vec<Draft>,
    /// The issues its tracker has open.
    pub open: BTreeSet<String>,
    pub looks: usize,
    /// The time the last marked issue was looked for from.
    pub since: Option<u64>,
    pub lose: Option<Lose>,
    /// Why the state of an issue cannot be read.
    pub unread: Option<String>,
    /// Runs and agents asked for on a machine.
    pub starts: usize,
    /// Whether an ordinary read is due.
    pub sync: bool,
    /// How many times the whole tracker was read.
    pub reads: usize,
    /// The open issues of each milestone, as the next read finds them; none when it fails.
    pub counts: Option<BTreeMap<MilestoneId, usize>>,
}

/// A tracker part whose work ends in place.
#[derive(Clone, Default)]
pub(crate) struct Desk {
    pub book: Arc<Mutex<Book>>,
    read: BTreeMap<ProjectId, OpenIssues>,
    tried: BTreeMap<ProjectId, u64>,
}

struct Told(Execution, Answer);

impl Desk {
    pub fn look<T>(&self, f: impl FnOnce(&mut Book) -> T) -> T {
        f(&mut self.book.lock().unwrap())
    }

    fn answer(&self, e: Execution, (events, ask): Step) -> Outcome {
        let Some(ask) = ask else {
            return Outcome::Done {
                events,
                effects: vec![],
            };
        };
        let desk = self.clone();
        let work = Work::blocking(move || Told(e, desk.look(|b| b.asked(ask))));
        Outcome::Later { events, work }
    }

    /// Reads the whole tracker, as a sync that began at `at` does.
    pub fn sync(&mut self, p: &ProjectId, at: u64) {
        let found = self.look(|b| {
            b.reads += 1;
            b.counts.clone()
        });
        if let Some(counts) = found {
            let read = OpenIssues {
                started_ms: at,
                counts,
            };
            self.read.insert(p.clone(), read);
        }
    }
}

impl Book {
    fn asked(&mut self, ask: Ask) -> Answer {
        match ask {
            Ask::Create(draft) => {
                let lose = self.lose.take();
                if matches!(lose, Some(Lose::Refused)) {
                    return Answer::Refused("no such label".into());
                }
                self.drafts.push(draft);
                let key = self.drafts.len().to_string();
                if !matches!(lose, Some(Lose::Unmade)) {
                    self.open.insert(key.clone());
                }
                if lose.is_some() {
                    return Answer::Lost("the clacks broke".into());
                }
                Answer::Created {
                    key,
                    left_out: vec![],
                }
            }
            Ask::Look { last, changes } => {
                self.looks += 1;
                if let Some(Last::Marked { since_ms, .. }) = &last {
                    self.since = Some(*since_ms);
                }
                let seen = match (&self.unread, &last) {
                    (Some(why), _) => Seen::Unknown(why.clone()),
                    (_, None) => Seen::Nothing,
                    (_, Some(Last::Key(k))) if self.open.contains(k) => Seen::Open(k.clone()),
                    (_, Some(Last::Key(k))) => Seen::Closed(k.clone()),
                    (_, Some(Last::Marked { marker, .. })) => self
                        .drafts
                        .iter()
                        .zip(1..)
                        .map(|(d, n)| (d.body.contains(marker.as_str()), n.to_string()))
                        .find(|(has, key)| *has && self.open.contains(key))
                        .map_or(Seen::Absent, |(_, key)| Seen::Open(key)),
                };
                Answer::Looked {
                    last,
                    seen,
                    changes: Ok(changes.map_or_else(String::new, |_| "a lamp was lit".into())),
                }
            }
        }
    }
}

impl Part for Desk {
    fn id(&self) -> &'static str {
        "desk"
    }
    fn open_issues(&self, project: &ProjectId) -> Option<&OpenIssues> {
        self.read.get(project)
    }
    fn due(&mut self, world: &World, now: u64) -> Due {
        if self.look(|b| std::mem::take(&mut b.sync)) {
            let projects: Vec<_> = world.projects.keys().cloned().collect();
            projects.iter().for_each(|p| self.sync(p, now));
        }
        for (p, at) in &world.reads_wanted {
            if self.tried.get(p).is_none_or(|tried| tried < at) {
                self.tried.insert(p.clone(), now);
                self.sync(p, now);
            }
        }
        Due::nothing()
    }
    fn carry_out(&mut self, effect: &Effect, world: &World, now: u64) -> Outcome {
        match effect {
            Effect::RunSchedule { project, run } if matches!(run.work.action, Action::Open(_)) => {
                let e = world.own_run(project, run, now).unwrap();
                let (mut events, ask) = world.look_for_issue(&e, now);
                events.insert(0, e.event());
                self.answer(e, (events, ask))
            }
            Effect::RunSchedule { .. } | Effect::StartAgent { .. } | Effect::Run { .. } => {
                self.look(|b| b.starts += 1);
                Outcome::done()
            }
            _ => Outcome::NotMine,
        }
    }
    fn settled(&mut self, note: Note, world: &World, now: u64) -> Outcome {
        let Told(e, answer) = *note.downcast::<Told>().unwrap_or_else(|_| panic!("a note"));
        let step = world.issue_answered(&world.schedule_runs[&e.key()], answer, now);
        self.answer(e, step)
    }
}

fn listed(title: &str, number: u64) -> Event {
    Event::MilestoneSynced {
        project: watch(),
        milestone: MilestoneId::new(title),
        due: None,
        number: Some(number),
        open: true,
    }
}

fn last(h: &Host, name: &str) -> Execution {
    let mut runs = h.world().schedule_runs.values();
    runs.rfind(|e| e.run.name == name).expect("a run").clone()
}

const ROTA: &str = r#"
[[schedule]]
name = "rota"
on = "closed"
milestone = 're:^Night Watch (?P<watch>[0-9]+)$'

[schedule.issue]
title = "Relieve watch {match.watch} of {repo}"
body = """
Issue {event.number} closed on {date}. Keep {this word} as it is.

{changes}"""
labels = ["rota", "watch {match.watch}", "rota"]
milestone = "Night Watch {match.watch}"
"#;

#[test]
fn issue_schedules_create_once_until_the_tracker_closes_the_last_issue() {
    let desk = Desk::default();
    let mut w = world(ROTA);
    w.apply(&listed("Night Watch 2", 7));
    let host = |w: World| Host::new(w, vec![Box::new(desk.clone())]);
    let mut h = host(w);
    h.flush(DAY).unwrap();
    let ring = |h: &mut Host, at: u64, watch: &str| {
        let id = format!("bell {at}");
        h.handle(at, closed(&id, "12", &format!("Night Watch {watch}")))
            .unwrap();
        h.flush(at).unwrap();
        last(h, "rota")
    };
    let first = ring(&mut h, DAY + 1, "2");
    let body = format!(
        "Issue 12 closed on 1970-01-02. Keep {{this word}} as it is.\n\na lamp was lit\n\n{}",
        first.marker()
    );
    let draft = desk.look(|b| b.drafts.clone());
    assert_eq!(draft.len(), 1);
    assert_eq!(draft[0].title, "Relieve watch 2 of ankh-morpork/watch");
    assert_eq!(draft[0].body, body);
    assert_eq!(draft[0].labels, ["rota", "watch 2"]);
    let milestone = draft[0].milestone.as_ref().unwrap();
    assert_eq!(
        (milestone.title.as_str(), milestone.number),
        ("Night Watch 2", Some(7))
    );
    assert_eq!(first.result, Some(ResultOfRun::Passed));
    assert_eq!(first.note.as_deref(), Some("opened watch#1"));
    assert_eq!(first.made.as_ref().unwrap().links[0].place.key, "1");
    assert!(!first.looking && first.cleaned && !first.holds_slot());
    assert!(h.world().requests.is_empty() && h.world().grants.is_empty());

    let mut finished = h.world().clone();
    let mut issue = Event::IssueSynced {
        labels: None,
        issue: IssueId::new("watch", "1"),
        title: "Relieve watch 2".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    finished.apply(&issue);
    let id = IssueId::new("watch", "1");
    finished.issues.get_mut(&id).unwrap().stage = crate::model::Stage::Done;
    let mut h = host(finished);
    let skipped = ring(&mut h, DAY + 2, "2");
    let why = "watch#1, the last issue it opened, is still open";
    assert_eq!(
        skipped.result,
        Some(ResultOfRun::Skipped(why.to_string().into()))
    );
    assert!(skipped.summary().contains(why) && skipped.phase == Phase::Ended);
    assert_eq!(entry(&h, "rota").problem, None);

    desk.look(|b| b.unread = Some("the clacks is down".into()));
    let unread = ring(&mut h, DAY + 3, "2");
    assert!(
        matches!(&unread.result, Some(ResultOfRun::Failed(why)) if why.text().contains("clacks"))
    );
    assert_eq!(desk.look(|b| (b.drafts.len(), b.looks)), (1, 3));

    desk.look(|b| {
        b.unread = None;
        b.open.clear();
    });
    let second = ring(&mut h, DAY + 4, "2");
    assert_eq!(second.note.as_deref(), Some("opened watch#2"));
    assert_eq!(second.window.after, first.window.through);
    desk.look(|b| b.open = ["1".to_owned()].into());
    let missing = ring(&mut h, DAY + 5, "9");
    assert!(matches!(&missing.result, Some(ResultOfRun::Failed(why))
            if why.text() == "no open milestone Night Watch 9"));
    assert_eq!(desk.look(|b| (b.drafts.len(), b.looks)), (2, 4));
    desk.look(|b| b.open = ["2".to_owned()].into());
    let reopened = ring(&mut h, DAY + 6, "2");
    assert!(matches!(reopened.result, Some(ResultOfRun::Skipped(_))));
    assert_eq!(desk.look(|b| (b.drafts.len(), b.starts)), (2, 0));

    if let Event::IssueSynced { closed, .. } = &mut issue {
        *closed = true;
    }
    h.handle(DAY + 7, issue).unwrap();
    assert!(h.flush(DAY + 7).unwrap().batch.events.len() <= 1);
    assert_eq!(desk.look(|b| b.looks), 5, "a sync asks nothing");
    own_tables_are_checked_when_read();
}

fn own_tables_are_checked_when_read() {
    let read = |text: &str| {
        let source = format!("[[schedule]]\nname='rota'\n{text}");
        let mut book = project(&source.parse().unwrap());
        match book.entries.remove("rota") {
            Some(schedule) => Ok(schedule.work),
            None => Err(book.problems.remove(0)),
        }
    };
    for (text, why) in [
        ("every='hour'\nissue={body='x'}", "issue needs a title"),
        (
            "every='hour'\nissue={title='x',labels='y'}",
            "labels needs a list",
        ),
        (
            "every='hour'\nissue={title='x',milestone=0}",
            "positive number",
        ),
        (
            "every='hour'\nissue={title='x',owner='y'}",
            "unknown issue key owner",
        ),
        (
            "every='hour'\nissue={title='{event.number}'}",
            "cannot fill {event.number}",
        ),
        (
            "every='hour'\nissue={title='{changes}'}",
            "cannot fill {changes}",
        ),
        (
            "on='closed'\nnumber='re:(?P<n>.*)'\nissue={title='{match.m}'}",
            "cannot fill {match.m}",
        ),
        ("every='hour'\nrun='ring'\nissue={title='x'}", "run cannot"),
        (
            "every='hour'\nissue={title='x'}\nmilestone={run='y'}",
            "one of issue",
        ),
        (
            "every='hour'\nissue={title='x'}\nmachine='m'",
            "inapplicable",
        ),
        (
            "every='hour'\nmilestone={until='plan'}",
            "needs run or pause",
        ),
        (
            "every='hour'\nmilestone={run='x',pause='y'}",
            "needs run or pause",
        ),
        (
            "every='hour'\nmilestone={pause='x',until='plan'}",
            "until goes with run",
        ),
        ("every='hour'\nmilestone={run=''}", "milestone.run needs"),
        ("every='hour'\nmilestone={run=0}", "milestone.run needs"),
        ("every='hour'\nmilestone={run='re:('}", "milestone.run"),
        (
            "every='hour'\nmilestone={run='x',when='y'}",
            "unknown milestone key when",
        ),
    ] {
        let said = read(text).expect_err(text);
        assert!(said.contains(why), "{text}: {said}");
    }
    let kept = "every='hour'\nreport_on='issue:3'\nkeep=4\nissue={title='x',milestone=7}";
    let work = read(kept).unwrap();
    assert_eq!(
        (work.option("report_on"), work.keep()),
        (Some("issue:3"), 4)
    );
    assert!(
        matches!(&work.action, Action::Open(t) if t.milestone.as_deref() == Some("7")),
        "{work:?}"
    );
    for old in [
        "every='hour'\nissue='rota.md'\nmilestone=4",
        "on='closed'\nworkflow='run'\nmilestone='Night*'",
        "on='closed'\nmilestone=['Night*','!*2']\nrun='ring'",
    ] {
        assert!(!matches!(
            read(old).expect(old).action,
            Action::Open(_) | Action::Milestone(_)
        ));
    }
}

/// The changes to milestones in what the host logged.
pub(crate) fn moves(events: &[Event]) -> Vec<Vec<&str>> {
    let mut out = Vec::new();
    for event in events {
        if let Event::ScheduleChanged { change, .. } = event
            && let Change::Milestones { milestones, .. } = &**change
        {
            out.push(milestones.iter().map(|m| m.0.as_str()).collect());
        }
    }
    out
}

#[test]
fn milestone_schedules_pick_open_milestones_by_number_or_title() {
    use Move::{Pause, Run, Stop};
    const ONE: &str = "Night Watch 1";
    const TWO: &str = "Night Watch 2";
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a [(&'a str, Move)],
        &'a [&'a str],
        &'a str,
    );
    let cases: &[Case] = &[
        (
            "number",
            "run=2",
            &[(TWO, Pause)],
            &[TWO],
            "ran Night Watch 2",
        ),
        ("#number", "pause='#1'", &[], &[ONE], "paused Night Watch 1"),
        (
            "glob",
            "run='*Watch *'",
            &[],
            &[ONE, TWO],
            "ran Night Watch 1, Night Watch 2",
        ),
        (
            "regex",
            "pause='re:[2-9]$'",
            &[],
            &[TWO],
            "paused Night Watch 2",
        ),
        (
            "to a stage",
            "run=1, until='working'",
            &[],
            &[ONE],
            "ran Night Watch 1 to working",
        ),
        (
            "one of two",
            "run='Night*'",
            &[(ONE, Run)],
            &[TWO],
            "ran Night Watch 2",
        ),
        (
            "already run",
            "run=1",
            &[(ONE, Run)],
            &[],
            "Night Watch 1 already running",
        ),
        (
            "already paused",
            "pause='Night*'",
            &[(ONE, Pause), (TWO, Stop)],
            &[],
            "already paused or stopped",
        ),
        (
            "closed",
            "run='Lost Watch'",
            &[],
            &[],
            "no open milestone matches Lost Watch",
        ),
        (
            "closed number",
            "run=3",
            &[],
            &[],
            "no open milestone matches 3",
        ),
        (
            "shared number",
            "run=4",
            &[],
            &[],
            "names more than one milestone",
        ),
        (
            "no stage",
            "run='Night*', until='ring'",
            &[],
            &[],
            "Night Watch 1: a run goes up to",
        ),
        (
            "gate",
            "run=2, when_empty='Night Watch 9'",
            &[],
            &[],
            "waits, as no open milestone matches Night Watch 9",
        ),
        (
            "busy",
            "run=2, when_empty=1",
            &[],
            &[],
            "waits, as Night Watch 1 has 1 open issue",
        ),
        (
            "empty",
            "pause=1, when_empty='Night Watch 2'",
            &[],
            &[ONE],
            "paused Night Watch 1",
        ),
    ];
    for (case, table, before, moved, said) in cases {
        let desk = Desk::default();
        desk.look(|b| b.counts = Some([(MilestoneId::new(ONE), 1)].into()));
        let text = format!("[[schedule]]\nname='next'\nevery='hour'\nmilestone={{{table}}}");
        let mut w = world(&text);
        for (title, number) in [
            (ONE, 1),
            (TWO, 2),
            ("Lost Watch", 3),
            ("Rota", 4),
            ("Rotas", 4),
        ] {
            w.apply(&listed(title, number));
        }
        w.apply(&Event::MilestoneSynced {
            project: watch(),
            milestone: MilestoneId::new("Lost Watch"),
            due: None,
            number: None,
            open: false,
        });
        for (title, action) in *before {
            w.apply(&Event::MilestoneRunSet {
                project: watch(),
                milestone: MilestoneId::new(*title),
                action: *action,
                until: None,
                until_stage: None,
            });
        }
        let mut h = Host::new(w, vec![Box::new(desk.clone())]);
        let mut logged = Vec::new();
        for at in [0, super::HOUR, super::HOUR + 1, super::HOUR + 2] {
            let batch = h.flush(at).unwrap().batch;
            logged.extend(batch.events.into_iter().map(|(_, e)| e));
        }
        let expected: Vec<Vec<&str>> = match moved {
            [] => vec![],
            moved => vec![moved.to_vec()],
        };
        assert_eq!(moves(&logged), expected, "{case}");
        let told = match h.world().schedule_runs.values().next() {
            Some(e) => e.summary(),
            None => entry(&h, "next").waits.clone().expect(case).text().into(),
        };
        assert!(told.contains(said), "{case}: {told}");
        for title in *moved {
            let run = &h.world().milestone_runs[&(watch(), MilestoneId::new(*title))];
            let paused = said.starts_with("paused");
            let state = if paused {
                RunState::Paused
            } else {
                RunState::Running
            };
            assert_eq!(run.state, state, "{case}");
        }
        assert_eq!(desk.look(|b| b.starts), 0, "{case}");
    }
}
