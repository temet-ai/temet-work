use super::*;
use temet_work_core::launch::{Builders, ScheduleBrief};
use temet_work_core::schedule::{Action, ResultOfRun, Run};
use temet_work_core::schedule_run::{Execution, Key, Phase, Read, Target, Verdict};

#[derive(Default)]
pub(super) struct Schedules {
    pub builders: Builders,
    pub read: Option<Read>,
    remote: BTreeSet<&'static str>,
    pub busy: BTreeSet<Key>,
    observations: BTreeMap<Key, Seen>,
    again: BTreeMap<Key, u64>,
    pub waiting: BTreeSet<Account>,
    awaiting_disk: BTreeSet<MachineId>,
}

#[derive(Default)]
struct Seen {
    terminal: Option<String>,
    status: Option<Status>,
    idle: Option<u64>,
    sent: u64,
    turn: u64,
    reminded: bool,
    absent: bool,
}

pub(super) struct Reply(Key, u32, Answer);
enum Answer {
    Prepared(Result<(Start, String), String>),
    Started(Result<TerminalId, RunnerError>),
    Stopped(Result<(), RunnerError>),
    Collected(Result<Option<(Verdict, String)>, RunnerError>),
    Sent,
    Cleaned(bool),
}

fn identity(e: &Execution) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("log".into(), e.server.clone()),
        ("schedule".into(), e.id.clone()),
        ("attempt".into(), e.attempt.to_string()),
    ])
}

fn accepts(e: &Execution, u: &Update) -> bool {
    if e.terminal.as_ref().is_some_and(|t| *t != u.terminal.0) {
        return false;
    }
    if u.labels.is_empty() {
        return e.terminal.as_ref() == Some(&u.terminal.0);
    }
    identity(e).iter().all(|(k, v)| u.labels.get(k) == Some(v))
}

impl Schedules {
    pub(super) fn reload(&mut self) {
        self.busy.clear();
        self.again.clear();
        self.observations.clear();
    }

    pub fn observe(
        &mut self,
        w: &World,
        runner: &str,
        updates: &[Update],
        list: Option<&[Update]>,
        now: u64,
    ) {
        for (key, e) in &w.schedule_runs {
            if e.target.runner != runner
                || !matches!(e.phase, Phase::Launching | Phase::Running | Phase::Stopping)
            {
                continue;
            }
            let seen = self.observations.entry(key.clone()).or_default();
            if let Some(list) = list
                && !self.busy.contains(key)
                && !list.iter().any(|u| accepts(e, u))
            {
                seen.absent = true;
            }
            for u in list
                .into_iter()
                .flatten()
                .chain(updates)
                .filter(|u| accepts(e, u))
            {
                if matches!(seen.status, Some(Status::Gone | Status::Lost)) {
                    continue;
                }
                seen.absent = false;
                seen.terminal = Some(u.terminal.0.clone());
                let turn = u.turns.unwrap_or_default();
                if turn > 0 && matches!(u.status, Status::Between | Status::Error { .. }) {
                    if turn != seen.turn {
                        if !seen.reminded {
                            seen.sent = 0;
                        }
                        seen.reminded = false;
                        seen.turn = turn;
                    }
                    seen.idle.get_or_insert(now);
                } else {
                    seen.idle = None;
                    if matches!(u.status, Status::Working) && !seen.reminded {
                        seen.sent = 0;
                    }
                }
                seen.status = Some(u.status.clone());
            }
        }
    }
}

fn run_step(
    r: &dyn Runner,
    machine: Option<&str>,
    program: Program,
) -> Result<Option<String>, String> {
    let out = r
        .exec_within(machine, &program, prepare::WITHIN)
        .map_err(|e| e.to_string())?;
    match prepare::said(&out) {
        Some(prepare::Said::Done { commit }) => Ok(commit),
        Some(prepare::Said::Failed { what, .. }) => Err(what),
        _ => Err("checkout preparation returned no success verdict".into()),
    }
}

fn output_path(e: &Execution) -> String {
    format!("{}/result-{}", e.scratch, e.attempt)
}

fn command(e: &Execution, script: &str) -> Program {
    const PRIORITY: &str = r#"if command -v ionice >/dev/null 2>&1; then exec ionice -c 3 sh -c "$1"; fi; exec sh -c "$1""#;
    let argv = vec![
        "temet-work".into(),
        "schedule-exec".into(),
        output_path(e),
        e.run.work.timeout_ms().to_string(),
        "nice".into(),
        "-n".into(),
        "19".into(),
        "sh".into(),
        "-c".into(),
        PRIORITY.into(),
        "sh".into(),
        script.into(),
    ];
    Program {
        argv,
        env: Vec::new(),
    }
}

struct Preparation {
    execution: Execution,
    clone: Program,
    address: String,
    setup: Option<String>,
    shared: bool,
    read: Option<Read>,
    builder: Builders,
    account: Option<temet_work_core::model::AgentAccount>,
    permission: String,
    env: Vec<(String, String)>,
}

fn root(e: &Execution) -> Result<&str, String> {
    Path::new(&e.scratch)
        .parent()
        .and_then(Path::to_str)
        .filter(|s| !s.is_empty())
        .ok_or("missing worktree root".into())
}

fn stage_changes(
    r: &dyn Runner,
    on: Option<&str>,
    e: &Execution,
    changes: &str,
) -> Result<(), String> {
    run_step(
        r,
        on,
        prepare::script(
            r#"umask 077
[ ! -L "$1" ] || fail 'invalid scratch path'
mkdir -p "$1" && chmod 700 "$1" && : > "$1/input" || fail 'cannot prepare change file'
echo done"#,
            &[&e.scratch],
            false,
        ),
    )?;
    let mut rest = changes;
    while !rest.is_empty() {
        let (chunk, tail) = rest.split_at(rest.floor_char_boundary(rest.len().min(32_768)));
        run_step(
            r,
            on,
            prepare::script(
                r#"printf '%s' "$2" >> "$1/input" || fail 'cannot write changes'
echo done"#,
                &[&e.scratch, chunk],
                false,
            ),
        )?;
        rest = tail;
    }
    run_step(
        r,
        on,
        prepare::script(
            r#"mv "$1/input" "$1/changes" || fail 'cannot publish changes'
echo done"#,
            &[&e.scratch],
            false,
        ),
    )?;
    Ok(())
}

impl Preparation {
    fn run(self, r: &dyn Runner, on: Option<&str>) -> Result<(Start, String), String> {
        let e = &self.execution;
        let origin = prepare::script(
            r#"if [ -e "$1" ] || [ -L "$1" ]; then
  [ ! -L "$1" ] && [ -e "$1/.git" ] || fail 'not a checkout'
  remote=$(git -C "$1" remote get-url origin) || fail 'missing origin'
  printf 'origin %s\n' "$remote"
else
  echo missing
fi"#,
            &[&e.checkout],
            true,
        );
        let out = r
            .exec_within(on, &origin, prepare::WITHIN)
            .map_err(|_| "cannot check checkout origin")?;
        if out.trim() != "missing" {
            let remote = out
                .trim()
                .strip_prefix("origin ")
                .ok_or("invalid checkout")?;
            if remote != self.address
                && !project_of::key(remote)
                    .is_some_and(|key| Some(key) == project_of::key(&self.address))
            {
                return Err("checkout has a different origin".into());
            }
        }
        run_step(r, on, self.clone)?;
        let checkout = e.run.work.option("checkout").unwrap_or("worktree");
        let commit = if checkout == "folder" || self.shared {
            run_step(
                r,
                on,
                prepare::script(
                    r#"run head git -C "$1" rev-parse HEAD
echo "done $out""#,
                    &[&e.cwd],
                    true,
                ),
            )?
        } else {
            let commit = run_step(r, on, prepare::worktree(&e.checkout, &e.cwd, root(e)?))?;
            if let Some(cmd) = self.setup {
                run_step(r, on, prepare::setup(&e.cwd, &cmd))?;
            }
            commit
        }
        .ok_or("checkout has no commit")?;
        let changes = match self.read {
            Some(read) => read(&e.window)?,
            None if e.window.through.is_none() => String::new(),
            None => return Err("repository history unavailable".into()),
        };
        stage_changes(r, on, e, &changes)?;
        let mut program = match &e.run.work.action {
            Action::Run(script) => command(e, script),
            Action::Session { .. } => {
                let account = e.target.account.as_ref().ok_or("session has no runtime")?;
                let work = &e.run.work;
                let brief = ScheduleBrief {
                    folder: e.cwd.clone().into(),
                    permission: self.permission,
                    model: work.option("model").map(String::from),
                    effort: work.option("effort").map(String::from),
                    agent: work.option("agent").map(String::from),
                    account: self.account,
                    task: e.prompt(&changes),
                };
                let build = self
                    .builder
                    .get(&account.runtime)
                    .ok_or("no session builder")?;
                let built = build(&brief)?;
                for (step, mut check) in [("trust", built.trust), ("readiness", built.readiness)] {
                    if let Some(mut check) = check.take() {
                        check
                            .env
                            .extend(self.env.iter().filter(|(k, _)| k == "PATH").cloned());
                        check.env.extend(empty_credentials());
                        let out = r
                            .exec_within(on, &check, Duration::from_secs(30))
                            .map_err(|_| format!("{step} failed"))?;
                        if step == "readiness" && out.trim() != "ready" {
                            return Err("runtime readiness check failed".into());
                        }
                    }
                }
                built.program
            }
            _ => return Err("unsupported schedule".into()),
        };
        program.env.retain(|(k, _)| {
            !matches!(
                k.as_str(),
                PERSON_VAR | SECRET_VAR | AGENT_VAR | DAEMON_VAR | "TEMET_WORK_SOCKET"
            )
        });
        program.env.extend(self.env);
        program.env.extend(empty_credentials());
        program.env.extend(e.env());
        Ok((
            Start {
                program,
                cwd: e.cwd.clone().into(),
                machine: on.map(String::from),
                labels: identity(e),
            },
            commit,
        ))
    }
}

fn empty_credentials() -> [(String, String); 3] {
    [AGENT_VAR, SECRET_VAR, PERSON_VAR].map(|s| (s.into(), String::new()))
}

fn collect(r: &dyn Runner, on: Option<&str>, e: &Execution) -> Answer {
    let p = Program {
        argv: vec![
            "sh".into(),
            "-c".into(),
            r#"if [ -f "$1" ]; then cat "$1"; else printf missing; fi"#.into(),
            "sh".into(),
            output_path(e),
        ],
        env: vec![],
    };
    Answer::Collected(r.exec(on, &p).map(|out| serde_json::from_str(&out).ok()))
}

fn cleanup(r: &dyn Runner, on: Option<&str>, e: &Execution) -> Result<(), String> {
    if !matches!(e.run.work.option("checkout"), Some("folder" | "readers")) {
        run_step(
            r,
            on,
            prepare::remove_worktree(&e.checkout, &e.cwd, root(e)?),
        )?;
    }
    run_step(
        r,
        on,
        prepare::script(
            r#"if [ -d "$1" ] && [ ! -L "$1" ]; then
    for file in "$1/changes" "$1/input" "$1"/result-*; do
        if [ -f "$file" ]; then unlink "$file" || fail 'cannot remove run file'; fi
    done
    rmdir "$1" || fail 'scratch folder still in use'
fi
echo done"#,
            &[&e.scratch],
            false,
        ),
    )?;
    Ok(())
}

impl Runners {
    pub fn add_remote(&mut self, r: Box<dyn Runner>) {
        self.schedules.remote.insert(r.id());
        self.add(r);
    }

    fn adapter_for(&self, t: &Target) -> Result<usize, String> {
        self.adapters
            .iter()
            .position(|a| a.id == t.runner)
            .ok_or_else(|| format!("runner {} unavailable", t.runner))
    }

    pub(super) fn check_candidate(
        &mut self,
        w: &World,
        t: &Target,
        now: u64,
    ) -> Result<(), String> {
        let i = self.adapter_for(t)?;
        let m = &t.machine;
        if m.0 != LOCAL {
            if !self.schedules.remote.contains(t.runner.as_str()) {
                return Err("runner cannot reach remote machines".into());
            }
            if t.session && w.daemon_host.is_none() {
                return Err("remote session needs daemon_host".into());
            }
        }
        if self.adapters[i].feed.problem().is_some() || self.disk_failed.contains_key(m) {
            return Err("runner unreachable".into());
        }
        if (m.0 != LOCAL || w.disk_limits.contains_key(m))
            && w.disk_free
                .get(m)
                .is_none_or(|r| now.saturating_sub(r.read_ms) > temet_work_core::disk::STALE_MS)
        {
            if self.schedules.awaiting_disk.insert(m.clone()) {
                self.wake.wake();
            }
            return Err("awaiting disk reading".into());
        }
        self.schedules.awaiting_disk.remove(m);
        if let Some(account) = &t.account {
            if t.session && !self.schedules.builders.contains_key(&account.runtime) {
                return Err("no installed session runtime".into());
            }
            if account.name.is_none() {
                self.schedules.waiting.insert(account.clone());
            }
            let Some(check) = self.sign_ins.get(account).filter(|c| match &account.name {
                Some(_) => w.sign_in_programs.get(account) == Some(&c.program),
                None => c.program == default_probe(account),
            }) else {
                if !self.sign_in_reads.contains(account) {
                    self.wake.wake();
                }
                return Err(format!("awaiting sign-in for {account}"));
            };
            let installed = check
                .found
                .as_ref()
                .ok_or("awaiting login")?
                .as_ref()
                .map_err(|_| format!("{account} not signed in"))?;
            if let Some(missing) = t
                .plugins
                .iter()
                .find(|p| !installed.as_ref().is_some_and(|a| a.contains(p)))
            {
                return Err(format!("missing plugin {missing}"));
            }
        }
        Ok(())
    }

    pub(super) fn schedule(&mut self, w: &World, p: &ProjectId, run: &Run, now: u64) -> Outcome {
        let e = match w.execution(p, run, now) {
            Ok(e) => e,
            Err(why) => return Outcome::Failed(why),
        };
        match self.prepare_schedule(w, &e) {
            Ok(work) => Outcome::Later {
                events: vec![e.event()],
                work,
            },
            Err(why) => Outcome::Failed(why),
        }
    }

    fn prepare_schedule(&mut self, w: &World, e: &Execution) -> Result<Work, String> {
        let i = self.adapter_for(&e.target)?;
        let p = &e.window.project;
        let m = &e.target.machine;
        let remote = (m.0 != LOCAL && !e.command())
            .then_some(w.daemon_host.as_deref())
            .flatten();
        let socket = std::env::var("TEMET_WORK_SOCKET").ok();
        let env = if m.0 != LOCAL && e.command() {
            vec![
                (DAEMON_VAR.into(), String::new()),
                ("TEMET_WORK_SOCKET".into(), String::new()),
            ]
        } else {
            daemon_env(
                remote,
                socket.as_deref(),
                self.local_socket.as_deref(),
                self.programs.0.as_deref(),
            )?
        };
        let setup = w.setup_command(p);
        let clone = clone_program(w, p, m, &e.checkout, setup.as_deref(), "scheduled run")?;
        let readers = e.run.work.option("checkout") == Some("readers");
        let shared = readers && w.readers_folder_in_use_except(p, m, &e.id);
        let account = e
            .target
            .account
            .as_ref()
            .and_then(|a| a.name.as_ref())
            .and_then(|name| {
                w.account_folders
                    .get(name)
                    .map(|a| temet_work_core::model::AgentAccount {
                        name: name.clone(),
                        folder: a.folder.clone(),
                    })
            });
        let prep = Preparation {
            execution: e.clone(),
            clone,
            address: w.clone_addresses[p].clone(),
            setup,
            shared,
            read: self.schedules.read.clone(),
            builder: self.schedules.builders.clone(),
            account,
            permission: w.schedule_defaults(p).permission,
            env,
        };
        self.schedules.busy.insert(e.key());
        let (key, lost, attempt) = (e.key(), e.key(), e.attempt);
        Ok(self.git_work(
            i,
            m,
            Some(&e.checkout),
            move |r, on| Reply(key, attempt, Answer::Prepared(prep.run(r, on))),
            move |_| {
                Reply(
                    lost,
                    attempt,
                    Answer::Prepared(Err("preparation interrupted".into())),
                )
            },
        ))
    }

    fn launch_schedule(
        &mut self,
        w: &World,
        mut e: Execution,
        mut start: Start,
        commit: String,
        now: u64,
    ) -> Outcome {
        if !w.may_start_schedule(&e) || self.check_candidate(w, &e.target, now).is_err() {
            return failed(e, "schedule admission changed", now);
        }
        if e.target.session {
            let Ok(secret) = self.secrets.next() else {
                return failed(e, "cannot allocate credential", now);
            };
            e.secret = Some(digest(&secret));
            start.program.env.retain(|(k, _)| k != SECRET_VAR);
            start.program.env.push((SECRET_VAR.into(), secret));
        }
        e.phase = Phase::Launching;
        e.commit = Some(commit);
        e.started_ms = Some(now);
        let Ok(i) = self.adapter_for(&e.target) else {
            return failed(e, "runner unavailable", now);
        };
        let (key, lost, attempt) = (e.key(), e.key(), e.attempt);
        self.schedules.busy.insert(key.clone());
        let r = self.adapters[i].runner.clone();
        Outcome::Later {
            events: vec![e.event()],
            work: Work::blocking_or(
                move || Reply(key, attempt, Answer::Started(r.start(&start))),
                move |_| {
                    Reply(
                        lost,
                        attempt,
                        Answer::Started(Err(RunnerError::Other("uncertain start".into()))),
                    )
                },
            ),
        }
    }

    pub(super) fn schedule_reply(
        &mut self,
        w: &World,
        now: u64,
        Reply(key, attempt, reply): Reply,
    ) -> Outcome {
        let Some(mut e) = w
            .schedule_runs
            .get(&key)
            .cloned()
            .filter(|e| e.attempt == attempt)
        else {
            return Outcome::done();
        };
        if !self.schedules.busy.remove(&key) || !w.decides(&e.slot.owner) {
            return Outcome::done();
        }
        match reply {
            Answer::Prepared(result) if e.phase == Phase::Preparing => match result {
                Ok((start, commit)) => return self.launch_schedule(w, e, start, commit, now),
                Err(why) => return retry(e, why, now),
            },
            Answer::Started(result) if matches!(e.phase, Phase::Launching | Phase::Stopping) => {
                match result {
                    Ok(id) => {
                        e.terminal = Some(id.0);
                        e.retry_reason = None;
                        if e.result.is_none() {
                            e.phase = Phase::Running;
                        }
                    }
                    Err(RunnerError::Unreached(_)) if e.result.is_none() => {
                        return retry(e, "runner unreachable".into(), now);
                    }
                    Err(RunnerError::NotBuilt(_)) => {
                        e.phase = Phase::Preparing;
                        return failed(e, "runner cannot start the program", now);
                    }
                    Err(_) => {
                        e.retry_reason = Some("start uncertain, awaiting terminal list".into());
                    }
                }
            }
            Answer::Stopped(result) => {
                if matches!(
                    result,
                    Ok(()) | Err(RunnerError::Gone | RunnerError::Unknown(_))
                ) {
                    if e.command() && e.result.is_none() {
                        self.schedules.observations.entry(key).or_default().absent = true;
                        return Outcome::done();
                    }
                    e.phase = Phase::Ended;
                } else {
                    self.schedules.again.insert(key, now.saturating_add(60_000));
                    return Outcome::done();
                }
            }
            Answer::Collected(result) if e.result.is_none() => {
                let result = match result {
                    Err(_) => {
                        self.schedules.again.insert(key, now.saturating_add(60_000));
                        return Outcome::done();
                    }
                    Ok(v) => v,
                };
                let mut effects = Vec::new();
                let result = if let Some((verdict, log)) = result {
                    let log = temet_work_core::redact::text(&log).into_owned();
                    e.log = Some(e.log_key());
                    effects.push(Effect::KeepTexts {
                        project: key.0,
                        texts: temet_work_core::corpus::Texts(vec![(e.log_key(), log)]),
                    });
                    let result = if verdict.timed_out {
                        failure("command timed out")
                    } else if verdict.status == Some(0) {
                        ResultOfRun::Passed
                    } else {
                        failure("command failed")
                    };
                    e.verdict = Some(verdict);
                    result
                } else if e
                    .started_ms
                    .is_some_and(|t| now >= t.saturating_add(e.run.work.timeout_ms()))
                {
                    e.verdict = Some(Verdict {
                        timed_out: true,
                        ..Default::default()
                    });
                    failure("command timed out")
                } else {
                    failure("terminal ended without a command result")
                };
                e.phase = Phase::Ended;
                return Outcome::Done {
                    events: e.finish(result, now),
                    effects,
                };
            }
            Answer::Cleaned(true) => {
                e.cleaned = true;
                self.schedules.observations.remove(&key);
            }
            Answer::Cleaned(false) => {
                self.schedules.again.insert(key, now.saturating_add(60_000));
                return Outcome::done();
            }
            _ => return Outcome::done(),
        }
        changed(&e)
    }

    pub(super) fn due_schedules(
        &mut self,
        w: &World,
        now: u64,
        events: &mut Vec<Event>,
        work: &mut Vec<Work>,
        next: &mut Next,
    ) {
        for (key, original) in &w.schedule_runs {
            if original.cleaned
                || self.schedules.busy.contains(key)
                || !w.decides(&original.slot.owner)
            {
                continue;
            }
            if let Some(at) = self.schedules.again.remove(key)
                && at > now
            {
                next.at(at);
                self.schedules.again.insert(key.clone(), at);
                continue;
            }
            let mut e = original.clone();
            let Ok(i) = self.adapter_for(&e.target) else {
                continue;
            };
            if matches!(e.phase, Phase::Preparing | Phase::Retry(_)) {
                if let Phase::Retry(at) = e.phase {
                    next.at(at);
                    continue;
                }
                if !w.may_start_schedule(&e) {
                    events.extend(e.finish(failure("schedule no longer admitted"), now));
                    continue;
                }
                e.phase = Phase::Preparing;
                match self.prepare_schedule(w, &e) {
                    Ok(job) => {
                        if original.phase != e.phase {
                            events.push(e.event());
                        }
                        work.push(job);
                    }
                    Err(_) => events.extend(e.finish(failure("cannot prepare checkout"), now)),
                }
                continue;
            }
            let seen = self.schedules.observations.entry(key.clone()).or_default();
            if e.terminal.is_none()
                && let Some(id) = &seen.terminal
            {
                e.terminal = Some(id.clone());
                if e.phase == Phase::Launching {
                    e.phase = Phase::Running;
                }
                events.push(e.event());
            }
            let gone = seen.absent || matches!(seen.status, Some(Status::Gone));
            let limit = e
                .started_ms
                .unwrap_or(e.admitted_ms)
                .saturating_add(e.run.work.timeout_ms())
                .saturating_add(if e.command() { 5000 } else { 0 });
            let action = if e.phase == Phase::Ended {
                Task::Clean
            } else if gone {
                if e.result.is_some() {
                    e.phase = Phase::Ended;
                    events.push(e.event());
                    Task::Clean
                } else if e.command() {
                    Task::Collect
                } else {
                    e.phase = Phase::Ended;
                    events.extend(e.finish(failure("session ended without a result"), now));
                    Task::Clean
                }
            } else if let Some(id) = e.terminal.as_ref() {
                let terminal = TerminalId(id.clone());
                if matches!(seen.status, Some(Status::Lost)) {
                    if !e.command() && e.result.is_none() {
                        events.extend(e.finish(failure("session lost without a result"), now));
                    }
                    Task::Stop(terminal)
                } else if e.phase == Phase::Stopping {
                    Task::Stop(terminal)
                } else if now >= limit {
                    if !e.command() {
                        events.extend(e.finish(failure("session timed out"), now));
                    }
                    Task::Stop(terminal)
                } else {
                    next.at(limit);
                    let Some(idle) = seen.idle.filter(|_| !e.command()) else {
                        continue;
                    };
                    let defaults = w.schedule_defaults(&e.window.project);
                    let delay = defaults.remind_after.saturating_mul(60_000);
                    if delay == 0 {
                        continue;
                    }
                    let at = idle.saturating_add(delay);
                    if now < at {
                        next.at(at);
                        continue;
                    }
                    if seen.sent >= defaults.reminders {
                        events.extend(e.finish(failure("idle session gave no result"), now));
                        Task::Stop(terminal)
                    } else {
                        seen.sent += 1;
                        seen.reminded = true;
                        seen.idle = Some(now);
                        next.at(now.saturating_add(delay));
                        Task::Send(terminal)
                    }
                }
            } else {
                if now < limit {
                    next.at(limit);
                } else if e.command() {
                    Task::Collect.queue(self, i, &e, work);
                } else if e.result.is_none() {
                    events.extend(e.finish(failure("session start never confirmed"), now));
                }
                continue;
            };
            action.queue(self, i, &e, work);
        }
    }
}

enum Task {
    Clean,
    Collect,
    Stop(TerminalId),
    Send(TerminalId),
}
impl Task {
    fn queue(self, part: &mut Runners, i: usize, e: &Execution, work: &mut Vec<Work>) {
        let (key, lost, attempt) = (e.key(), e.key(), e.attempt);
        if !part.schedules.busy.insert(key.clone()) {
            return;
        }
        let run = e.clone();
        let lock = matches!(self, Self::Clean).then_some(e.checkout.as_str());
        work.push(part.git_work(
            i,
            &e.target.machine,
            lock,
            move |r, on| {
                let reply = match self {
                    Task::Clean => Answer::Cleaned(cleanup(r, on, &run).is_ok()),
                    Task::Collect => collect(r, on, &run),
                    Task::Stop(t) => Answer::Stopped(r.stop(&t)),
                    Task::Send(t) => {
                        let _ = r.send(
                            &t,
                            &format!("Send your result with temet-work note --run {} -", run.id),
                            true,
                        );
                        Answer::Sent
                    }
                };
                Reply(key, attempt, reply)
            },
            move |_| Reply(lost, attempt, Answer::Cleaned(false)),
        ));
    }
}

fn failure(why: &str) -> ResultOfRun {
    ResultOfRun::Failed(why.to_string().into())
}
fn failed(mut e: Execution, why: &str, now: u64) -> Outcome {
    Outcome::Done {
        events: e.finish(failure(why), now),
        effects: vec![],
    }
}
fn changed(e: &Execution) -> Outcome {
    Outcome::Done {
        events: vec![e.event()],
        effects: Vec::new(),
    }
}
fn retry(mut e: Execution, why: String, now: u64) -> Outcome {
    let after = retry_delay(START_AGAIN_MS, e.attempt.saturating_add(1));
    e.secret = None;
    e.started_ms = None;
    e.attempt = e.attempt.saturating_add(1);
    e.retry_reason = Some(
        temet_work_core::redact::text(&why)
            .chars()
            .take(256)
            .collect(),
    );
    e.phase = Phase::Retry(now.saturating_add(after));
    changed(&e)
}

#[cfg(test)]
#[path = "../tests/scheduled/mod.rs"]
mod scheduled;

#[cfg(test)]
mod tests {
    use super::scheduled::{requested, settle};
    use super::*;
    use crate::fake::{Call, FakeRunner, Keyed};
    use temet_work_core::launch::ScheduleProgram;

    fn start(options: &str, fail: bool) -> (World, Runners, FakeRunner, Key) {
        let mut fake = FakeRunner::default()
            .exec_works()
            .prints("-c", &format!("done {}", "a".repeat(40)))
            .prints("ready", "ready");
        if fail {
            fake.fail_next_start(RunnerError::Unreached("tower".into()));
        }
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let mut w = World {
            worktrees: Some("/watch".into()),
            ..World::default()
        };
        let (key, effect) = requested(&mut w, fake.id(), LOCAL, options);
        w.clone_addresses.insert(
            key.0.clone(),
            "https://example.com/ankh-morpork/watch.git".into(),
        );
        if options.contains("brief=") {
            let account = Account {
                machine: MachineId::new(LOCAL),
                runtime: "quill".into(),
                name: None,
            };
            part.sign_ins.insert(
                account.clone(),
                SignInCheck {
                    program: default_probe(&account),
                    asked_ms: 1,
                    found: Some(Ok(None)),
                    retry: None,
                },
            );
            part.schedules.builders.insert(
                "quill".into(),
                Arc::new(|brief| {
                    let step = |name: &str| Program {
                        argv: vec!["check".into(), name.into()],
                        env: vec![],
                    };
                    Ok(ScheduleProgram {
                        program: Program {
                            argv: vec!["quill".into(), brief.task.clone()],
                            env: vec![],
                        },
                        trust: Some(step("trust")),
                        readiness: Some(step("ready")),
                    })
                }),
            );
        }
        fake.print_next("missing");
        let result = part.carry_out(&effect, &w, 1);
        assert!(settle(&mut w, &mut part, result, 1).is_empty());
        (w, part, fake, key)
    }

    fn tick(w: &mut World, part: &mut Runners, now: u64) -> Vec<Effect> {
        let mut work = vec![];
        let mut events = vec![];
        let mut next = Next::after(now);
        part.due_schedules(w, now, &mut events, &mut work, &mut next);
        assert!(work.len() <= 1);
        for e in events {
            w.apply(&e);
        }
        work.into_iter()
            .flat_map(|job| {
                let out = part.settled(job.wait(), w, now);
                settle(w, part, out, now)
            })
            .collect()
    }

    #[test]
    fn schedule_command_reports_exit_usage_and_timeout() {
        for (case, code, hung, lost) in [
            ("fast", Some(0), false, false),
            ("failed", Some(7), false, false),
            ("timeout", None, true, false),
            ("lost", Some(0), false, true),
            ("missing", None, false, true),
        ] {
            let (mut w, mut part, mut fake, key) = start("run='ring'\ntimeout='1s'", false);
            let run = w.schedule_runs[&key].clone();
            assert_eq!(run.phase, Phase::Running, "{case} {run:?}");
            let starts = fake.starts().lock().unwrap().clone();
            let [start] = starts.as_slice() else {
                panic!("{case}")
            };
            assert_eq!(start.labels, identity(&run));
            assert_eq!(start.cwd, PathBuf::from(&run.cwd));
            assert_eq!(start.program.argv[4..7], ["nice", "-n", "19"]);
            assert!(start.program.argv[9].contains("ionice -c 3"));
            assert_eq!(start.program.argv[3], "1000");
            for pair in run.env() {
                assert!(start.program.env.contains(&pair), "{case}");
            }
            let id = TerminalId(run.terminal.clone().unwrap());
            let mut u = fake.updates().remove(0);
            u.status = Status::Gone;
            for label in ["log", "schedule", "attempt"] {
                let mut other = u.clone();
                other.labels.insert(label.into(), "foreign".into());
                part.schedules.observe(&w, fake.id(), &[other], None, 2);
            }
            tick(&mut w, &mut part, 2);
            assert!(w.schedule_runs[&key].result.is_none());
            if hung {
                tick(&mut w, &mut part, 6001);
            } else {
                if lost {
                    part = Runners::default();
                    part.add(Box::new(fake.clone()));
                    fake.lose_to_shell(&id);
                } else {
                    fake.end_program(&id);
                }
                let updates = fake.updates();
                part.schedules.observe(&w, fake.id(), &updates, None, 3);
                part.schedules.observe(&w, fake.id(), &updates, None, 3);
            }
            if lost {
                tick(&mut w, &mut part, 3);
            }
            let verdict = Verdict {
                status: code,
                cpu_ms: Some(42),
                peak_bytes: Some(4096),
                timed_out: false,
            };
            if code.is_some() {
                fake.print_next(&serde_json::to_string(&(&verdict, "lamps\n")).unwrap());
            } else {
                fake.print_next("missing");
            }
            let effects = tick(&mut w, &mut part, if hung { 6002 } else { 4 });
            let done = &w.schedule_runs[&key];
            assert_eq!(done.phase, Phase::Ended, "{case} {done:?}");
            assert_eq!(
                done.result == Some(ResultOfRun::Passed),
                code == Some(0),
                "{case}"
            );
            assert!(w.schedule_queues[&key.0].entries["bell"].active.is_empty());
            if code.is_some() {
                assert_eq!(done.verdict, Some(verdict), "{case}");
                assert!(
                    matches!(&effects[..],[Effect::KeepTexts{texts,..}] if texts.0==[(run.log_key(),"lamps\n".into())])
                );
            } else {
                assert_eq!(done.verdict.as_ref().is_some_and(|v| v.timed_out), hung);
                assert!(effects.is_empty());
            }
            tick(&mut w, &mut part, 7000);
            assert!(tick(&mut w, &mut part, 8000).is_empty());
            let calls = fake.calls().lock().unwrap().clone();
            assert_eq!(
                calls.iter().filter(|c| matches!(c, Call::Start(_))).count(),
                1,
                "{case}"
            );
            assert_eq!(
                calls.iter().filter(|c| matches!(c, Call::Stop(_))).count(),
                usize::from(hung || lost),
                "{case}"
            );
            assert_eq!(calls.iter().filter(|c|matches!(c,Call::Exec{program,..} if program.argv.last()==Some(&output_path(&run)))).count(),1,"{case}");
        }
    }

    #[test]
    fn scheduled_sessions_remind_only_between_turns_and_keep_the_place_until_stopped() {
        let options = "brief='light the lamps'\nskill='watch'\nprogram='quill'";
        let (mut w, mut part, mut fake, key) = start(options, false);
        let start_program = fake.starts().lock().unwrap()[0].program.clone();
        assert!(start_program.argv[1].starts_with("/watch\nlight the lamps"));
        assert!(
            start_program
                .env
                .iter()
                .any(|(k, v)| k == SECRET_VAR && !v.is_empty())
        );
        assert_eq!(
            fake.calls()
                .lock()
                .unwrap()
                .iter()
                .filter(|c| matches!(c,Call::Exec{program,..} if program.argv[0]=="check"))
                .count(),
            2
        );
        let mut update = fake.updates().remove(0);
        let typed = fake.typed();
        let sends = || {
            typed
                .lock()
                .unwrap()
                .iter()
                .filter(|k| matches!(k, Keyed::Send(..)))
                .count()
        };
        for (i, status) in [
            Status::Working,
            Status::Unknown,
            Status::Blocked {
                kind: "permission".into(),
            },
            Status::Between,
        ]
        .into_iter()
        .enumerate()
        {
            update.status = status;
            update.turns = Some(u64::from(i != 3));
            part.schedules
                .observe(&w, fake.id(), &[update.clone()], None, i as u64 + 1);
            tick(&mut w, &mut part, 600_005 + i as u64);
            assert_eq!(sends(), 0);
        }
        update.turns = Some(1);
        let base = 610_000;
        part.schedules.observe(&w, fake.id(), &[update], None, base);
        for (minutes, count) in [(9, 0), (10, 1), (19, 1), (20, 2)] {
            tick(&mut w, &mut part, base + minutes * 60_000);
            assert_eq!(sends(), count, "{minutes}");
        }
        fake.fail_next_stop(RunnerError::Unreached("tower".into()));
        tick(&mut w, &mut part, base + 1_800_000);
        assert!(w.schedule_runs[&key].holds_slot());
        assert!(w.schedule_runs[&key].result.is_some());
        tick(&mut w, &mut part, base + 1_860_000);
        assert!(!w.schedule_runs[&key].holds_slot());
        assert_eq!(
            fake.calls()
                .lock()
                .unwrap()
                .iter()
                .filter(|c| matches!(c, Call::Stop(_)))
                .count(),
            2
        );
        for (case, timeout) in [("custom", false), ("expired", true)] {
            let (mut w, mut part, mut fake, key) = start(options, false);
            let update = fake.updates().remove(0);
            part.schedules.observe(&w, fake.id(), &[update], None, 1);
            for (setting, n) in [("remind_after", 1), ("reminders", 0)] {
                w.apply(&Event::SettingSet {
                    scope: Scope::Project(key.0.clone()),
                    role: None,
                    key: setting.into(),
                    value: temet_work_core::settings::Value::Number(n),
                    by: "file".into(),
                });
            }
            tick(&mut w, &mut part, if timeout { 3_600_001 } else { 60_001 });
            assert_eq!(w.schedule_runs[&key].phase, Phase::Ended, "{case}");
            assert!(matches!(
                w.schedule_runs[&key].result,
                Some(ResultOfRun::Failed(_))
            ));
            assert_eq!(
                fake.calls()
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| matches!(c, Call::Stop(_)))
                    .count(),
                1
            );
            assert!(fake.typed().lock().unwrap().is_empty());
        }
        let (mut w, _, fake, key) = start(options, true);
        for delay in [1, 2, 4, 8, 16, 30, 30] {
            let e = &w.schedule_runs[&key];
            assert_eq!(e.phase, Phase::Retry(1 + delay * 60_000));
            assert!(!e.holds_slot());
            assert!(e.secret.is_none());
            assert!(w.schedule_queues[&key.0].entries["bell"].waiting.is_none());
            let Outcome::Done { events, .. } = retry(e.clone(), "offline".into(), 1) else {
                panic!()
            };
            w.apply(&events[0]);
        }
        assert_eq!(fake.starts().lock().unwrap().len(), 1);
    }
}
