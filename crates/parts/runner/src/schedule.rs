use super::*;
use temet_work_world::launch::{Builders, ScheduleBrief};
use temet_work_world::schedule::{Action, Change, ResultOfRun, Run};
use temet_work_world::schedule_report::{Finder, Made};
use temet_work_world::schedule_run::{Execution, Key, Phase, Read, Target, Verdict};

#[derive(Default)]
pub(super) struct Schedules {
    pub builders: Builders,
    pub read: Option<Read>,
    pub finders: Vec<Finder>,
    /// The look under way for what each ended run made, by a number of its own.
    looking: BTreeMap<Key, u64>,
    looks: u64,
    endpoints: BTreeMap<&'static str, String>,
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
    failures: u32,
    send_after: Option<u64>,
    paused: bool,
    absent: bool,
}

pub(super) struct Reply(Key, u32, Answer);
/// What an ended run made, with the number of its look.
pub(super) struct Looked(Key, u64, Made);
enum Answer {
    Located(Result<(PathBuf, Option<Made>), String>),
    Prepared(Result<Option<(Start, String)>, String>),
    Started(Result<TerminalId, RunnerError>),
    Stopped(Result<(), RunnerError>),
    Collected(Result<Option<(Verdict, String)>, RunnerError>),
    Sent(Result<Delivery, RunnerError>),
    Cleaned(bool),
}

fn identity(e: &Execution) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("log".into(), e.server.clone()),
        ("schedule".into(), e.id.clone()),
        ("machine".into(), e.target.machine.0.clone()),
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
    let older = |k: &str, held: &str| k == "machine" && held == LOCAL;
    identity(e).iter().all(|(k, v)| {
        u.labels
            .get(k)
            .is_some_and(|held| held == v || older(k, held))
    })
}

impl Schedules {
    fn server(&self, w: &World, target: &Target) -> String {
        let endpoint = self
            .endpoints
            .get(target.runner.as_str())
            .map(String::as_str)
            .or_else(|| w.claims.as_ref().map(|c| c.daemon.as_str()))
            .unwrap_or_default();
        let machine = if w.is_here(&target.machine) {
            LOCAL
        } else {
            &target.machine.0
        };
        temet_work_world::corpus::hash_of(
            format!("{endpoint}\0{}\0{machine}", target.runner).as_bytes(),
        )
    }

    pub(super) fn reload(&mut self) {
        self.busy.clear();
        self.looking.clear();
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
                || e.server != self.server(w, &e.target)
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
                let idle = match &u.status {
                    Status::Between => true,
                    Status::Error {
                        message: Some(line),
                    } => !line.is_empty() && !errored::names_limit(line),
                    _ => false,
                };
                if turn > 0 && idle {
                    if turn != seen.turn {
                        if !seen.reminded {
                            seen.sent = 0;
                        }
                        seen.reminded = false;
                        seen.failures = 0;
                        seen.paused = false;
                        seen.send_after = None;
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
    account: Option<temet_work_world::model::AgentAccount>,
    permission: String,
    env: Vec<(String, String)>,
}

fn root(e: &Execution) -> Result<&str, String> {
    Path::new(&e.cwd)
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
    fn run(self, r: &dyn Runner, on: Option<&str>) -> Result<Option<(Start, String)>, String> {
        let e = &self.execution;
        let mut origin = prepare::script(
            r#"if [ -e "$1" ] || [ -L "$1" ]; then
  [ ! -L "$1" ] && [ -e "$1/.git" ] || fail 'not a checkout'
  remote=$(git -C "$1" remote get-url origin) || fail 'missing origin'
  if [ -f "$1/.git/temet-work-setup" ]; then printf 'setup '; fi
  printf 'origin %s\n' "$remote"
else
  echo missing
fi"#,
            &[&e.checkout],
            true,
        );
        origin.argv[3] = "schedule-origin".into();
        let out = r
            .exec_within(on, &origin, prepare::WITHIN)
            .map_err(|_| "cannot check checkout origin")?;
        let out = out.trim();
        let missing = out == "missing";
        if !missing {
            let remote = out
                .strip_prefix("setup ")
                .unwrap_or(out)
                .strip_prefix("origin ")
                .ok_or("invalid checkout")?;
            if remote != self.address
                && !project_of::key(remote)
                    .is_some_and(|key| Some(key) == project_of::key(&self.address))
            {
                return Err("checkout has a different origin".into());
            }
        }
        let existing = e.run.work.option("checkout") == Some("folder") || self.shared;
        let needs_grant = e.target.session && self.setup.is_some() && e.phase != Phase::Setup;
        if needs_grant && (missing || out.starts_with("setup ") || !existing) {
            return Ok(None);
        }
        if !e.target.session || self.setup.is_none() || missing || out.starts_with("setup ") {
            run_step(r, on, self.clone)?;
        }
        let commit = if existing {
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
                let (model, effort) = e.target.runs(work);
                let brief = ScheduleBrief {
                    folder: e.cwd.clone().into(),
                    permission: self.permission,
                    model,
                    effort,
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
            !k.starts_with("TEMET_WORK_EVENT_")
                && !k.starts_with("TEMET_WORK_MATCH_")
                && !matches!(
                    k.as_str(),
                    PERSON_VAR | SECRET_VAR | AGENT_VAR | DAEMON_VAR | "TEMET_WORK_SOCKET"
                )
        });
        program.env.extend(self.env);
        program.env.extend(empty_credentials());
        let fields = e.env();
        if e.command() {
            program.env.push((
                "TEMET_WORK_INPUT_KEYS".into(),
                fields
                    .iter()
                    .map(|(k, _)| k.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ));
        }
        program.env.extend(fields);
        Ok(Some((
            Start {
                program,
                cwd: e.cwd.clone().into(),
                machine: on.map(String::from),
                labels: identity(e),
            },
            commit,
        )))
    }
}

fn empty_credentials() -> [(String, String); 3] {
    [AGENT_VAR, SECRET_VAR, PERSON_VAR].map(|s| (s.into(), String::new()))
}

const RESULT_CHUNK: usize = 4096;
const RESULT_MAX: usize = 6_001_024;

fn read_result(
    r: &dyn Runner,
    on: Option<&str>,
    e: &Execution,
) -> Result<Option<(Verdict, String)>, RunnerError> {
    let incomplete = || RunnerError::Other("incomplete schedule result".into());
    let mut bytes = Vec::new();
    let mut size = None;
    for index in 0..RESULT_MAX.div_ceil(RESULT_CHUNK) {
        let p = Program {
            argv: vec![
                "sh".into(),
                "-c".into(),
                r#"if [ ! -f "$3" ]; then printf missing; exit; fi
n=$(wc -c < "$3") || exit 1
printf '%d:' "$n"
dd if="$3" bs="$1" skip="$2" count=1 2>/dev/null | od -An -v -tx1 | tr -d '[:space:]'"#
                    .into(),
                "schedule-result".into(),
                RESULT_CHUNK.to_string(),
                index.to_string(),
                output_path(e),
            ],
            env: vec![],
        };
        let out = r.exec_within(on, &p, prepare::WITHIN)?;
        if out == "missing" && index == 0 {
            return Ok(None);
        }
        let (len, hex) = out.split_once(':').ok_or_else(incomplete)?;
        let len = len.parse::<usize>().map_err(|_| incomplete())?;
        if len > RESULT_MAX
            || len <= bytes.len()
            || *size.get_or_insert(len) != len
            || hex.len() != 2 * (len - bytes.len()).min(RESULT_CHUNK)
            || !hex.is_ascii()
        {
            return Err(incomplete());
        }
        for i in (0..hex.len()).step_by(2) {
            bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| incomplete())?);
        }
        if bytes.len() == len {
            return serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| incomplete());
        }
    }
    Err(incomplete())
}

fn cleanup(r: &dyn Runner, on: Option<&str>, e: &Execution) -> Result<(), String> {
    if e.scratch.is_empty() {
        return Ok(());
    }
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
    pub fn schedule_endpoint(&mut self, runner: &'static str, endpoint: String) {
        self.schedules.endpoints.insert(runner, endpoint);
    }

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
        if let Some(until) = self.start_after(i, m, now) {
            return Err(format!("runner backing off until {until} ms"));
        }
        let host = self.reach.host(m)?;
        if host.is_some() {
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
        if (host.is_some() || w.disk_limits.contains_key(m))
            && w.disk_free
                .get(m)
                .is_none_or(|r| now.saturating_sub(r.read_ms) > temet_work_world::disk::STALE_MS)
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
        let mut e = match w.execution(p, run, now) {
            Ok(e) => e,
            Err(why) => return Outcome::Failed(why),
        };
        e.server = self.schedules.server(w, &e.target);
        match self.prepare_schedule(w, &e, now) {
            Ok(work) => Outcome::Later {
                events: vec![e.event()],
                work,
            },
            Err(why) => Outcome::Failed(why),
        }
    }

    fn start_after(&self, i: usize, m: &MachineId, now: u64) -> Option<u64> {
        let key = (i, self.reach.host(m).unwrap_or_default(), None);
        self.start_failed
            .get(&key)
            .map(|f| f.next(START_AGAIN_MS))
            .filter(|at| *at > now)
    }

    fn prepare_schedule(&mut self, w: &World, e: &Execution, now: u64) -> Result<Work, String> {
        let i = self.adapter_for(&e.target)?;
        let p = &e.window.project;
        let m = &e.target.machine;
        if e.scratch.is_empty() {
            let (key, lost, attempt) = (e.key(), e.key(), e.attempt);
            self.schedules.busy.insert(key.clone());
            let look = w.look_before(e, now);
            let finders = self.schedules.finders.clone();
            return Ok(self.git_work(
                i,
                m,
                None,
                move |r, on| {
                    let program = Program {
                        argv: vec![
                            "sh".into(),
                            "-c".into(),
                            r#"case ${XDG_STATE_HOME:-} in
    /*) state=$XDG_STATE_HOME ;;
    *) case ${HOME:-} in /*) state=$HOME/.local/state ;; *) exit 1 ;; esac ;;
esac
printf '%s/temet-work' "$state""#
                                .into(),
                            "schedule-state".into(),
                        ],
                        env: vec![],
                    };
                    let path = r
                        .exec_within(on, &program, prepare::WITHIN)
                        .map_err(|why| why.to_string())
                        .and_then(|name| {
                            let base = PathBuf::from(name.trim_end_matches('\n'));
                            if base.is_absolute() {
                                Ok((base, (!look.is_empty()).then(|| look.read(&finders))))
                            } else {
                                Err("no state directory on target".into())
                            }
                        });
                    Reply(key, attempt, Answer::Located(path))
                },
                move |_| {
                    Reply(
                        lost,
                        attempt,
                        Answer::Located(Err("target directory lookup interrupted".into())),
                    )
                },
            ));
        }
        let host = self.reach.host(m)?;
        let remote = (host.is_some() && !e.command())
            .then_some(w.daemon_host.as_deref())
            .flatten();
        let socket = std::env::var("TEMET_WORK_SOCKET").ok();
        let env = if host.is_some() && e.command() {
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
                    .map(|a| temet_work_world::model::AgentAccount {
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
        if let Ok(i) = self.adapter_for(&e.target)
            && let Some(at) = self.start_after(i, &e.target.machine, now)
        {
            return retry_at(e, "runner backing off".into(), at);
        }
        if let Some(why) = w.schedule_rerouted(&e) {
            return failed(e, &why, now);
        }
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
        if !self.schedules.busy.remove(&key)
            || !w.decides(&e.slot.owner)
            || e.server != self.schedules.server(w, &e.target)
        {
            return Outcome::done();
        }
        match reply {
            Answer::Located(result) if e.phase == Phase::Preparing => {
                let (base, found) = match result {
                    Ok(answer) => answer,
                    Err(why) => return retry(e, why, now),
                };
                e.found = found.map(|f| w.linked(&key.0, f));
                w.locate_schedule(&mut e, &base);
                if !w.may_start_schedule(&e) {
                    return failed(e, "schedule no longer admitted", now);
                }
                return match self.prepare_schedule(w, &e, now) {
                    Ok(work) => Outcome::Later {
                        events: vec![e.event()],
                        work,
                    },
                    Err(why) => failed(e, &why, now),
                };
            }
            Answer::Prepared(result) if matches!(e.phase, Phase::Preparing | Phase::Setup) => {
                match result {
                    Ok(None) => {
                        e.phase = Phase::Setup;
                        self.wake.wake();
                    }
                    Ok(Some((start, commit))) => {
                        return self.launch_schedule(w, e, start, commit, now);
                    }
                    Err(why) => return retry(e, why, now),
                }
            }
            Answer::Started(result) if matches!(e.phase, Phase::Launching | Phase::Stopping) => {
                let Ok(i) = self.adapter_for(&e.target) else {
                    return Outcome::done();
                };
                let m = &e.target.machine;
                let place = (i, self.reach.host(m).unwrap_or_default(), None);
                match result {
                    Ok(id) => {
                        self.start_failed.remove(&place);
                        e.terminal = Some(id.0);
                        e.retry_reason = None;
                        if e.result.is_none() {
                            e.phase = Phase::Running;
                        }
                    }
                    Err(RunnerError::Unreached(_)) if e.result.is_none() => {
                        remember_failure(
                            &mut self.start_failed,
                            place.clone(),
                            now,
                            "runner unreachable",
                        );
                        return retry_at(
                            e,
                            "runner unreachable".into(),
                            self.start_failed[&place].next(START_AGAIN_MS),
                        );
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
                    let log = temet_work_world::redact::text(&log).into_owned();
                    e.log = Some(e.log_key());
                    effects.push(Effect::KeepTexts {
                        project: key.0,
                        texts: temet_work_world::corpus::Texts(vec![(e.log_key(), log)]),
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
            Answer::Sent(result) => {
                let seen = self.schedules.observations.entry(key).or_default();
                match result {
                    Ok(Delivery::Started) => {
                        seen.sent += 1;
                        seen.reminded = true;
                        seen.failures = 0;
                        seen.idle = Some(now);
                    }
                    Err(RunnerError::Busy | RunnerError::Blocked | RunnerError::Unreached(_)) => {
                        seen.failures += 1;
                        if seen.failures < SEND_ATTEMPTS {
                            seen.send_after =
                                Some(now.saturating_add(retry_delay(SEND_AGAIN_MS, seen.failures)));
                        } else {
                            seen.paused = true;
                        }
                    }
                    Err(RunnerError::Gone | RunnerError::Unknown(_)) => seen.absent = true,
                    _ => seen.paused = true,
                }
                self.wake.wake();
                if seen.paused {
                    return Outcome::done();
                }
                e.reminder_pending = None;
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

    /// Records what an ended run made, once.
    pub(super) fn looked(&mut self, w: &World, Looked(key, look, made): Looked) -> Outcome {
        if self.schedules.looking.get(&key) != Some(&look) {
            return Outcome::done();
        }
        self.schedules.looking.remove(&key);
        let run = w.schedule_runs.get(&key).filter(|e| e.looking);
        let Some(e) = run.filter(|e| w.decides(&e.slot.owner)) else {
            return Outcome::done();
        };
        Outcome::Done {
            events: vec![e.change(Change::Made {
                id: e.run.id,
                made: w.linked(&key.0, made),
            })],
            effects: Vec::new(),
        }
    }

    pub(super) fn due_schedules(
        &mut self,
        w: &World,
        now: u64,
        events: &mut Vec<Event>,
        work: &mut Vec<Work>,
        next: &mut Next,
    ) {
        for (key, e) in &w.schedule_runs {
            if e.looking && w.decides(&e.slot.owner) && !self.schedules.looking.contains_key(key) {
                self.schedules.looks += 1;
                let n = self.schedules.looks;
                self.schedules.looking.insert(key.clone(), n);
                let (look, finders) = (w.look_after(e), self.schedules.finders.clone());
                let (key, lost) = (key.clone(), key.clone());
                work.push(Work::blocking_or(
                    move || Looked(key, n, look.read(&finders)),
                    move |why| {
                        let missed = vec![why.into()];
                        Looked(
                            lost,
                            n,
                            Made {
                                links: Vec::new(),
                                missed,
                            },
                        )
                    },
                ));
            }
        }
        for (key, original) in &w.schedule_runs {
            if original.cleaned
                || original.server != self.schedules.server(w, &original.target)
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
            let leaving = w.projects.get(&key.0).is_none_or(|p| p.leaving);
            if matches!(e.phase, Phase::Preparing | Phase::Setup | Phase::Retry(_)) {
                if leaving {
                    events.extend(e.finish(ResultOfRun::Unavailable, now));
                    continue;
                }
                if let Phase::Retry(at) = e.phase {
                    next.at(at);
                    continue;
                }
                if !w.may_start_schedule(&e) {
                    events.extend(e.finish(failure("schedule no longer admitted"), now));
                    continue;
                }
                if e.phase == Phase::Setup && !w.schedule_setup_admitted(&e) {
                    continue;
                }
                if let Some(at) = self.start_after(i, &e.target.machine, now) {
                    next.at(at);
                    continue;
                }
                match self.prepare_schedule(w, &e, now) {
                    Ok(job) => work.push(job),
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
                } else if leaving {
                    if !e.command() && e.result.is_none() {
                        events.extend(e.finish(failure("project removed"), now));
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
                    if seen.paused || e.reminder_pending == Some(seen.turn) {
                        continue;
                    }
                    let at = seen
                        .send_after
                        .unwrap_or_else(|| idle.saturating_add(delay));
                    if now < at {
                        next.at(at);
                        continue;
                    }
                    if seen.sent >= defaults.reminders {
                        events.extend(e.finish(failure("idle session gave no result"), now));
                        Task::Stop(terminal)
                    } else {
                        seen.send_after = None;
                        e.reminder_pending = Some(seen.turn);
                        events.push(e.event());
                        Task::Send(terminal)
                    }
                }
            } else {
                if now < limit {
                    next.at(limit);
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
                    Task::Collect => Answer::Collected(read_result(r, on, &run)),
                    Task::Stop(t) => Answer::Stopped(r.stop(&t)),
                    Task::Send(t) => Answer::Sent(r.send(
                        &t,
                        &format!("Send your result with temet-work note --run {} -", run.id),
                        true,
                    )),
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
fn retry(e: Execution, why: String, now: u64) -> Outcome {
    let after = retry_delay(START_AGAIN_MS, e.attempt.saturating_add(1));
    retry_at(e, why, now.saturating_add(after))
}

fn retry_at(mut e: Execution, why: String, at: u64) -> Outcome {
    e.secret = None;
    e.started_ms = None;
    e.attempt = e.attempt.saturating_add(1);
    e.retry_reason = Some(
        temet_work_world::redact::text(&why)
            .chars()
            .take(256)
            .collect(),
    );
    e.phase = Phase::Retry(at);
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
    use temet_work_core::{Claims, Host, Stream, machine::Limits};

    struct Yard;
    impl Part for Yard {
        fn id(&self) -> &'static str {
            "yard"
        }
        fn clone_addresses(&self, _: &World) -> BTreeMap<ProjectId, String> {
            [(
                ProjectId::new("watch"),
                "https://example.com/ankh-morpork/watch.git".into(),
            )]
            .into()
        }
    }

    fn limit(w: &mut World) {
        w.apply(&Event::MachineSet {
            machine: MachineId::new(LOCAL),
            limits: Limits {
                commands: Some(1),
                ..Default::default()
            },
        });
    }

    fn session_setup(options: &str) {
        for (mode, missing, requires) in [
            ("folder", false, false),
            ("folder", true, true),
            ("worktree", true, true),
            ("worktree", false, true),
        ] {
            let (mut w, mut part, fake, key) = start_with(
                &format!("{options}\ncheckout='{mode}'"),
                false,
                |w, _, fake| {
                    limit(w);
                    w.apply(&Event::SettingSet {
                        scope: Scope::Project(ProjectId::new("watch")),
                        role: None,
                        key: "setup".into(),
                        value: temet_work_core::settings::Value::Text("mend".into()),
                        by: "file".into(),
                    });
                    if !missing {
                        let _ = fake.clone().prints(
                            "schedule-origin",
                            "origin https://example.com/ankh-morpork/watch.git",
                        );
                    }
                },
            );
            let execution = w.schedule_runs[&key].clone();
            let setup = execution.setup_slot();
            let held = temet_work_core::capacity::Slot {
                owner: Stream::Project(ProjectId::new("guild")),
                job: "repairs".into(),
                ..setup.clone()
            };
            let setup_calls = || {
                fake.calls().lock().unwrap().iter().filter(|c|matches!(c,Call::Exec{program,..} if program.argv.iter().any(|a|a=="mend"))).count()
            };
            let starts = || fake.starts().lock().unwrap().len();
            assert_eq!(setup_calls(), 0);
            assert_eq!(starts(), usize::from(!requires));
            w.apply(&Event::SlotRequested {
                slot: execution.slot.clone(),
                ticket: 0,
            });
            w.apply(&Event::SlotRequested {
                slot: held.clone(),
                ticket: 41,
            });
            w.apply(&Event::SlotGranted {
                slot: held.clone(),
                ticket: Some(41),
            });
            let mut host = Host::new(w, vec![Box::new(Yard)]);
            host.set_claims(Some(Claims {
                projects: [key.0.clone()].into(),
                others: [(held.owner.clone(), "carrot".into())].into(),
                global: true,
                ..Default::default()
            }));
            host.flush(2).unwrap();
            let mut blocked = host.world().clone();
            tick(&mut blocked, &mut part, 2);
            assert_eq!(starts(), usize::from(!requires));
            assert_eq!(setup_calls(), 0);
            assert_eq!(blocked.holders(&setup.machine, true), ["repairs"]);
            host.follow(
                3,
                &Event::SlotReleased {
                    slot: held,
                    ticket: 41,
                },
            )
            .unwrap();
            let after = host.flush(3).unwrap();
            assert_eq!(
                after
                    .batch
                    .events
                    .iter()
                    .filter(
                        |(_, e)| matches!(e,Event::SlotGranted{slot,ticket:Some(_)} if slot==&setup)
                    )
                    .count(),
                usize::from(requires)
            );
            let mut w = host.world().clone();
            tick(&mut w, &mut part, 3);
            assert_eq!(starts(), 1, "{mode} {missing} {:?}", w.schedule_runs[&key]);
            assert_eq!(
                setup_calls(),
                if requires {
                    usize::from(missing) + usize::from(mode == "worktree")
                } else {
                    0
                }
            );
            host.handle(4, w.schedule_runs[&key].event()).unwrap();
            host.flush(4).unwrap();
            assert!(host.world().holders(&setup.machine, true).is_empty());
        }
    }

    fn removed_project_waits_for_cleanup() {
        let (mut w, part, mut fake, key) = start("run='ring'", false);
        limit(&mut w);
        let slot = w.schedule_runs[&key].slot.clone();
        w.apply(&Event::SlotRequested {
            slot: slot.clone(),
            ticket: 7,
        });
        w.apply(&Event::SlotGranted {
            slot: slot.clone(),
            ticket: Some(7),
        });
        fake.fail_next_stop(RunnerError::Unreached("tower".into()));
        let mut host = Host::new(w, vec![Box::new(part), Box::new(Yard)]);
        host.handle(
            2,
            Event::ProjectRemoved {
                project: key.0.clone(),
            },
        )
        .unwrap();
        let mut releases = 0;
        for now in [2, 60_001, 60_002, 60_003, 60_004, 60_005] {
            if now == 60_003 {
                fake.print_next("missing");
            }
            let out = host.flush(now).unwrap();
            releases += out
                .batch
                .events
                .iter()
                .filter(|(_, e)| matches!(e,Event::SlotReleased{slot:s,..} if s==&slot))
                .count();
            if now <= 60_002 {
                assert!(host.world().projects[&key.0].leaving);
                assert!(host.world().schedule_runs[&key].holds_slot());
                assert_eq!(
                    host.world().holders(&slot.machine, true),
                    std::slice::from_ref(&slot.job)
                );
                assert_eq!(releases, 0);
            }
        }
        assert_eq!(releases, 1);
        assert!(!host.world().projects.contains_key(&key.0));
        assert!(!host.world().schedule_runs.contains_key(&key));
        let calls = fake.calls().lock().unwrap().clone();
        assert_eq!(
            calls.iter().filter(|c| matches!(c, Call::Stop(_))).count(),
            2
        );
        for needle in ["schedule-result", "scratch folder still in use"] {
            assert_eq!(calls.iter().filter(|c|matches!(c,Call::Exec{program,..} if program.argv.iter().any(|a|a.contains(needle)))).count(),1);
        }
    }

    fn start(options: &str, fail: bool) -> (World, Runners, FakeRunner, Key) {
        start_with(options, fail, |_, _, _| {})
    }

    fn start_with(
        options: &str,
        fail: bool,
        configure: impl FnOnce(&mut World, &mut Effect, &FakeRunner),
    ) -> (World, Runners, FakeRunner, Key) {
        let mut fake = FakeRunner::default()
            .exec_works()
            .prints("-c", &format!("done {}", "a".repeat(40)))
            .prints("schedule-state", "/state/tower/temet-work")
            .prints("schedule-origin", "missing")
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
        let (key, mut effect) = requested(&mut w, fake.id(), LOCAL, options);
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
                            argv: ["quill".to_string(), brief.task.clone()]
                                .into_iter()
                                .chain(brief.model.clone())
                                .chain(brief.effort.clone())
                                .collect(),
                            env: vec![],
                        },
                        trust: Some(step("trust")),
                        readiness: Some(step("ready")),
                    })
                }),
            );
        }
        configure(&mut w, &mut effect, &fake);
        let result = part.carry_out(&effect, &w, 1);
        assert!(settle(&mut w, &mut part, result, 1).is_empty());
        (w, part, fake, key)
    }

    #[test]
    fn a_routed_session_starts_with_the_routes_model_and_not_after_the_route_changed() {
        use temet_work_core::route::{Route, Who};
        let options = "brief='light the lamps'\nprogram='feather'\nmodel='goose'\ntimeout='5m'";
        for (model, started) in [("steel", true), ("brass", false)] {
            let (w, _, fake, key) = start_with(options, false, |w, _, _| {
                let agent = temet_work_core::model::AgentSpec {
                    id: "nib".into(),
                    runtime: "quill".into(),
                    model: model.into(),
                    effort: Some("fine".into()),
                    escalate_to: None,
                };
                w.apply(&Event::MachineListed {
                    machine: w.here().clone(),
                    listing: Box::new(temet_work_core::listing::Listing {
                        routes: vec![Route {
                            id: "nights".into(),
                            roles: vec![Who::Schedule],
                            agents: vec![agent],
                            ..Route::default()
                        }],
                        ..Default::default()
                    }),
                });
                let queue = w.schedule_queues.values_mut().next().unwrap();
                let entry = queue.entries.get_mut("bell").unwrap();
                entry.target.as_mut().unwrap().routed =
                    Some(temet_work_core::schedule_run::Given {
                        route: "nights".into(),
                        agent: "nib".into(),
                        model: "steel".into(),
                        effort: Some("fine".into()),
                    });
            });
            let starts = fake.starts().lock().unwrap().clone();
            assert_eq!(starts.len(), usize::from(started), "{model}");
            if started {
                let argv = &starts[0].program.argv;
                let given: Vec<_> = argv.iter().rev().take(2).collect();
                assert_eq!(given, ["fine", "steel"], "{argv:?}");
                assert!(!argv.iter().any(|a| a == "goose" || a == "feather"));
            } else {
                let said = format!("{:?}", w.schedule_runs[&key].result);
                assert!(said.contains("route changed after it was placed"), "{said}");
            }
        }
    }

    fn tick(w: &mut World, part: &mut Runners, now: u64) -> Vec<Effect> {
        let mut work = vec![];
        let mut events = vec![];
        let mut next = Next::after(now);
        part.due_schedules(w, now, &mut events, &mut work, &mut next);
        assert!(work.len() <= 2);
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
        removed_project_waits_for_cleanup();
        for (case, code, hung, lost) in [
            ("fast", Some(0), false, false),
            ("failed", Some(7), false, false),
            ("timeout", None, true, false),
            ("lost", Some(0), false, true),
            ("missing", None, false, true),
            ("partial", Some(7), false, false),
        ] {
            let literal = "$(echo yard) {date} ; '\"";
            let (mut w, mut part, mut fake, key) =
                start_with("run='ring'\ntimeout='1s'", false, |_, effect, _| {
                    if case == "fast"
                        && let Effect::RunSchedule { project, run } = effect
                    {
                        use temet_work_core::repository_change::{Change, Detail, Source, Ticket};
                        run.input.payload = Some(Box::new(temet_work_core::schedule::Payload {
                            event: Change {
                                project: project.clone(),
                                id: "yard".into(),
                                at_ms: 1,
                                source: Source::Channel,
                                detail: Detail::Closed(Ticket {
                                    number: "12".into(),
                                    milestone: None,
                                }),
                            },
                            captures: [("ticket".into(), literal.into())].into(),
                        }));
                    }
                });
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
            let env: BTreeMap<_, _> = start.program.env.iter().cloned().collect();
            assert_eq!(env["TEMET_WORK_SCHEDULE"], "bell");
            assert_eq!(env["TEMET_WORK_PROJECT"], "watch");
            assert_eq!(env["TEMET_WORK_REPO"], "ankh-morpork/watch");
            assert_eq!(env["TEMET_WORK_FOLDER"], start.cwd.to_str().unwrap());
            assert_eq!(env["TEMET_WORK_SINCE"], "");
            assert_eq!(env["TEMET_WORK_RUN"], run.id);
            assert_eq!(
                env["TEMET_WORK_CHANGES"],
                format!("{}/changes", run.scratch)
            );
            if case == "fast" {
                assert_eq!(env["TEMET_WORK_EVENT_NUMBER"], "12");
                assert_eq!(env["TEMET_WORK_MATCH_TICKET"], literal);
                assert!(!env.contains_key("TEMET_WORK_EVENT_MILESTONE"));
            } else {
                assert!(
                    !env.keys().any(|k| k.starts_with("TEMET_WORK_EVENT_")
                        || k.starts_with("TEMET_WORK_MATCH_"))
                );
            }
            let id = TerminalId(run.terminal.clone().unwrap());
            let mut u = fake.updates().remove(0);
            u.status = Status::Gone;
            for label in ["log", "schedule", "attempt", "machine"] {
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
                truncated: case == "partial",
            };
            let mut at = if hung { 6002 } else { 4 };
            let mut reads = 1;
            let log = if case == "partial" {
                fake.print_next("120:5b");
                assert!(tick(&mut w, &mut part, at).is_empty());
                assert!(tick(&mut w, &mut part, at + 59_999).is_empty());
                assert!(w.schedule_runs[&key].result.is_none() && !w.schedule_runs[&key].cleaned);
                at += 60_000;
                "λ".repeat(RESULT_CHUNK)
            } else {
                "lamps\n".into()
            };
            if code.is_some() {
                let data = serde_json::to_vec(&(&verdict, &log)).unwrap();
                reads = usize::from(case == "partial");
                for chunk in data.chunks(RESULT_CHUNK) {
                    use std::fmt::Write;
                    let mut frame = format!("{}:", data.len());
                    for b in chunk {
                        write!(frame, "{b:02x}").unwrap();
                    }
                    fake.print_next(&frame);
                    reads += 1;
                }
            } else {
                fake.print_next("missing");
            }
            let effects = tick(&mut w, &mut part, at);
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
                    matches!(&effects[..],[Effect::KeepTexts{texts,..}] if texts.0==[(run.log_key(),log)])
                );
            } else {
                assert_eq!(done.verdict.as_ref().is_some_and(|v| v.timed_out), hung);
                assert!(effects.is_empty());
            }
            tick(&mut w, &mut part, at + 1000);
            assert!(tick(&mut w, &mut part, at + 2000).is_empty());
            assert!(w.schedule_runs[&key].cleaned);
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
            assert_eq!(calls.iter().filter(|c|matches!(c,Call::Exec{program,..} if program.argv.last()==Some(&output_path(&run)))).count(),reads,"{case}");
        }
    }

    #[test]
    fn schedules_rediscover_marked_artifacts() {
        use temet_work_core::schedule_report::{Item, Recent};
        let (mut w, mut part, fake, key) = start("run='ring'", false);
        let first = w.schedule_runs[&key].clone();
        assert_eq!(first.phase, Phase::Running);
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen, body) = (
            Arc::clone(&asked),
            format!("A lamp broke.\n{}", first.marker()),
        );
        let finder: Finder = Arc::new(move |source, _| {
            seen.lock().unwrap().push(source.pull);
            if source.pull {
                return Some(Err("the yard is shut".into()));
            }
            let item = |key: &str, body: &str| Item {
                key: key.into(),
                created_ms: Some(2),
                body: body.into(),
            };
            Some(Ok(Recent {
                items: vec![item("12", &body), item("13", "A lamp broke.")],
                more: false,
            }))
        });
        part.set_schedule_finders(&[finder]);
        let asks = || std::mem::take(&mut *asked.lock().unwrap());
        let env = |run: usize, name: &str| {
            let starts = fake.starts().lock().unwrap().clone();
            let env: BTreeMap<_, _> = starts[run].program.env.iter().cloned().collect();
            env[name].clone()
        };
        assert_eq!(env(0, "TEMET_WORK_RUN_MARKER"), first.marker());
        assert_eq!(env(0, "TEMET_WORK_MADE"), "");
        tick(&mut w, &mut part, 2);
        assert!(asks().is_empty(), "no look while it runs");

        let mut ended = first.clone();
        for event in ended.finish(ResultOfRun::Passed, 3) {
            w.apply(&event);
        }
        let mut lost = vec![];
        part.due_schedules(&w, 3, &mut vec![], &mut lost, &mut Next::after(3));
        part.schedules.reload();
        tick(&mut w, &mut part, 3);
        assert_eq!(asks(), [false, true], "one look for what it made");
        let made = w.schedule_runs[&key].made.clone().unwrap();
        assert_eq!(made.shown(), "issue #12");
        assert!(made.missed[0].text().contains("the yard is shut"));
        for job in lost.into_iter().take(1) {
            let late = part.settled(job.lose("not started".into()), &w, 4);
            assert!(settle(&mut w, &mut part, late, 4).is_empty());
        }
        assert_eq!(w.schedule_runs[&key].made, Some(made));
        for at in [4, 5, 100_000] {
            tick(&mut w, &mut part, at);
        }
        assert!(asks().is_empty(), "and no other, however often it wakes");

        let (next, effect) = requested(&mut w, fake.id(), LOCAL, "run='ring'");
        let result = part.carry_out(&effect, &w, 200_000);
        settle(&mut w, &mut part, result, 200_000);
        assert_eq!(asks(), [false, true], "one look before the next run");
        assert_eq!(w.schedule_runs[&next].phase, Phase::Running);
        assert_eq!(env(1, "TEMET_WORK_MADE"), "issue #12");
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
            Status::Error {
                message: Some("usage limit reached".into()),
            },
            Status::Blocked {
                kind: "permission".into(),
            },
            Status::Between,
        ]
        .into_iter()
        .enumerate()
        {
            update.status = status;
            update.turns = Some(u64::from(i != 4));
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
        for (failure, tries) in [
            (RunnerError::Busy, 3),
            (RunnerError::Blocked, 3),
            (RunnerError::Unreached("tower".into()), 3),
            (RunnerError::Other("uncertain".into()), 1),
        ] {
            let (mut w, mut part, mut fake, key) = start(options, false);
            fake.fail_sends(failure.clone());
            let update = fake.updates().remove(0);
            part.schedules.observe(&w, fake.id(), &[update], None, 1);
            for (offset, n) in [
                (0, 1),
                (29_999, 1),
                (30_000, 2),
                (89_999, 2),
                (90_000, 3),
                (1_200_000, 3),
            ] {
                tick(&mut w, &mut part, 600_001 + offset);
                assert_eq!(fake.send_attempts(), n.min(tries), "{failure:?} {offset}");
                assert_eq!(part.schedules.observations[&key].sent, 0);
                assert!(w.schedule_runs[&key].result.is_none());
                assert!(
                    !fake
                        .calls()
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|c| matches!(c, Call::Stop(_)))
                );
            }
        }
        for delivery in [Delivery::Unknown, Delivery::NotStarted] {
            let (mut w, mut part, mut fake, key) = start(options, false);
            fake.answer_sends(delivery);
            let update = fake.updates();
            part.schedules.observe(&w, fake.id(), &update, None, 1);
            tick(&mut w, &mut part, 600_001);
            assert!(w.schedule_runs[&key].reminder_pending.is_some());
            part.schedules.reload();
            part.schedules
                .observe(&w, fake.id(), &update, None, 600_002);
            tick(&mut w, &mut part, 1_200_002);
            assert_eq!(fake.send_attempts(), 1);
            assert!(w.schedule_runs[&key].result.is_none());
        }
        session_setup(options);
        start_backoff();
    }

    fn start_backoff() {
        use temet_work_core::schedule::{Cause, Change};
        let (mut w, part, mut fake, key) = start("run='ring'", true);
        limit(&mut w);
        let mut host = Host::new(w, vec![Box::new(part), Box::new(Yard)]);
        host.set_claims(Some(Claims {
            projects: [key.0.clone()].into(),
            global: true,
            ..Default::default()
        }));
        host.handle(
            2,
            Event::ScheduleChanged {
                project: key.0.clone(),
                name: "bell".into(),
                change: Box::new(Change::Triggered {
                    cause: Cause::Signal("tower".into()),
                }),
            },
        )
        .unwrap();
        let calls = fake.starts();
        let starts = || calls.lock().unwrap().len();
        let mut now = 1;
        for (n, delay) in [1, 2, 4, 8, 16, 30, 30].into_iter().enumerate() {
            now += delay * 60_000;
            let e = &host.world().schedule_runs[&key];
            assert_eq!(e.phase, Phase::Retry(now), "{n}: {e:?}");
            assert!(!e.holds_slot() && e.secret.is_none());
            host.flush(now - 1).unwrap();
            assert_eq!(starts(), n + 1);
            assert_eq!(host.world().schedule_runs.len(), 1);
            assert!(
                host.world().schedule_queues[&key.0].entries["bell"]
                    .waiting
                    .is_some()
            );
            if n < 6 {
                fake.fail_next_start(RunnerError::Unreached("tower".into()));
            }
            host.flush(now).unwrap();
            assert_eq!(starts(), n + 2, "{n}: {:?}", host.world().schedule_runs);
        }
        let e = &host.world().schedule_runs[&key];
        assert_eq!(e.phase, Phase::Running);
        let terminal = TerminalId(e.terminal.clone().unwrap());
        fake.end_program(&terminal);
        fake.print_next("missing");
        fake.fail_next_start(RunnerError::Unreached("tower".into()));
        for dt in 1..=3 {
            host.flush(now + dt).unwrap();
        }
        assert_eq!(starts(), 9);
        let second = host
            .world()
            .schedule_runs
            .values()
            .find(|e| e.key() != key)
            .unwrap();
        assert!(
            matches!(second.phase,Phase::Retry(at) if (now+60_001..=now+60_003).contains(&at)),
            "{second:?}"
        );
        assert_eq!(host.world().schedule_runs.len(), 2);
        assert!(
            host.world().schedule_queues[&key.0].entries["bell"]
                .waiting
                .is_none()
        );
    }
}
