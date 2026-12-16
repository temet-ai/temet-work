//! The `[[route]]` tables of the machine file: read, checked against the rest of the file,
//! and shown by `temet-work check`.

use std::collections::{BTreeMap, BTreeSet};

use temet_work_core::World;
use temet_work_core::ids::{MachineId, ProjectId};
use temet_work_core::model::{AgentSpec, Role};
use temet_work_core::route::{Route, Who};
use temet_work_core::settings::Choice;
use temet_work_core::world::LOCAL;

use super::{Config, entries, id_of, only, plain_name, words};

/// One `[[route]]` as the file writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteConf {
    /// Its id, priority and conditions, with no agents and `local` as written.
    pub when: Route,
    /// The agents it allows, by id, first to last.
    pub agents: Vec<String>,
}

/// Why a file's routes are refused: a sentence that holds no more of the file than its
/// routes' ids, and the words of the file it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// What is wrong and what to do, fit for any reader.
    pub said: String,
    /// The file's own words; not for `temet-work check`.
    pub value: Option<String>,
}

impl Refused {
    fn about(said: String, value: impl std::fmt::Display) -> Self {
        Self {
            said,
            value: Some(value.to_string()),
        }
    }
}

impl From<String> for Refused {
    fn from(said: String) -> Self {
        Self { said, value: None }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)?;
        self.value.iter().try_for_each(|v| write!(f, ": {v}"))
    }
}

/// A list that must name something, each once.
fn names(v: &toml::Value, at: &str) -> Result<Vec<String>, Refused> {
    let names = words(v, at)?;
    if names.is_empty() {
        return Err(format!(
            "{at} is empty; leave it out to match everything, or name at least one"
        )
        .into());
    }
    let mut seen = BTreeSet::new();
    match names.iter().find(|n| !seen.insert(n.as_str())) {
        Some(twice) => Err(Refused::about(format!("{at} lists a name twice"), twice)),
        None => Ok(names),
    }
}

/// The `[[route]]` tables of the file.
pub(super) fn read(table: &toml::Table) -> Result<Vec<RouteConf>, Refused> {
    let mut out: Vec<RouteConf> = Vec::new();
    for r in entries(table, "route")? {
        let id = id_of(r, "route")?;
        if !plain_name(&id) {
            let said = "a [[route]]'s id takes letters, digits, -, _ and ., and starts with a \
                        letter or digit";
            return Err(Refused::about(said.into(), id));
        }
        let at = format!("[[route]] {id}");
        only(
            r,
            "route",
            &[
                "id",
                "priority",
                "roles",
                "projects",
                "areas",
                "stages",
                "reviewers",
                "machines",
                "use",
            ],
            &at,
        )
        .map_err(|e| Refused::about(format!("{at} has a key that is not a route's"), e))?;
        if out.iter().any(|o| o.when.id == id) {
            return Err(format!("{at} is listed twice").into());
        }
        let list = |key: &str| {
            r.get(key)
                .map(|v| names(v, &format!("{at} {key}")))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        let agents = list("use")?;
        if agents.is_empty() {
            return Err(
                format!("{at} has no use: list the [[agent]]s it allows, first to last").into(),
            );
        }
        let roles = list("roles")?
            .iter()
            .map(|r| {
                Who::parse(r)
                    .map_err(|e| Refused::about(format!("{at} roles names no such role"), e))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let reviewers = list("reviewers")?;
        if !reviewers.is_empty() && !roles.is_empty() && roles != [Who::Role(Role::Reviewer)] {
            return Err(format!("{at} names reviewers, so its roles can only be reviewer").into());
        }
        let stages = list("stages")?;
        if let Some(who) = roles.iter().find(|w| !matches!(w, Who::Role(_))) {
            let who = who.name();
            if agents.len() > 1 {
                return Err(format!(
                    "{at} is for {who}, which runs one agent: name one in use, or give {who} a \
                     route of its own"
                )
                .into());
            }
            if !stages.is_empty() {
                return Err(
                    format!("{at} is for {who}, which has no stage: leave out stages").into(),
                );
            }
        }
        let priority = match r.get("priority") {
            None => 0,
            Some(v) => v
                .as_integer()
                .ok_or_else(|| format!("{at} priority takes a whole number"))?,
        };
        out.push(RouteConf {
            when: Route {
                priority,
                roles,
                projects: list("projects")?.iter().map(ProjectId::new).collect(),
                areas: list("areas")?.iter().map(ProjectId::new).collect(),
                stages,
                reviewers,
                machines: list("machines")?.iter().map(MachineId::new).collect(),
                agents: Vec::new(),
                id,
            },
            agents,
        });
    }
    Ok(out)
}

impl Config {
    /// Every machine the file works on, this one first.
    fn worked(&self) -> Vec<&str> {
        let mut out = vec![LOCAL];
        let checkouts = self.projects.iter().flat_map(|p| &p.checkouts);
        for m in checkouts.map(|c| c.machine.as_str()) {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }

    /// Whether `machine` may start `runtime`: its entry names no `runtimes`, or names it.
    pub fn may_start(&self, machine: &str, runtime: &str) -> bool {
        self.machines
            .iter()
            .find(|m| m.id == machine)
            .and_then(|m| m.limits.runtimes.as_ref())
            .is_none_or(|rs| rs.iter().any(|r| r == runtime))
    }

    /// The agents `route` allows, each with its ladder.
    pub fn agents_on(&self, route: &RouteConf) -> Vec<AgentSpec> {
        route
            .agents
            .iter()
            .filter_map(|id| self.agents.iter().find(|a| &a.id == id))
            .map(|a| self.spec(a))
            .collect()
    }

    fn repos_in(&self, area: &ProjectId) -> Vec<ProjectId> {
        self.areas
            .iter()
            .filter(|a| a.id == area.0)
            .flat_map(|a| a.projects.iter().map(ProjectId::new))
            .collect()
    }

    /// The machines of the file `route` is for.
    fn machines_of<'a>(&'a self, route: &'a RouteConf) -> Vec<&'a str> {
        if route.when.machines.is_empty() {
            self.worked()
        } else {
            route.when.machines.iter().map(|m| m.0.as_str()).collect()
        }
    }

    /// Refuses a route that names what the file does not list, an agent none of its
    /// machines may start, and two routes of one priority that can match the same start.
    pub(super) fn check_routes(&self) -> Result<(), Refused> {
        let worked = self.worked();
        for r in &self.routes {
            let at = format!("route {}", r.when.id);
            let unlisted = |what: &str, name: &str| {
                let said = format!("{at} names {what} that the file does not list");
                Err(Refused::about(said, name))
            };
            for p in &r.when.projects {
                if !self.projects.iter().any(|x| x.id == p.0) {
                    return unlisted("a project", &p.0);
                }
            }
            for a in &r.when.areas {
                if !self.areas.iter().any(|x| x.id == a.0) {
                    return unlisted("an area", &a.0);
                }
            }
            for id in &r.agents {
                if !self.agents.iter().any(|x| &x.id == id) {
                    return unlisted("an agent", id);
                }
            }
            if let Some(m) = r
                .when
                .machines
                .iter()
                .find(|m| !worked.contains(&m.0.as_str()))
            {
                let said = format!("{at} names a machine with no checkout in the file");
                let value = format!("{m}; a machine is {}", worked.join(", "));
                return Err(Refused::about(said, value));
            }
            let machines = self.machines_of(r);
            for a in self.agents_on(r) {
                if !machines.iter().any(|m| self.may_start(m, &a.runtime)) {
                    let said = format!(
                        "{at} lists an agent none of its machines may start: change its use, or \
                         runtimes in their [[machine]]"
                    );
                    let value = format!("{} runs {} on {}", a.id, a.runtime, machines.join(", "));
                    return Err(Refused::about(said, value));
                }
            }
        }
        for (i, a) in self.routes.iter().enumerate() {
            for b in &self.routes[i + 1..] {
                if a.when.priority == b.when.priority
                    && a.when.overlaps(&b.when, &|area| self.repos_in(area))
                {
                    return Err(format!(
                        "routes {} and {} can both match the same start, and both have priority \
                         {}: give the one to follow a higher priority",
                        a.when.id, b.when.id, a.when.priority
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    /// Each runtime a `[[machine]]` names that this build lacks.
    pub(super) fn runtimes_refused(&self, runtimes: &Choice) -> Vec<String> {
        let mut out = Vec::new();
        for m in &self.machines {
            for r in m.limits.runtimes.iter().flatten() {
                if !runtimes.allowed.contains(r) {
                    out.push(format!(
                        "[[machine]] {} runtimes names {r}, which is not in this build; this \
                         build has: {}",
                        m.id,
                        runtimes.allowed.join(", ")
                    ));
                }
            }
        }
        out
    }

    /// Each route for summaries whose runtime writes none, by the `small` models the
    /// parts gave; none when they gave none.
    pub(super) fn writers_refused(&self, small: &BTreeMap<String, String>) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.routes {
            if small.is_empty() || !r.when.reach().contains(&Who::Summary) {
                continue;
            }
            for a in self.agents_on(r) {
                if !small.contains_key(&a.runtime) {
                    out.push(format!(
                        "route {} gives summaries to agent {}, but {} writes no summaries",
                        r.when.id, a.id, a.runtime
                    ));
                }
            }
        }
        out
    }

    /// What `summary_model` gives summaries on this machine, ahead of every route; empty
    /// when the file does not set it.
    pub(crate) fn summaries_text(&self, world: &World) -> String {
        let set = self.settings.as_ref().and_then(|s| s.get("summary_model"));
        let Some(set) = set.and_then(toml::Value::as_str) else {
            return String::new();
        };
        let default = world.catalog.get("runtime").and_then(|c| c.default.clone());
        let named = set.split_once(':').map(|(runtime, _)| runtime.to_string());
        let why = match named.or(default) {
            Some(r) if !self.may_start(LOCAL, &r) => {
                format!("cannot start: this machine may not start {r}")
            }
            Some(r) if !world.small_models.is_empty() && !world.small_models.contains_key(&r) => {
                format!("cannot start: {r} writes no summaries")
            }
            _ => "ahead of every route".to_string(),
        };
        format!("Summaries\n  summary_model {set}: {why}\n")
    }

    /// The routes as the daemon follows them, the highest priority first: what each is
    /// for, what it starts on each machine and what can never be used. `program` gives
    /// the command line an agent starts.
    pub(crate) fn routes_text(&self, program: &dyn Fn(&str) -> String) -> String {
        let mut order: Vec<&RouteConf> = self.routes.iter().collect();
        order.sort_by_key(|r| std::cmp::Reverse(r.when.priority));
        let mut out = String::new();
        for (n, r) in order.iter().enumerate() {
            out.push_str(&format!(
                "  {}: priority {}; {}; use {}\n",
                r.when.id,
                r.when.priority,
                conditions(&r.when),
                r.agents.join(", then ")
            ));
            if !r.when.stages.is_empty() || !r.when.reviewers.is_empty() {
                out.push_str(
                    "    stage and reviewer names are not checked here; temet-work settings ISSUE \
                     says which starts no route matches\n",
                );
            }
            if let Some(over) = order[..n]
                .iter()
                .find(|o| o.when.covers(&r.when, &|area| self.repos_in(area)))
            {
                out.push_str(&format!(
                    "    never used: route {} matches all of it with a higher priority\n",
                    over.when.id
                ));
                continue;
            }
            let specs = self.agents_on(r);
            for machine in self.machines_of(r) {
                let on = if machine == LOCAL {
                    "this machine"
                } else {
                    machine
                };
                let may: Vec<&AgentSpec> = specs
                    .iter()
                    .filter(|a| self.may_start(machine, &a.runtime))
                    .collect();
                let Some(first) = may.first() else {
                    out.push_str(&format!(
                        "    on {on}: nothing starts, its runtimes leave out every agent\n"
                    ));
                    continue;
                };
                let starts = if r.when.reach().iter().any(|w| matches!(w, Who::Role(_))) {
                    program(&first.id)
                } else {
                    let effort = first.effort.iter().map(|e| format!(" {e}"));
                    format!(
                        "{} {}{}",
                        first.runtime,
                        first.model,
                        effort.collect::<String>()
                    )
                };
                out.push_str(&format!("    on {on}: {}: {starts}\n", first.id));
                for (k, a) in may.iter().enumerate().skip(1) {
                    if may[..k].iter().any(|b| b.runtime == a.runtime) {
                        out.push_str(&format!(
                            "      {}: never used there, {} runs {} before it\n",
                            a.id,
                            may[..k]
                                .iter()
                                .find(|b| b.runtime == a.runtime)
                                .map_or("", |b| b.id.as_str()),
                            a.runtime
                        ));
                    } else {
                        out.push_str(&format!(
                            "      {}: only for an issue, workflow or experiment that names {}\n",
                            a.id, a.runtime
                        ));
                    }
                }
            }
            for a in &specs {
                let ladder: Vec<&str> =
                    std::iter::successors(a.escalate_to.as_deref(), |a| a.escalate_to.as_deref())
                        .map(|a| a.id.as_str())
                        .collect();
                if !ladder.is_empty() {
                    out.push_str(&format!(
                        "    {} escalates to {}\n",
                        a.id,
                        ladder.join(", then ")
                    ));
                }
            }
        }
        out
    }

    /// Each agent a route may start for `who`, ladders included, with the route's id.
    pub(crate) fn route_agents(&self, who: Who) -> Vec<(String, AgentSpec)> {
        self.routes
            .iter()
            .filter(|r| r.when.reach().contains(&who))
            .flat_map(|r| {
                let id = r.when.id.clone();
                let agents = self.agents_on(r);
                let all: Vec<AgentSpec> = Route {
                    agents,
                    ..Route::default()
                }
                .ladders()
                .cloned()
                .collect();
                all.into_iter().map(move |a| (id.clone(), a))
            })
            .collect()
    }
}

/// What `r` is for, in words.
fn conditions(r: &Route) -> String {
    let mut out = Vec::new();
    let mut add = |what: &str, names: Vec<&str>| {
        if !names.is_empty() {
            out.push(format!("{what} {}", names.join(", ")));
        }
    };
    add("roles", r.roles.iter().map(|r| r.name()).collect());
    add(
        "projects",
        r.projects.iter().map(|p| p.0.as_str()).collect(),
    );
    add("areas", r.areas.iter().map(|p| p.0.as_str()).collect());
    add("stages", r.stages.iter().map(String::as_str).collect());
    add(
        "reviewers",
        r.reviewers.iter().map(String::as_str).collect(),
    );
    add(
        "machines",
        r.machines.iter().map(|m| m.0.as_str()).collect(),
    );
    if out.is_empty() {
        "every start".into()
    } else {
        out.join("; ")
    }
}
