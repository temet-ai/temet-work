//! Read the author's checkouts together before an automatic stop.

use super::{
    AgentId, AgentState, BTreeMap, Called, Duration, IssueId, Message, Next, Outcome, Program,
    ProjectId, Role, RunnerError, Runners, Scope, Status, Stop, Work, World, brief,
};
use temet_work_world::model::Agent;

/// The name passed to the shell in place of a script file.
pub const SCRIPT_NAME: &str = "check-unpushed";

const SCRIPT: &str = r#"inspect() (
  cd "$1" || exit 1
  [ -e .git ] || exit 0
  changes=$(git --no-optional-locks status --porcelain --untracked-files=all) || exit 1
  dirty=0
  if [ -n "$changes" ]; then dirty=$(printf '%s\n' "$changes" | wc -l); fi
  meta=$(git rev-parse --absolute-git-dir) || exit 1
  progress=0
  if [ -d "$meta/rebase-merge" ] || [ -d "$meta/rebase-apply" ] || [ -f "$meta/MERGE_HEAD" ]; then progress=1; fi
  head=$(git rev-parse --verify HEAD 2>/dev/null) || head=-
  ahead=0
  if [ "$head" != - ]; then
    ref="refs/remotes/origin/$2"
    if [ -z "$2" ] || ! git show-ref --verify --quiet "$ref"; then
      current=$(git symbolic-ref --quiet --short HEAD) || current=
      ref="refs/remotes/origin/$current"
    fi
    if git show-ref --verify --quiet "$ref"; then
      ahead=$(git rev-list --count "$ref..$head") || exit 1
    elif [ -n "$(git for-each-ref --count=1 --format='%(refname)' refs/remotes/origin)" ]; then
      ahead=$(git rev-list --count "$head" --not --remotes=origin) || exit 1
    fi
  fi
  printf 'unpushed %s %s %s %s %s\n' "$i" "$dirty" "$ahead" "$progress" "$head"
)
i=0
while [ "$#" -ge 2 ]; do
  inspect "$1" "$2" || printf 'unreadable %s\n' "$i"
  shift 2
  i=$((i+1))
done"#;

/// The checkout and the pull request branch to compare it to.
pub struct Target {
    /// The repository the checkout belongs to.
    pub project: ProjectId,
    /// Absolute path on the author's machine.
    pub path: String,
    /// The pull request branch when one is recorded.
    pub branch: Option<String>,
}

/// One read of each checkout, using only its local git data.
pub fn check(targets: &[Target]) -> Program {
    let mut argv = vec!["sh".into(), "-c".into(), SCRIPT.into(), SCRIPT_NAME.into()];
    for target in targets {
        argv.push(target.path.clone());
        argv.push(target.branch.clone().unwrap_or_default());
    }
    Program {
        argv,
        env: vec![
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            ("GIT_NO_LAZY_FETCH".into(), "1".into()),
        ],
    }
}

fn targets(world: &World, a: &Agent, issue: &IssueId) -> Vec<Target> {
    let mut folders = a.held.as_slice();
    if folders.is_empty() {
        folders = a.folder.as_slice();
    }
    folders
        .iter()
        .filter_map(|id| world.folders.get(id))
        .filter(|f| f.machine == a.machine && f.holder.as_ref().is_none_or(|i| i == issue))
        .map(|f| Target {
            project: f.project.clone(),
            path: f.work_path().into(),
            branch: world
                .issues
                .get(issue)
                .and_then(|i| i.branches.get(&f.project))
                .cloned(),
        })
        .collect()
}

#[derive(Default)]
struct Findings {
    reasons: Vec<String>,
    heads: BTreeMap<ProjectId, String>,
    dirty: bool,
    unreadable: bool,
}

impl Findings {
    fn parse(output: &str, targets: &[Target]) -> Self {
        let mut found = Self::default();
        for line in output.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if matches!(fields.first(), Some(&"unreadable")) {
                found.unreadable = true;
                continue;
            }
            let ["unpushed", index, dirty, ahead, progress, head] = fields.as_slice() else {
                continue;
            };
            let Some(target) = index.parse::<usize>().ok().and_then(|i| targets.get(i)) else {
                continue;
            };
            let (Ok(dirty), Ok(ahead)) = (dirty.parse::<u64>(), ahead.parse::<u64>()) else {
                found.unreadable = true;
                continue;
            };
            let mut reasons = Vec::new();
            if dirty != 0 {
                reasons.push(format!(
                    "{dirty} uncommitted {}",
                    if dirty == 1 { "file" } else { "files" }
                ));
            }
            if *progress == "1" {
                reasons.push(String::from("a merge or rebase in progress"));
            }
            if !reasons.is_empty() {
                found.dirty = true;
            }
            if ahead != 0 {
                reasons.push(format!(
                    "{ahead} unpushed {}",
                    if ahead == 1 { "commit" } else { "commits" }
                ));
                if *head == "-"
                    || found
                        .heads
                        .insert(target.project.clone(), head.to_string())
                        .is_some()
                {
                    found.dirty = true;
                }
            }
            if !reasons.is_empty() {
                found
                    .reasons
                    .push(format!("{} in {}", reasons.join(" and "), target.project));
            }
        }
        found
    }

    fn pushed(&self, world: &World, issue: &IssueId) -> bool {
        !self.dirty
            && !self.unreadable
            && !self.heads.is_empty()
            && world
                .issues
                .get(issue)
                .is_some_and(|i| self.heads.iter().all(|(p, h)| i.heads.get(p) == Some(h)))
    }
}

enum Phase {
    Checking,
    Telling(u64),
    Waiting,
    Rechecking,
}

#[derive(Default)]
struct Turns {
    working: bool,
    finished: bool,
    /// The last completion accounted for, including a status whose count is still to come.
    through: Option<u64>,
}

impl Turns {
    fn observe(&mut self, status: &Status, turns: Option<u64>) {
        match status {
            Status::Working => {
                self.working = true;
                self.through = self.through.or(turns);
            }
            Status::Between | Status::Error { .. } => {
                if self.working {
                    self.working = false;
                    self.finished = true;
                    self.through = self.through.map(|n| n.saturating_add(1));
                }
                if let Some(n) = turns {
                    self.finished |= self.through.is_some_and(|last| n > last);
                    self.through = self.through.max(Some(n));
                }
            }
            _ => {}
        }
    }
}

/// One automatic stop waiting for its author's changes.
pub(super) struct Wait {
    issue: IssueId,
    stop: Stop,
    phase: Phase,
    turns: Turns,
    minutes: u64,
    deadline: u64,
    targets: Vec<Target>,
    found: Findings,
}

impl Wait {
    pub(super) fn ask(&mut self) {
        self.stop = Stop::Asked;
    }

    pub(super) fn message(&self, id: u64) -> bool {
        matches!(self.phase, Phase::Telling(n) if n == id)
    }

    pub(super) fn sending(&mut self, turns: Option<u64>) {
        self.turns = Turns {
            through: turns,
            ..Default::default()
        };
    }

    pub(super) fn sent(&mut self, id: u64) {
        if self.message(id) {
            self.phase = Phase::Waiting;
        }
    }

    pub(super) fn observe(&mut self, status: &Status, turns: Option<u64>) {
        self.turns.observe(status, turns);
    }

    fn current(&self, world: &World, a: &Agent) -> bool {
        a.state != AgentState::Ended
            && a.issue.as_ref() == Some(&self.issue)
            && match self.stop {
                Stop::Asked => world.looks_after(&a.id) || world.must_let_go(a),
                _ => world.looks_after(&a.id) && world.reminds(a),
            }
    }
}

impl Runners {
    pub(super) fn forget_wait(&mut self, agent: &str) {
        if let Some(wait) = self.unpushed.remove(agent) {
            self.outbox.retain(|m| !wait.message(m.id));
        }
    }

    fn inspect(&mut self, world: &World, a: &Agent, targets: &[Target]) -> Option<Work> {
        let runner = self
            .pick(
                world,
                &world.agent_scope(&a.group, a.issue.as_ref()),
                Role::Author,
            )
            .ok()?;
        let program = check(targets);
        let agent = a.id.clone();
        let lost = agent.clone();
        Some(self.git_work(
            runner,
            &a.machine,
            None,
            move |held, on| Called::Unpushed {
                agent,
                result: held.exec_within(on, &program, Duration::from_secs(30)),
            },
            move |e| Called::Unpushed {
                agent: lost,
                result: Err(e),
            },
        ))
    }

    pub(super) fn before_stop(
        &mut self,
        world: &World,
        a: &Agent,
        stop: Stop,
        now_ms: u64,
    ) -> Option<Work> {
        if a.role != Role::Author
            || a.state == AgentState::Ended
            || world.person_stopped(&a.id).is_some()
        {
            return None;
        }
        let issue = a.issue.as_ref()?;
        let minutes = world.number_at(&Scope::Task(issue.clone()), None, "unpushed_wait");
        if minutes == 0 {
            return None;
        }
        let targets = targets(world, a, issue);
        if targets.is_empty() {
            return None;
        }
        let work = self.inspect(world, a, &targets)?;
        self.unpushed.insert(
            a.id.0.clone(),
            Wait {
                issue: issue.clone(),
                stop,
                phase: Phase::Checking,
                turns: Turns::default(),
                minutes,
                deadline: now_ms.saturating_add(minutes.saturating_mul(60_000)),
                targets,
                found: Findings::default(),
            },
        );
        Some(work)
    }

    fn finish_wait(&mut self, agent: &str, stop: Stop) -> Option<Work> {
        self.forget_wait(agent);
        if self.stopping.contains(agent) {
            return None;
        }
        let (i, terminal) = self.terminals.get(agent)?.clone();
        Some(self.stop_work(agent, i, terminal, stop))
    }

    pub(super) fn checked_author(
        &mut self,
        world: &World,
        id: &AgentId,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        let name = &id.0;
        let Some(entry) = self.unpushed.get_mut(name) else {
            return Outcome::done();
        };
        if world.person_stopped(id).is_some() {
            return self
                .finish_wait(name, Stop::Asked)
                .map_or_else(Outcome::done, Outcome::later);
        }
        if world
            .agents
            .get(id)
            .is_none_or(|a| !entry.current(world, a))
            || !self.terminals.contains_key(name)
        {
            self.forget_wait(name);
            return Outcome::done();
        }
        let mut found = match result {
            Ok(out) => Findings::parse(&out, &entry.targets),
            Err(e) => {
                eprintln!("cannot read {id}'s work before stopping: {e}");
                Findings {
                    unreadable: true,
                    ..Default::default()
                }
            }
        };
        let recheck = matches!(entry.phase, Phase::Rechecking);
        if found.unreadable {
            eprintln!("not all of {id}'s work could be read before stopping");
            if recheck && now_ms < entry.deadline {
                entry.phase = Phase::Waiting;
                return Outcome::done();
            }
        }
        if found.reasons.is_empty() || found.pushed(world, &entry.issue) || now_ms >= entry.deadline
        {
            let stop = entry.stop;
            return self
                .finish_wait(name, stop)
                .map_or_else(Outcome::done, Outcome::later);
        }
        let reason = std::mem::take(&mut found.reasons).join(", ");
        entry.found = found;
        if recheck {
            entry.phase = Phase::Waiting;
            return Outcome::done();
        }
        self.serial += 1;
        entry.phase = Phase::Telling(self.serial);
        self.outbox.push(Message {
            prompt: None,
            id: self.serial,
            agent: name.clone(),
            issue: Some(entry.issue.clone()),
            text: brief::before_author_stop(&entry.issue, &reason, entry.minutes),
            tells: false,
            upto: 0,
            briefs: false,
            hears: None,
            sending: false,
            review: None,
            reminder: false,
        });
        self.deliver_to(world, name)
    }

    pub(super) fn pending_stops(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let mut work = Vec::new();
        for name in self.unpushed.keys().cloned().collect::<Vec<_>>() {
            let id = AgentId::new(name.clone());
            let Some(a) = world.agents.get(&id).filter(|_| {
                self.terminals.contains_key(&name) && seen.get(&id) != Some(&AgentState::Ended)
            }) else {
                self.forget_wait(&name);
                continue;
            };
            if world.person_stopped(&id).is_some() {
                work.extend(self.finish_wait(&name, Stop::Asked));
                continue;
            }
            let Some(entry) = self.unpushed.get(&name) else {
                continue;
            };
            if !entry.current(world, a) {
                self.forget_wait(&name);
                continue;
            }
            if now_ms >= entry.deadline || entry.found.pushed(world, &entry.issue) {
                let stop = entry.stop;
                work.extend(self.finish_wait(&name, stop));
                continue;
            }
            next.at(entry.deadline);
            if matches!(entry.phase, Phase::Waiting) && entry.turns.finished {
                let current = targets(world, a, &entry.issue);
                let same_folders = current
                    .iter()
                    .map(|t| (&t.project, &t.path))
                    .eq(entry.targets.iter().map(|t| (&t.project, &t.path)));
                let read = if same_folders {
                    self.inspect(world, a, &current)
                } else {
                    None
                };
                if let Some(wait) = self.unpushed.get_mut(&name) {
                    wait.turns.finished = false;
                    if let Some(read) = read {
                        wait.targets = current;
                        wait.phase = Phase::Rechecking;
                        work.push(read);
                    }
                }
            }
        }
        work
    }
}
