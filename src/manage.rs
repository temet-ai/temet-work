//! A command that changes the machine's projects, groups or agents, as an edit of the
//! machine file's text that keeps its comments and order, and the file written from what the
//! daemon holds when it has none to edit.

use temet_work_core::World;
use temet_work_core::files::{self, Authors, File};
use temet_work_core::machine::MachineChange;
use temet_work_core::model::{FolderKind, Step};
use temet_work_core::world::LOCAL;

/// The machine file after one change, and what the change did.
#[derive(Debug, PartialEq, Eq)]
pub struct Edited {
    /// The whole file.
    pub text: String,
    /// What was done, in a line a person reads.
    pub done: String,
}

/// `text`, the machine file, with `change` made to it.
pub fn edit(text: &str, change: &MachineChange) -> Result<Edited, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        format!(
            "the machine file does not parse: {}",
            e.to_string().trim().replace('\n', " ")
        )
    })?;
    let mut doc = Doc::new(text);
    let missing = |kind: &str, id: &str| format!("the machine file has no [[{kind}]] {id}");
    let listed = |kind: &str, id: &str| entries(&table, kind).any(|e| string(e, "id") == Some(id));
    let done = match change {
        MachineChange::ProjectRemove { id } => {
            if !listed("project", id) {
                return Err(missing("project", id));
            }
            remove_project(&mut doc, &table, id)
        }
        MachineChange::ProjectSet { id, authors, path } => {
            if !listed("project", id) {
                return Err(missing("project", id));
            }
            if let Some(a) = authors {
                let value = match Authors::parse(a)? {
                    Authors::Main => files::quote("main"),
                    Authors::Worktrees(n) => n.to_string(),
                };
                doc.set("project", id, "authors", &value);
            }
            if let Some(p) = path {
                doc.remove_key("project", id, "folders_in");
                doc.set("project", id, "path", &files::quote(p));
            }
            format!("changed project {id}")
        }
        MachineChange::GroupAdd {
            id,
            name,
            projects,
            milestones,
            does,
            agent,
        } => {
            if listed("group", id) {
                return Err(format!("the machine file already has a [[group]] {id}"));
            }
            let mut keys = vec![("id", files::quote(id))];
            if let Some(name) = name {
                keys.push(("name", files::quote(name)));
            }
            keys.push(("projects", list(projects)));
            if !milestones.is_empty() {
                keys.push(("milestones", list(milestones)));
            }
            keys.push(("does", list(does)));
            keys.push(("agent", files::quote(agent)));
            doc.append("group", &keys);
            format!("added group {id}")
        }
        MachineChange::GroupRemove { id } => {
            if !listed("group", id) {
                return Err(missing("group", id));
            }
            doc.remove("group", id);
            format!("removed group {id}")
        }
        MachineChange::GroupSet {
            id,
            name,
            projects,
            milestones,
            does,
            agent,
        } => {
            if !listed("group", id) {
                return Err(missing("group", id));
            }
            if let Some(name) = name {
                doc.set("group", id, "name", &files::quote(name));
            }
            for (key, items) in [
                ("projects", projects),
                ("milestones", milestones),
                ("does", does),
            ] {
                if let Some(items) = items {
                    doc.set("group", id, key, &list(items));
                }
            }
            if let Some(agent) = agent {
                doc.set("group", id, "agent", &files::quote(agent));
            }
            format!("changed group {id}")
        }
        MachineChange::AgentAdd {
            id,
            runtime,
            model,
            effort,
        } => {
            if listed("agent", id) {
                return Err(format!("the machine file already has an [[agent]] {id}"));
            }
            let mut keys = vec![
                ("id", files::quote(id)),
                ("runtime", files::quote(runtime)),
                ("model", files::quote(model)),
            ];
            if let Some(effort) = effort {
                keys.push(("effort", files::quote(effort)));
            }
            doc.append("agent", &keys);
            format!("added agent {id}")
        }
        MachineChange::AgentRemove { id } => {
            if !listed("agent", id) {
                return Err(missing("agent", id));
            }
            let naming = naming(&table, id);
            if !naming.is_empty() {
                return Err(format!(
                    "agent {id} is still named by {}; change what it names first",
                    naming.join(", ")
                ));
            }
            doc.remove("agent", id);
            format!("removed agent {id}")
        }
        MachineChange::AgentSet {
            id,
            runtime,
            model,
            effort,
        } => {
            if !listed("agent", id) {
                return Err(missing("agent", id));
            }
            for (key, value) in [("runtime", runtime), ("model", model)] {
                if let Some(value) = value {
                    doc.set("agent", id, key, &files::quote(value));
                }
            }
            match effort {
                Some(e) if e.is_empty() => doc.remove_key("agent", id, "effort"),
                Some(e) => doc.set("agent", id, "effort", &files::quote(e)),
                None => {}
            }
            format!("changed agent {id}")
        }
    };
    Ok(Edited {
        text: doc.text(),
        done,
    })
}

/// The entries of the array of tables `kind` in `table`.
fn entries<'a>(table: &'a toml::Table, kind: &str) -> impl Iterator<Item = &'a toml::Table> {
    table
        .get(kind)
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
}

fn string<'a>(entry: &'a toml::Table, key: &str) -> Option<&'a str> {
    entry.get(key).and_then(toml::Value::as_str)
}

/// `items` as a TOML array of strings.
fn list(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|i| files::quote(i))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Who still names agent `id`: the groups that run it and the agents that escalate to it.
fn naming(table: &toml::Table, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    for g in entries(table, "group") {
        let per_role = g
            .get("agents")
            .and_then(toml::Value::as_table)
            .is_some_and(|t| t.values().any(|v| v.as_str() == Some(id)));
        if string(g, "agent") == Some(id) || per_role {
            out.push(format!("group {}", string(g, "id").unwrap_or_default()));
        }
    }
    for a in entries(table, "agent") {
        if string(a, "escalate_to") == Some(id) {
            out.push(format!("agent {}", string(a, "id").unwrap_or_default()));
        }
    }
    out
}

/// Takes a project out of the file, with its milestone tables and its id in every group's
/// and area's list.
fn remove_project(doc: &mut Doc, table: &toml::Table, id: &str) -> String {
    doc.remove("project", id);
    let mut also = Vec::new();
    for kind in ["group", "area"] {
        for entry in entries(table, kind) {
            let Some(projects) = entry.get("projects").and_then(toml::Value::as_array) else {
                continue;
            };
            if projects.iter().any(|p| p.as_str() == Some(id)) {
                let own = string(entry, "id").unwrap_or_default();
                let rest: Vec<String> = projects
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .filter(|p| *p != id)
                    .map(str::to_string)
                    .collect();
                doc.set(kind, own, "projects", &list(&rest));
                also.push(format!("{kind} {own}"));
            }
        }
    }
    let milestones = entries(table, "milestone")
        .filter(|m| string(m, "of") == Some(id))
        .count();
    for _ in 0..milestones {
        doc.remove_where("milestone", "of", id);
    }
    let mut done = format!("removed project {id}");
    if !also.is_empty() {
        done.push_str(&format!("; took it out of {}", also.join(", ")));
    }
    if milestones > 0 {
        done.push_str(&format!(
            "; removed its {milestones} [[milestone]] table(s)"
        ));
    }
    done
}

/// A machine file as lines, edited one entry and one key at a time so every other line, comment
/// and blank line stays as it is.
struct Doc {
    lines: Vec<String>,
}

/// Where an entry's lines are: its leading comment from `first`, its header at `start`, its own
/// keys until `own_end`, and its sub-tables until `end`.
struct Span {
    first: usize,
    start: usize,
    own_end: usize,
    end: usize,
}

impl Doc {
    fn new(text: &str) -> Self {
        Self {
            lines: text.lines().map(str::to_string).collect(),
        }
    }

    fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    /// The headers of the file in order: where each is, whether it is `[[name]]`, and its name.
    /// A multi-line value is skipped whole, so a line of it never reads as a header.
    fn headers(&self) -> Vec<(usize, bool, String)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.lines.len() {
            let line = self.lines[at].trim();
            if let Some(rest) = line.strip_prefix("[[") {
                let name = rest.split("]]").next().unwrap_or_default().trim();
                out.push((at, true, name.to_string()));
            } else if let Some(rest) = line.strip_prefix('[') {
                let name = rest.split(']').next().unwrap_or_default().trim();
                out.push((at, false, name.to_string()));
            } else if line.contains('=') {
                at = self.value(at).end;
            }
            at += 1;
        }
        out
    }

    /// The value that starts on line `at` after its `=`: its last line, its text and the
    /// comment after it with the spaces before it.
    fn value(&self, at: usize) -> Value {
        let mut end = at;
        let mut depth = 0_i32;
        let mut comment = String::new();
        let mut rest = self.lines[at]
            .split_once('=')
            .map_or("", |(_, v)| v)
            .to_string();
        loop {
            let mut quote: Option<char> = None;
            let mut escaped = false;
            for (i, c) in rest.char_indices() {
                match quote {
                    Some(q) => {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' && q == '"' {
                            escaped = true;
                        } else if c == q {
                            quote = None;
                        }
                    }
                    None => match c {
                        '"' | '\'' => quote = Some(c),
                        '[' | '{' => depth += 1,
                        ']' | '}' => depth -= 1,
                        '#' => {
                            let before = rest[..i].trim_end().len();
                            comment = rest[before..].to_string();
                            rest.truncate(before);
                            break;
                        }
                        _ => {}
                    },
                }
            }
            if depth > 0 && end + 1 < self.lines.len() {
                end += 1;
                rest = self.lines[end].clone();
            } else {
                break;
            }
        }
        Value { end, comment }
    }

    /// Where the entry `kind` with `id` is.
    fn span(&self, kind: &str, key: &str, id: &str) -> Option<Span> {
        let headers = self.headers();
        let own = |name: &str| name.starts_with(&format!("{kind}."));
        for (n, (start, array, name)) in headers.iter().enumerate() {
            if !array || name != kind {
                continue;
            }
            let own_end = headers.get(n + 1).map_or(self.lines.len(), |h| h.0);
            let end = headers[n + 1..]
                .iter()
                .find(|(_, _, name)| !own(name))
                .map_or(self.lines.len(), |h| h.0);
            let found = (start + 1..own_end).find_map(|i| {
                let (k, v) = self.lines[i].split_once('=')?;
                (k.trim() == key).then(|| {
                    let raw = v.trim();
                    let raw = raw.split('#').next().unwrap_or_default().trim();
                    raw.trim_matches(['"', '\'']) == id
                })
            });
            if found == Some(true) {
                let mut first = *start;
                while first > 0 && self.lines[first - 1].trim_start().starts_with('#') {
                    first -= 1;
                }
                return Some(Span {
                    first,
                    start: *start,
                    own_end,
                    end,
                });
            }
        }
        None
    }

    /// The line of `key` among the entry's own keys.
    fn key_line(&self, span: &Span, key: &str) -> Option<usize> {
        (span.start + 1..span.own_end).find(|&i| {
            self.lines[i]
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key)
        })
    }

    /// Sets `key` of entry `id` of `kind` to `value`, which is TOML text, keeping the comment
    /// after the old value; a new key gets the comment the file's keys carry.
    fn set(&mut self, kind: &str, id: &str, key: &str, value: &str) {
        let Some(span) = self.span(kind, "id", id) else {
            return;
        };
        match self.key_line(&span, key) {
            Some(at) => {
                let old = self.value(at);
                let indent =
                    &self.lines[at][..self.lines[at].len() - self.lines[at].trim_start().len()];
                let line = format!("{indent}{key} = {value}{}", old.comment);
                self.lines.splice(at..=old.end, [line]);
            }
            None => {
                let mut after = span.start;
                for i in span.start + 1..span.own_end {
                    if !self.lines[i].trim().is_empty()
                        && !self.lines[i].trim_start().starts_with('#')
                    {
                        after = self.value(i).end;
                    }
                }
                self.lines.insert(after + 1, entry_line(kind, key, value));
            }
        }
    }

    fn remove_key(&mut self, kind: &str, id: &str, key: &str) {
        if let Some(span) = self.span(kind, "id", id)
            && let Some(at) = self.key_line(&span, key)
        {
            let end = self.value(at).end;
            self.lines.drain(at..=end);
        }
    }

    /// Takes entry `id` of `kind` out, with its leading comment and sub-tables.
    fn remove(&mut self, kind: &str, id: &str) {
        self.remove_where(kind, "id", id);
    }

    /// Takes out the first entry of `kind` whose `key` is `id`.
    fn remove_where(&mut self, kind: &str, key: &str, id: &str) {
        let Some(span) = self.span(kind, key, id) else {
            return;
        };
        let blank = |i: usize| self.lines.get(i).is_some_and(|l| l.trim().is_empty());
        let mut end = span.end;
        if blank(end) && span.first > 0 && blank(span.first - 1) {
            end += 1;
        }
        self.lines.drain(span.first..end);
    }

    /// Adds `[[kind]]` with `keys` at the end of the file, each with the comment the file's
    /// keys carry.
    fn append(&mut self, kind: &str, keys: &[(&str, String)]) {
        if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[[{kind}]]"));
        for (key, value) in keys {
            self.lines.push(entry_line(kind, key, value));
        }
    }
}

/// What [`Doc::value`] found.
struct Value {
    end: usize,
    comment: String,
}

/// `key = value` with the comment the file's keys of `kind` carry.
fn entry_line(kind: &str, key: &str, value: &str) -> String {
    let comment = files::comment(File::Machine, kind, key);
    if comment.is_empty() {
        format!("{key} = {value}")
    } else {
        format!("{key} = {value}  # {comment}")
    }
}

/// A machine file written from what the daemon holds, for a daemon that starts with none:
/// its projects with their checkouts, areas, agents and groups. Settings, accounts and
/// variants live in no event and are not written.
pub fn from_world(world: &World) -> String {
    let mut out = String::from(
        "# Written by temet-workd from what it holds; edit it here or change it with\n\
         # temet-work project, group and agent.\n\n",
    );
    for p in world.projects.values().filter(|p| !p.leaving) {
        let here: Vec<_> = world
            .folders
            .values()
            .filter(|f| f.project == p.id && !f.leaving && f.machine.0 == LOCAL)
            .collect();
        let (authors, path) = authors_and_path(&here);
        out.push_str(&files::write_machine_project(&files::MachineProject {
            id: p.id.0.clone(),
            repo: format!("{}:{}", p.code_host, p.repo),
            path,
            authors,
        }));
        let mut machines: Vec<&str> = world
            .folders
            .values()
            .filter(|f| f.project == p.id && !f.leaving && f.machine.0 != LOCAL)
            .map(|f| f.machine.0.as_str())
            .collect();
        machines.sort_unstable();
        machines.dedup();
        for machine in machines {
            let there: Vec<_> = world
                .folders
                .values()
                .filter(|f| f.project == p.id && !f.leaving && f.machine.0 == machine)
                .collect();
            let (authors, path) = authors_and_path(&there);
            out.push_str(&format!(
                "\n[[project.checkout]]\nmachine = {}\npath = {}\nauthors = {authors}\n",
                files::quote(machine),
                files::quote(&path),
            ));
        }
        out.push('\n');
    }
    for a in world.areas.values() {
        let list = a
            .projects
            .iter()
            .map(|p| files::quote(&p.0))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "[[area]]\nid = {}\nname = {}\nprojects = [{list}]\n",
            files::quote(&a.id.0),
            files::quote(&a.name),
        ));
        if !a.tracker.is_empty() {
            out.push_str(&format!(
                "tracker = {}\ntracker_project = {}\n",
                files::quote(&a.tracker),
                files::quote(&a.tracker_name)
            ));
        }
        out.push('\n');
    }
    let mut agents: Vec<temet_work_core::model::AgentSpec> = world
        .listed_agents
        .iter()
        .map(|a| temet_work_core::model::AgentSpec {
            id: a.id.clone(),
            runtime: a.runtime.clone(),
            model: a.model.clone(),
            effort: a.effort.clone(),
            escalate_to: a.escalate_to.as_ref().map(|to| {
                Box::new(temet_work_core::model::AgentSpec {
                    id: to.clone(),
                    runtime: String::new(),
                    model: String::new(),
                    effort: None,
                    escalate_to: None,
                })
            }),
        })
        .collect();
    for g in world.groups.values().filter(|g| !g.leaving) {
        for spec in g.agents.values() {
            let mut at = Some(spec);
            while let Some(s) = at {
                if !agents.iter().any(|a| a.id == s.id) {
                    agents.push(s.clone());
                }
                at = s.escalate_to.as_deref();
            }
        }
    }
    agents.sort_by(|a, b| a.id.cmp(&b.id));
    for a in agents {
        out.push_str(&files::write_agent(&files::NewAgent {
            id: a.id.clone(),
            runtime: a.runtime.clone(),
            model: a.model.clone(),
            effort: a.effort.clone(),
        }));
        if let Some(next) = &a.escalate_to {
            out.push_str(&format!("escalate_to = {}\n", files::quote(&next.id)));
        }
        out.push('\n');
    }
    for g in world.groups.values().filter(|g| !g.leaving) {
        let list = |items: Vec<String>| {
            format!(
                "[{}]",
                items
                    .iter()
                    .map(|i| files::quote(i))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        out.push_str(&format!(
            "[[group]]\nid = {}\nname = {}\nprojects = {}\n",
            files::quote(&g.id.0),
            files::quote(&g.name),
            list(g.projects.iter().map(|p| p.0.clone()).collect()),
        ));
        if !g.areas.is_empty() {
            out.push_str(&format!(
                "areas = {}\n",
                list(g.areas.iter().map(|a| a.0.clone()).collect())
            ));
        }
        if !g.milestones.is_empty() {
            out.push_str(&format!(
                "milestones = {}\n",
                list(g.milestones.iter().map(|m| m.0.clone()).collect())
            ));
        }
        out.push_str(&format!(
            "does = {}\n",
            list(g.does.iter().map(|s: &Step| s.name().to_string()).collect())
        ));
        let mut roles: Vec<(&str, &str)> = g
            .agents
            .iter()
            .map(|(role, a)| (role.name(), a.id.as_str()))
            .collect();
        roles.sort_unstable();
        let mut ids: Vec<&str> = roles.iter().map(|(_, a)| *a).collect();
        ids.dedup();
        if g.refining_at_once != 1 {
            out.push_str(&format!("refining_at_once = {}\n", g.refining_at_once));
        }
        if let [only] = ids.as_slice() {
            out.push_str(&format!("agent = {}\n", files::quote(only)));
        } else if !roles.is_empty() {
            out.push_str("\n[group.agents]\n");
            for (role, agent) in roles {
                out.push_str(&format!("{role} = {}\n", files::quote(agent)));
            }
        }
        out.push('\n');
    }
    out
}

/// How a project is worked in `folders`, and where its checkout is.
fn authors_and_path(folders: &[&temet_work_core::model::Folder]) -> (Authors, String) {
    match folders.iter().find(|f| f.kind == FolderKind::Main) {
        Some(f) => (Authors::Main, f.path.clone()),
        None => {
            let path = folders.first().map_or_else(String::new, |f| match &f.kind {
                FolderKind::Worktree { checkout } => checkout.clone(),
                _ => f.path.clone(),
            });
            (Authors::Worktrees(folders.len().max(1)), path)
        }
    }
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
