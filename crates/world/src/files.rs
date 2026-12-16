//! The two configuration files, a project's `.temet-work/config.toml` and a
//! machine's `~/.config/temet-work/config.toml`, and [`KEYS`], the one table of
//! every key they hold with the comment that says what it does.

use temet_work_model::files::short;
pub use temet_work_model::files::without_commit;
pub(crate) use temet_work_model::files::without_excerpt;
pub use temet_work_model::files::{
    AddAnswers, Authors, File, Given, KEYS, Key, MachineProject, NewAgent, NewGroup, PROJECT_FILE,
    ProjectAnswers, ProjectFile, ProjectFileState, QUESTIONS, Question, RepoSays, comment,
    commented_keys, find, home, misplaced, of_a_project_file, parse_project, quote, settings_table,
    unknown, write_agent, write_group, write_machine_project, write_project, written,
};

use std::collections::BTreeMap;

#[cfg(test)]
#[cfg(test)]
use crate::model::Role;
use crate::settings::Value;

impl crate::world::World {
    /// Applies a read of `project`'s own file at `commit`: its values replace
    /// those of the last file read, unless a person or an agent has set one
    /// since. A file that is not valid leaves the last good values in place.
    pub(crate) fn read_project_file(
        &mut self,
        project: &crate::ids::ProjectId,
        commit: &str,
        text: Option<&str>,
        briefs: &BTreeMap<String, String>,
    ) {
        use crate::settings::Scope;
        if !self.projects.contains_key(project) {
            return;
        }
        let parsed = text.map_or_else(|| Ok(ProjectFile::default()), parse_project);
        let parsed = parsed.and_then(|f| {
            match f
                .briefs
                .iter()
                .find(|(_, path)| !briefs.contains_key(*path))
            {
                Some((role, path)) => Err(format!(
                    "[briefs] {} names {path}, which is not in the repository at that commit",
                    role.name()
                )),
                None => Ok(f),
            }
        });
        let state = self.project_files.entry(project.clone()).or_default();
        state.commit = commit.to_string();
        state.flow_unread = None;
        let file = match parsed {
            Ok(file) => file,
            Err(e) => {
                state.error = Some(e);
                return;
            }
        };
        state.error = None;
        state.applied = Some(commit.to_string());
        if file.ignored.is_empty() {
            self.ignored_keys.remove(project);
        } else {
            self.ignored_keys
                .insert(project.clone(), (commit.to_string(), file.ignored.clone()));
        }
        let state = self.project_files.entry(project.clone()).or_default();
        state.tracker = file
            .tracker
            .clone()
            .map(|t| (t, file.tracker_project.clone()));
        let at = Scope::Project(project.clone());
        let mut wanted: BTreeMap<crate::settings::Key, Value> = BTreeMap::new();
        for (role, key, value) in &file.settings {
            wanted.insert((at.clone(), *role, key.clone()), value.clone());
        }
        for (role, path) in &file.briefs {
            if let Some(text) = briefs.get(path).filter(|t| !t.trim().is_empty()) {
                wanted.insert(
                    (at.clone(), Some(*role), "brief".to_string()),
                    Value::Text(text.trim_end().to_string()),
                );
            }
        }
        for (key, text) in crate::flow::stage_settings(briefs) {
            wanted.insert((at.clone(), None, key), Value::Text(text));
        }
        for (name, given) in &file.milestones {
            let scope = Scope::Milestone {
                of: project.clone(),
                name: name.clone(),
            };
            for (role, key, value) in given {
                wanted.insert((scope.clone(), *role, key.clone()), value.clone());
            }
        }
        let ours = |scope: &Scope| match scope {
            Scope::Project(p) | Scope::Milestone { of: p, .. } => p == project,
            _ => false,
        };
        self.settings.retain(|key, entry| {
            let remove = entry.by == PROJECT_FILE && ours(&key.0) && !wanted.contains_key(key);
            if remove {
                *self.setting_revisions.entry(key.clone()).or_default() += 1;
            }
            !remove
        });
        for ((scope, role, key), value) in wanted {
            let id = (scope.clone(), role, key.clone());
            if self
                .settings
                .get(&id)
                .is_none_or(|entry| entry.by == PROJECT_FILE && entry.value != value)
            {
                self.put(&scope, role, &key, &value, PROJECT_FILE);
            }
        }
        self.index_merge_command(project);
        self.follow_project_tracker(project);
    }

    /// Gives `project` the tracker its own file names, or the one the machine
    /// file lists it with when its file names none.
    pub(crate) fn follow_project_tracker(&mut self, project: &crate::ids::ProjectId) {
        let named = self
            .project_files
            .get(project)
            .and_then(|s| s.tracker.clone());
        if let Some(p) = self.projects.get_mut(project) {
            match named {
                Some((tracker, name)) => {
                    p.tracker = tracker;
                    p.name = name.unwrap_or_else(|| p.repo.clone());
                }
                None => (p.tracker, p.name) = p.listed.clone(),
            }
        }
    }

    /// A line for each project whose own file at the head of its default
    /// branch was not applied, by the key it is listed under: the project, the
    /// commit and why.
    pub fn project_file_problems(&self) -> Vec<(String, String)> {
        let errors = self.project_files.iter().filter_map(|(p, s)| {
            let why = s.error.as_ref()?;
            let kept = match &s.applied {
                Some(c) => format!("the values of {} stay", short(c)),
                None => "every key keeps its default".to_string(),
            };
            Some((
                format!("{p}'s {} at {}", File::Project.path(), short(&s.commit)),
                format!("{why}; {kept}"),
            ))
        });
        let ignored = self.ignored_keys.iter().map(|(p, (commit, lines))| {
            (
                format!(
                    "{p}'s {} at {}, a key no longer read",
                    File::Project.path(),
                    short(commit)
                ),
                format!("{}; remove it from the file", lines.join("; ")),
            )
        });
        let flows = self.project_files.iter().filter_map(|(p, s)| {
            Some((
                format!("{p}'s {} at {}", crate::flow::FILE, short(&s.commit)),
                self.flow_problem(p)?,
            ))
        });
        errors
            .chain(ignored)
            .chain(flows)
            .chain(self.schedule_problems())
            .collect()
    }

    /// What is wrong with `project`'s stage file as last read, in any commit.
    pub(crate) fn flow_problem(&self, project: &crate::ids::ProjectId) -> Option<String> {
        let state = self.project_files.get(project)?;
        let until = "it runs on the default stages until the file reads";
        if let Some(why) = &state.flow_unread {
            return Some(format!("{why}; {until}"));
        }
        let text = self.settings.get(&(
            crate::settings::Scope::Project(project.clone()),
            None,
            crate::flow::FLOW_SETTING.to_string(),
        ))?;
        let Value::Text(text) = &text.value else {
            return None;
        };
        let flow = match crate::flow::parse(text) {
            Err(why) => return Some(format!("{why}; {until}")),
            Ok(flow) => flow,
        };
        let mut problems: Vec<String> = self
            .groups
            .values()
            .filter(|g| {
                g.projects.contains(project)
                    || g.areas.contains(project)
                    || g.areas
                        .iter()
                        .filter_map(|a| self.areas.get(a))
                        .any(|a| a.projects.contains(project))
            })
            .flat_map(|g| flow.problems(g, self.catalog.get("runtime")))
            .collect();
        problems.extend(flow.check_problems());
        let mut seen = std::collections::BTreeSet::new();
        problems.retain(|p| seen.insert(p.clone()));
        problems.extend(flow.unread.iter().map(|(stage, key)| {
            format!("stage {stage} has an unknown key {key}. Correct its name or remove it")
        }));
        (!problems.is_empty()).then(|| problems.join("; "))
    }
}

#[cfg(test)]
mod tests {
    pub(crate) use temet_work_model::fixture::files::ROTA;

    use super::*;
    use crate::event::Event;
    use crate::ids::{IssueId, MilestoneId, ProjectId};
    use crate::settings::{Level, Scope};
    use crate::world::World;

    /// rota, as the machine file lists it with the tracker fake, with rota#12 in
    /// milestone Next and rota#13 in none.
    fn rota_listed() -> World {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("rota"),
            tracker: "fake".into(),
            name: "ankh-morpork/rota".into(),
            code_host: None,
            repo: None,
        });
        for (key, milestone) in [("12", Some("Next")), ("13", None)] {
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: IssueId::new("rota", key),
                title: format!("Light lamp {key}"),
                milestone: milestone.map(MilestoneId::new),
                depends_on: vec![],
                order: key.parse().unwrap_or_default(),
                from_outside: false,
                closed: false,
            });
        }
        w
    }

    /// A read of rota's own file at `commit`: `text`, none when the commit has
    /// no file, and the brief files there.
    fn read(commit: &str, text: Option<&str>, briefs: &[(&str, &str)]) -> Event {
        Event::ProjectFileRead {
            project: ProjectId::new("rota"),
            commit: commit.into(),
            text: text.map(Into::into),
            briefs: briefs
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect(),
        }
    }

    /// rota#`key`'s value of `key` with the level that set it and who.
    fn value(w: &World, issue: &str, key: &str) -> Option<(String, Level, Option<String>)> {
        w.setting(&IssueId::new("rota", issue), None, key)
            .map(|r| (r.value.to_string(), r.level, r.by))
    }

    const REVIEWER_RULES: &str = "Block on a lamp left unlit.\n";

    #[test]
    fn a_project_files_values_apply_a_broken_file_keeps_the_last_good_ones_and_none_gives_defaults()
    {
        let mut w = rota_listed();
        let file = |level| Some(PROJECT_FILE.to_string()).map(|by| (level, Some(by)));
        let briefs = [(".temet-work/briefs/reviewer.md", REVIEWER_RULES)];
        assert_eq!(w.apply(&read("c0ffee11111111", Some(ROTA), &briefs)), []);
        let at = |w: &World, issue: &str, key: &str| {
            value(w, issue, key).map(|(v, level, by)| (v, Some((level, by))))
        };
        for (issue, key, want, level) in [
            ("12", "ci", "false", Level::Project),
            ("12", "setup", "uv sync", Level::Project),
            ("12", "merge", "rebase", Level::Project),
            ("13", "merged_by", "person", Level::Project),
            ("12", "merged_by", "daemon", Level::Milestone),
        ] {
            assert_eq!(
                at(&w, issue, key),
                Some((want.to_string(), file(level))),
                "rota#{issue} {key}"
            );
        }
        assert_eq!(
            w.settings[&(
                Scope::Project(ProjectId::new("rota")),
                Some(Role::Reviewer),
                "brief".to_string()
            )]
                .value,
            Value::Text(REVIEWER_RULES.trim_end().to_string())
        );
        assert!(
            w.brief_notes(&[ProjectId::new("rota")], Role::Reviewer)
                .is_empty(),
            "a stage's role takes its text from the stage file"
        );
        let rota = &w.projects[&ProjectId::new("rota")];
        assert_eq!(
            (rota.tracker.as_str(), rota.name.as_str()),
            ("clacks", "ankh-morpork/rota")
        );
        assert!(w.project_file_problems().is_empty());
        w.put(
            &Scope::Project(ProjectId::new("rota")),
            None,
            "merge",
            &Value::Text("squash".into()),
            "person",
        );
        let applied = w.clone();
        w.apply(&read("bad2222222222222", Some("[checks\nci = true\n"), &[]));
        assert_eq!(w.settings, applied.settings);
        let problems = w.project_file_problems();
        let [(key, line)] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert_eq!(key, "rota's .temet-work/config.toml at bad222222222");
        assert!(
            line.ends_with("; the values of c0ffee111111 stay") && line.len() > 40,
            "{line}"
        );
        for (text, why) in [
            ("[checks]\nlamps = 3\n", "lamps"),
            (
                "[briefs]\nauthor = \".temet-work/briefs/author.md\"\n",
                "[briefs] author names .temet-work/briefs/author.md, which is not in the \
                 repository at that commit",
            ),
        ] {
            w.apply(&read("bad3333333333333", Some(text), &[]));
            assert_eq!(w.settings, applied.settings, "{text}");
            let problems = w.project_file_problems();
            assert!(
                problems.len() == 1 && problems[0].1.contains(why),
                "{text}: {problems:?}"
            );
        }
        w.apply(&read("d00d4444444444", Some("[checks]\nci = false\n"), &[]));
        assert!(w.project_file_problems().is_empty());
        assert_eq!(
            at(&w, "12", "ci"),
            Some(("false".into(), file(Level::Project)))
        );
        assert_eq!(
            at(&w, "13", "merged_by"),
            Some(("daemon".into(), Some((Level::BuiltIn, None))))
        );
        assert_eq!(value(&w, "12", "setup"), None);
        assert_eq!(
            value(&w, "12", "merge"),
            Some(("squash".into(), Level::Project, Some("person".into())))
        );
        assert!(
            w.brief_notes(&[ProjectId::new("rota")], Role::Reviewer)
                .is_empty()
        );
        w.apply(&read("e1f5555555555555", None, &[]));
        assert_eq!(
            at(&w, "12", "ci"),
            Some(("true".into(), Some((Level::BuiltIn, None))))
        );
        assert_eq!(w.projects[&ProjectId::new("rota")].tracker, "fake");
        assert!(w.project_file_problems().is_empty());
        let state = &w.project_files[&ProjectId::new("rota")];
        assert_eq!(state.applied.as_deref(), Some("e1f5555555555555"));
    }

    #[test]
    fn a_broken_first_file_leaves_every_key_its_default_and_a_file_of_an_unknown_project_is_history()
     {
        let mut w = rota_listed();
        w.apply(&read(
            "bad2222222222222",
            Some("[merge]\nhow = \"fast\"\n"),
            &[],
        ));
        let problems = w.project_file_problems();
        let [(_, line)] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert!(line.contains("one of squash, merge, rebase"), "{line}");
        assert!(line.ends_with("; every key keeps its default"), "{line}");
        assert_eq!(
            value(&w, "12", "merge"),
            Some(("squash".into(), Level::BuiltIn, None))
        );
        let before = w.clone();
        let mut other = read("c0ffee11111111", Some(ROTA), &[]);
        if let Event::ProjectFileRead { project, .. } = &mut other {
            *project = ProjectId::new("klatch");
        }
        w.apply(&other);
        assert_eq!(
            (&w.settings, &w.project_files, &w.projects),
            (&before.settings, &before.project_files, &before.projects)
        );
    }

    #[test]
    fn a_project_file_that_still_gives_review_rounds_loads_and_its_person_still_merges() {
        let mut w = rota_listed();
        let text = "[review]\nrounds = 2\n\n[merge]\nby = \"person\"\n";
        w.apply(&read("c0ffee11111111", Some(text), &[]));
        assert!(w.person_merges(&IssueId::new("rota", "13")));
        assert_eq!(
            w.project_file_problems(),
            [(
                "rota's .temet-work/config.toml at c0ffee111111, a key no longer read".to_string(),
                "[review] rounds is ignored: a review ends with the arbiter's ruling; remove it \
                 from the file"
                    .to_string()
            )]
        );
        assert!(crate::files::of_a_project_file(
            &w.project_file_problems()[0].0
        ));
    }
}
