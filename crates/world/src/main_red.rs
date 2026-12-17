//! Checks that fail on a repository's default branch as well as on a pull
//! request: the issue waits ([`crate::model::MainRed`]) and one issue is filed
//! for the check.

use temet_work_model::main_red::FILER;

use crate::effect::Effect;
use crate::ids::IssueId;
use crate::model::{MainRed, Stage, main_red_title};
use crate::world::World;

impl World {
    /// The open issue in `repo`'s project filed for `check`, if any.
    fn main_red_filed(&self, repo: &crate::ids::ProjectId, check: &str) -> Option<IssueId> {
        let title = main_red_title(check);
        let format = self.issue_format(repo);
        self.issues
            .values()
            .find(|i| {
                &i.id.project == repo
                    && i.stage != Stage::Done
                    && format
                        .title_description(&i.title)
                        .eq_ignore_ascii_case(&title)
            })
            .map(|i| i.id.clone())
    }

    /// Records that `on_main` fail on the default branch too for `issue`'s pull
    /// requests: with `hold`, the issue waits on them; each not yet covered by
    /// an open issue or another held issue is filed once.
    pub(crate) fn main_red(
        &mut self,
        issue: &IssueId,
        on_main: &[MainRed],
        hold: bool,
        out: &mut Vec<Effect>,
    ) {
        let Some(group) = self.issues.get(issue).and_then(|i| i.group.clone()) else {
            return;
        };
        let milestone = self
            .groups
            .get(&group)
            .and_then(|g| self.filing_milestone(g));
        let mut held: Vec<MainRed> = Vec::new();
        for red in on_main {
            if held
                .iter()
                .any(|h| h.repo == red.repo && h.check == red.check)
            {
                continue;
            }
            let open = self.main_red_filed(&red.repo, &red.check);
            let other = self
                .issues
                .values()
                .flat_map(|i| i.main_red.iter())
                .find(|m| m.repo == red.repo && m.check == red.check)
                .map(|m| m.filed.clone());
            let filed = open.clone().or_else(|| other.clone().flatten());
            if open.is_none() && other.is_none() {
                out.push(Effect::File {
                    labels: Vec::new(),
                    part_of: None,
                    group: group.clone(),
                    agent: crate::ids::AgentId::new(FILER),
                    source: red.repo.clone(),
                    title: self
                        .issue_format(&red.repo)
                        .title_of("fix", main_red_title(&red.check)),
                    body: format!(
                        "The check {} fails on the default branch of {}, and on the pull request \
                         of {issue}. Pull requests that wait for it run their checks again once \
                         it passes on the default branch.",
                        red.check, red.repo
                    ),
                    milestone: milestone.clone(),
                    depends_on: Vec::new(),
                });
            }
            held.push(MainRed {
                filed,
                ..red.clone()
            });
        }
        if hold && let Some(i) = self.issues.get_mut(issue) {
            i.main_red = held;
        }
    }

    /// Names `filed` on each held entry for `check` in `repo` that has none.
    pub(crate) fn main_red_filed_as(
        &mut self,
        repo: &crate::ids::ProjectId,
        title: &str,
        filed: &IssueId,
    ) {
        let format = self.issue_format(repo);
        let title = format.title_description(title);
        for m in self
            .issues
            .values_mut()
            .flat_map(|i| i.main_red.iter_mut())
            .filter(|m| &m.repo == repo && m.filed.is_none() && main_red_title(&m.check) == title)
        {
            m.filed = Some(filed.clone());
        }
    }
}
