//! What each stage of an issue's workflow tells a session, as parts in the order the session
//! receives them, each with its source. The core reads no file: the caller gives the files.

use serde::{Deserialize, Serialize};

use crate::ids::IssueId;
use crate::model::{Role, Step};
use crate::variants::{Do, Piece, Place};
use crate::world::World;

/// One part of a stage's text and where it comes from: a file path, `rule N`, `lesson:N`, or
/// the function that wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPart {
    /// Where the text comes from.
    pub source: String,
    /// The text.
    pub text: String,
}

/// A stage's parts, in the order its session receives them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageText {
    /// The stage's name.
    pub stage: String,
    /// Its parts.
    pub parts: Vec<TextPart>,
}

impl StageText {
    /// The stage's text: its parts, each ended by a blank line.
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .map(|p| format!("{}\n\n", p.text.trim_end()))
            .collect()
    }
}

/// The stages of one issue, with where `temet prompt` reads its repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parts {
    /// The issue the stages are read for.
    pub issue: IssueId,
    /// The code host's name for the issue's repository.
    pub repo: String,
    /// The project's checkout on the daemon's machine.
    pub folder: Option<String>,
    /// The stages.
    pub stages: Vec<StageText>,
}

/// The instruction files a caller read, as (shown path, text), in the order the runtime loads them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// The config folder's files.
    #[serde(default)]
    pub config: Vec<(String, String)>,
    /// The work folder's files, by path from its root.
    #[serde(default)]
    pub work: Vec<(String, String)>,
}

/// The work folder file the stage file is read from.
const FLOW_FILE: &str = crate::flow::FILE;

/// The folder of a project's briefs for a role, in the work folder.
const BRIEFS: &str = ".temet-work/briefs/";

/// The end of the name of the file that holds the project's accepted lessons.
const LESSONS: &str = "-lessons.md";

fn lesson_parts(path: &str, text: &str) -> Vec<TextPart> {
    let mut parts = Vec::new();
    let mut head = String::new();
    for line in text.lines() {
        let number = line
            .strip_prefix("[lesson:")
            .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
            .filter(|n| !n.is_empty());
        match number {
            Some(n) => parts.push(TextPart {
                source: format!("lesson:{n}"),
                text: line.to_string(),
            }),
            None => {
                head.push_str(line);
                head.push('\n');
            }
        }
    }
    if !head.trim().is_empty() {
        parts.insert(
            0,
            TextPart {
                source: path.to_string(),
                text: head,
            },
        );
    }
    parts
}

/// What the world holds of an issue's stages, taken so the texts are put together away
/// from the world: the stage file, the kept rules, the project's brief setting and the
/// engine's text for each role.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The issue.
    pub issue: IssueId,
    /// The code host's name for its repository.
    pub repo: String,
    /// The project's checkout on this machine.
    pub folder: Option<String>,
    flow: crate::flow::Flow,
    explicit: bool,
    selected_agents: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    agents: std::collections::BTreeMap<String, String>,
    rules: Vec<String>,
    notes: Vec<(Role, String)>,
    engine: Vec<(Role, String)>,
}

impl World {
    /// The plan of `issue`'s stages, or of `project`'s newest issue.
    pub fn stage_plan(
        &self,
        project: &crate::ids::ProjectId,
        issue: Option<&IssueId>,
    ) -> Result<Plan, String> {
        let explicit = issue.is_some();
        let issue = match issue {
            Some(i) => i.clone(),
            None => self
                .issues
                .keys()
                .filter(|i| &i.project == project)
                .max_by_key(|i| i.key.parse::<u64>().unwrap_or(0))
                .cloned()
                .ok_or_else(|| format!("{project} has no issue to read the stages of"))?,
        };
        let i = self
            .issues
            .get(&issue)
            .ok_or_else(|| format!("no issue {issue}"))?;
        let repos = self.repos_of(i);
        let home = repos
            .first()
            .cloned()
            .unwrap_or_else(|| issue.project.clone());
        let (mut flow, agents, _) = if explicit {
            self.issue_instructions(&issue, &home)
        } else {
            self.flow_of(&home)
        };
        let selected_agents = if explicit {
            if self.issue_flows_enabled() {
                flow.stages = self.issue_flow(&issue).stages;
            }
            i.selection
                .stages
                .iter()
                .filter_map(|s| Some((s.stage.name.clone(), s.inputs.get(&home)?.agents.clone())))
                .collect()
        } else {
            Default::default()
        };
        let group = self
            .stage_group(i, Step::Author)
            .or_else(|| self.stage_group(i, Step::Review));
        let roles = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter];
        Ok(Plan {
            repo: self
                .projects
                .get(project)
                .map(|p| p.repo.clone())
                .unwrap_or_default(),
            folder: self.checkout_path(project),
            explicit,
            selected_agents,
            flow,
            agents,
            rules: group.map_or_else(Vec::new, |g| self.rules_for(&issue, &g)),
            notes: roles
                .iter()
                .filter_map(|r| Some((*r, self.brief_notes(&repos, *r).into_iter().next()?.1)))
                .collect(),
            engine: roles
                .iter()
                .map(|r| {
                    let task = crate::brief::write(
                        *r,
                        i,
                        self.source_name(&issue),
                        &self.area_repos(&issue),
                        crate::brief::Workplace::default(),
                        &self.pulled(i),
                        &[],
                    )
                    .task;
                    (*r, task)
                })
                .collect(),
            issue,
        })
    }

    /// [`Plan::build`] of `issue`'s or `project`'s newest issue's stages, as JSON.
    pub fn brief_parts(
        &self,
        project: &crate::ids::ProjectId,
        issue: Option<&IssueId>,
        files: &Files,
    ) -> Result<String, String> {
        let plan = self.stage_plan(project, issue)?;
        let parts = Parts {
            stages: plan.build(files),
            repo: plan.repo,
            folder: plan.folder,
            issue: plan.issue,
        };
        serde_json::to_string(&parts).map_err(|e| e.to_string())
    }
}

impl Plan {
    /// The stages of the workflow with their text: each stage the project's stage file
    /// names, then the loop's arbiter. A loop stage ends with the engine's own text; a stage
    /// only TemeT builds ends with the stage file's.
    pub fn build(&self, files: &Files) -> Vec<StageText> {
        let own = files
            .work
            .iter()
            .find(|(p, _)| !self.explicit && p == FLOW_FILE)
            .and_then(|(_, t)| crate::flow::parse(t).ok());
        let (flow, agents) = match own {
            Some(flow) => {
                let agents = flow
                    .agent_files()
                    .into_iter()
                    .filter_map(|(name, path)| {
                        let text = files.work.iter().find(|(p, _)| *p == path)?.1.clone();
                        Some((name, text))
                    })
                    .collect();
                (flow, agents)
            }
            None => (self.flow.clone(), self.agents.clone()),
        };
        let agent_paths = flow.agent_paths();
        let loop_roles = [
            (Step::Refine, Role::Refiner),
            (Step::Author, Role::Author),
            (Step::Review, Role::Reviewer),
            (Step::Arbitrate, Role::Arbiter),
        ];
        let part = |(source, text): (String, String)| TextPart { source, text };
        let mut out = Vec::new();
        for stage in &flow.stages {
            let agents = self.selected_agents.get(&stage.name).unwrap_or(&agents);
            if !matches!(
                stage.kind,
                crate::flow::Kind::Session | crate::flow::Kind::Review
            ) {
                continue;
            }
            let roles: Vec<Role> = loop_roles
                .iter()
                .filter(|(step, _)| flow.stage_of(*step).is_some_and(|s| s.name == stage.name))
                .map(|(_, role)| *role)
                .collect();
            if roles.is_empty() {
                let mut parts = Self::leading(files, &agent_paths);
                for name in &stage.reviewers {
                    if let Some(text) = agents.get(name) {
                        parts.push(part((
                            flow.facts.agent_path(name),
                            crate::flow::body(text).to_string(),
                        )));
                    }
                }
                if let Some(brief) = &stage.brief {
                    parts.push(part((
                        format!("{FLOW_FILE} stage {}", stage.name),
                        brief.trim().to_string(),
                    )));
                }
                out.push(StageText {
                    stage: stage.name.clone(),
                    parts,
                });
                continue;
            }
            for r in roles {
                let name = if r == Role::Arbiter {
                    format!("{} (arbiter)", stage.name)
                } else {
                    stage.name.clone()
                };
                let mut parts = Self::leading(files, &agent_paths);
                if self.explicit && r == Role::Reviewer {
                    for seat in &stage.reviewers {
                        if let Some(text) = agents.get(seat) {
                            parts.push(part((
                                flow.facts.agent_path(seat),
                                crate::flow::body(text).into(),
                            )));
                        }
                    }
                    if let Some(brief) = &stage.brief {
                        parts.push(part((
                            format!("{FLOW_FILE} stage {}", stage.name),
                            brief.trim().into(),
                        )));
                    }
                } else {
                    parts.extend(
                        flow.instruction_parts_for(Some(&stage.name), r, None, agents)
                            .into_iter()
                            .map(part),
                    );
                }
                let own_brief = format!("{BRIEFS}{}.md", r.name());
                if let Some((source, text)) = files.work.iter().find(|(p, _)| *p == own_brief) {
                    parts.push(TextPart {
                        source: source.clone(),
                        text: text.clone(),
                    });
                } else if let Some((_, text)) = self.notes.iter().find(|(role, _)| *role == r) {
                    parts.push(TextPart {
                        source: format!("the brief setting of {}", r.name()),
                        text: text.clone(),
                    });
                }
                for (n, rule) in self.rules.iter().enumerate() {
                    parts.push(TextPart {
                        source: format!("rule {}", n + 1),
                        text: rule.clone(),
                    });
                }
                for (path, text) in &files.work {
                    if path.ends_with(LESSONS) {
                        parts.extend(lesson_parts(path, text));
                    }
                }
                if let Some((_, task)) = self.engine.iter().find(|(role, _)| *role == r) {
                    parts.push(TextPart {
                        source: "temet_work_core::brief::write".into(),
                        text: task.clone(),
                    });
                }
                out.push(StageText { stage: name, parts });
            }
        }
        out
    }

    /// The files a stage's session loads before anything its stage says: the config folder's,
    /// then the work folder's other than the stage files, the project's briefs and the
    /// lessons.
    fn leading(files: &Files, agent_paths: &[String]) -> Vec<TextPart> {
        let mut parts: Vec<TextPart> = files
            .config
            .iter()
            .map(|(source, text)| TextPart {
                source: source.clone(),
                text: text.clone(),
            })
            .collect();
        parts.extend(
            files
                .work
                .iter()
                .filter(|(p, _)| {
                    p != FLOW_FILE
                        && !p.starts_with(BRIEFS)
                        && !p.ends_with(LESSONS)
                        && !agent_paths.contains(p)
                        && !p.contains("/agents/")
                })
                .map(|(source, text)| TextPart {
                    source: source.clone(),
                    text: text.clone(),
                }),
        );
        parts
    }
}

/// `stages` as a change of `pieces` leaves them, for the stage named `at`: a piece in a file
/// replaces, withholds or adds to the parts whose source is that file; a piece of the brief
/// adds a part, or replaces the engine's text.
pub fn apply(stages: &mut [StageText], at: &str, pieces: &[Piece]) {
    for stage in stages
        .iter_mut()
        .filter(|s| s.stage == at || s.stage.starts_with(&format!("{at} ")))
    {
        for piece in pieces {
            let matches = |source: &str| match piece.place {
                Place::Brief => source.contains("::"),
                _ => source == piece.path || source.ends_with(&format!("/{}", piece.path)),
            };
            let text = piece.text.clone().unwrap_or_default();
            match piece.action {
                Do::Withhold if piece.place != Place::Brief => {
                    stage.parts.retain(|p| !matches(&p.source));
                }
                Do::Withhold => {}
                Do::Replace => {
                    for part in stage.parts.iter_mut().filter(|p| matches(&p.source)) {
                        part.text.clone_from(&text);
                    }
                }
                Do::Add => {
                    let found = piece.place != Place::Brief
                        && stage.parts.iter().any(|p| matches(&p.source));
                    if found {
                        for part in stage.parts.iter_mut().filter(|p| matches(&p.source)) {
                            part.text.push('\n');
                            part.text.push_str(&text);
                        }
                    } else {
                        stage.parts.push(TextPart {
                            source: piece.path.clone(),
                            text: text.clone(),
                        });
                    }
                }
            }
        }
    }
}

/// The parts `prompt`, the JSON `temet prompt --json` prints, builds for each of its stages;
/// a stage whose JSON is not a list of parts is named in the error.
pub fn from_prompt(prompt: &str) -> Result<Vec<StageText>, String> {
    let all: serde_json::Value = serde_json::from_str(prompt).map_err(|e| e.to_string())?;
    let list = all.as_array().ok_or("not a list of stages")?;
    list.iter()
        .map(|s| {
            let stage = s["stage"]
                .as_str()
                .ok_or("a stage has no name")?
                .to_string();
            let parts = s["parts"]
                .as_array()
                .ok_or_else(|| format!("{stage} has no parts"))?
                .iter()
                .map(|p| {
                    Ok(TextPart {
                        source: p["source"]
                            .as_str()
                            .ok_or("a part has no source")?
                            .to_string(),
                        text: p["text"].as_str().ok_or("a part has no text")?.to_string(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(StageText { stage, parts })
        })
        .collect()
}

/// `base` with, at each stage `built` names, the parts of `built` whose source is a function
/// (the engine's own text) added after its parts.
pub fn with_built(mut base: Vec<StageText>, built: Vec<StageText>) -> Vec<StageText> {
    for b in built {
        let Some(stage) = base.iter_mut().find(|s| s.stage == b.stage) else {
            continue;
        };
        stage
            .parts
            .extend(b.parts.into_iter().filter(|p| p.source.contains("::")));
    }
    base
}

#[cfg(test)]
#[path = "stagetext_tests.rs"]
mod tests;
