//! The parts of a stage prompt, its change read and its delivery record.

pub use temet_work_model::prompt::{
    Change, Gather, Heads, Modes, Piece, Prompt, Read, Receipt, Reference, Request, ResultRead,
    Revision,
};
use temet_work_model::prompt::{entries, labelled, section};

use crate::fit::{self, Entry, Part, Rank};
use crate::ids::IssueId;
use crate::model::{Issue, Role, StepResult};
use crate::{World, redact};
use std::collections::BTreeMap;

impl World {
    pub(crate) fn change_request(&self, i: &Issue, stage: &str, round: u8) -> Option<Request> {
        if i.pulls.is_empty() || self.issue_flow(&i.id).is_pre_worktree(stage) {
            return None;
        }
        let approved = i.approved_at(Some(stage));
        let previous = if approved.is_empty() {
            self.steps_on(&i.id)
                .rev()
                .filter(|s| s.ended_ms.is_some() && s.stage == stage)
                .filter_map(|s| s.by_loop.as_ref())
                .find(|s| s.role == Some(Role::Reviewer) && s.verdict.is_some() && s.round < round)
                .and_then(|s| s.prompts.iter().rev().find(|p| p.delivered))
                .map(|p| p.heads.clone())
                .unwrap_or_default()
        } else {
            approved
        };
        Some(Request {
            issue: i.id.clone(),
            stage: stage.into(),
            round,
            pulls: i.pulls.clone(),
            heads: i.heads.clone(),
            previous,
        })
    }

    pub(crate) fn prompt_limit(&self, issue: &IssueId) -> usize {
        self.setting_count(issue, None, "context_budget")
            .unwrap_or(28_000)
            .saturating_mul(4)
            .min(fit::LIMIT as u64) as usize
    }

    pub(crate) fn evidence(
        &self,
        i: &Issue,
        role: Role,
        stage: Option<&str>,
        heard: &[crate::model::Note],
    ) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut history = Vec::new();
        let mut sources = Vec::new();
        let mut revisions = BTreeMap::new();
        for note in self.notes_on(&i.id) {
            for previous in self.note_chain(note) {
                revisions.insert(previous, note);
            }
        }
        let mut recent = None;
        for step in self.steps_on(&i.id).filter(|s| s.ended_ms.is_some()) {
            let run = step.by_loop.as_ref();
            let round = run
                .and_then(|l| {
                    l.prompts
                        .iter()
                        .rev()
                        .find(|p| p.delivered)
                        .map(|p| p.round)
                        .or((l.round != 0).then_some(l.round))
                })
                .map_or_else(|| "unavailable".into(), |n| n.to_string());
            let verdict = match run.and_then(|l| l.verdict) {
                Some(crate::runs::RunVerdict::Revise) => "block",
                Some(crate::runs::RunVerdict::Fix) => "fix",
                Some(crate::runs::RunVerdict::Approve) => "approve",
                None => "unavailable",
            };
            let checks = match run.and_then(|l| l.checks.as_ref()) {
                Some(failed) if failed.is_empty() => "passed".to_owned(),
                Some(failed) => format!("failed {failed:?}"),
                None => "unavailable".into(),
            };
            let mut input = None;
            let result = match &step.result {
                Some(StepResult::Note(id)) => {
                    let note = revisions
                        .get(id.as_str())
                        .copied()
                        .or_else(|| self.notes.get(id));
                    let id = note.map_or(id, |n| &n.id);
                    if heard.iter().any(|n| n.id == *id) {
                        format!("note {id}")
                    } else if let Some(note) = note {
                        let text = redact::text(&note.text);
                        input = Some((id.clone(), text.len()));
                        format!("note {id} — {text}")
                    } else {
                        format!("note {id} unavailable")
                    }
                }
                Some(StepResult::Done(_)) => "done".into(),
                Some(r) => format!("{r:?}"),
                None => "unavailable".into(),
            };
            let word = if run.is_some_and(|l| l.role == Some(Role::Arbiter)) {
                "ruling"
            } else {
                "verdict"
            };
            if run.is_some_and(|l| l.verdict.is_some()) {
                recent = Some(history.len());
            }
            let line = format!(
                "Step {} — {}{}, round {round}, {word} {verdict}, checks {checks}, {result}\n",
                step.step,
                step.stage,
                step.seat
                    .as_ref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default()
            );
            let line = redact::text(&line).into_owned();
            sources.push(input.map(|(note, len)| ResultRead {
                note,
                producer: Some(step.step),
                bytes: line.len() - 1 - len..line.len() - 1,
            }));
            history.push(line);
        }
        if !history.is_empty() {
            let latest = history.split_off(recent.unwrap_or(history.len() - 1));
            let latest_sources = sources.split_off(history.len());
            if !history.is_empty() {
                entries(&mut parts, "earlier steps", Rank::History, history);
                parts.insert(parts.len() - 2, Part::Sources(sources));
            }
            let mut offset = "\nrecent steps:\n".len();
            let mut ranges = vec![];
            for (line, source) in latest.iter().zip(latest_sources) {
                if let Some(mut read) = source {
                    read.bytes = read.bytes.start + offset..read.bytes.end + offset;
                    ranges.push(Some(read));
                }
                offset += line.len();
            }
            section(
                &mut parts,
                "recent steps",
                Rank::Evidence,
                Ok(latest.concat()),
            );
            parts.insert(parts.len() - 2, Part::Sources(ranges));
        }
        let reviewing = matches!(role, Role::Reviewer | Role::Arbiter);
        let round = i.review_for(stage).map_or(i.round.max(1), |r| r.round);
        let name = stage.unwrap_or("review");
        let approved = i.approved_at(Some(name));
        let request = reviewing
            .then(|| self.change_request(i, name, round))
            .flatten();
        let gathered = request
            .as_ref()
            .and_then(|r| self.gathered.get(&r.key()).filter(|g| &g.request == r))
            .and_then(|g| g.changes.as_deref());
        let related = self.related(i, role, gathered.map(Vec::as_slice).unwrap_or_default());
        if !related.is_empty() {
            let source = "earlier merged issues";
            labelled(&mut parts, source, Part::Whole(format!("\n{source}:\n")));
            labelled(
                &mut parts,
                source,
                Part::first(
                    Rank::History,
                    related
                        .into_iter()
                        .map(|line| -> Entry { Box::new(move |_| line.clone()) })
                        .collect(),
                    move |left| format!("[{source}: {} older entries omitted]\n", left.len()),
                ),
            );
        }
        let Some(request) = request else { return parts };
        let missing;
        let changes = match gathered {
            Some(changes) => changes,
            None => {
                missing = request.unavailable("change has not been read");
                &missing
            }
        };
        for change in changes {
            let project = &change.project;
            let pull = &request.pulls[project];
            let range = format!("{project}#{pull} {}..{}", change.base, change.head);
            let commits = format!("commits {range}");
            match &change.commits {
                Ok(log) if !log.is_empty() => entries(
                    &mut parts,
                    &commits,
                    Rank::Commits,
                    redact::text(log)
                        .lines()
                        .map(|l| format!("{l}\n"))
                        .collect(),
                ),
                other => section(&mut parts, &commits, Rank::Commits, other.clone()),
            }
            section(
                &mut parts,
                &format!("full patch {range}"),
                Rank::Patch,
                change.patch.clone(),
            );
            if request.wants_delta(project) {
                let from = request.previous_head(project).unwrap_or("unavailable");
                let since = if approved.contains_key(project) {
                    "the approved commit".into()
                } else {
                    format!("round {}", round.saturating_sub(1))
                };
                let label = format!(
                    "patch since {since} {project}#{pull} {from}..{}",
                    change.head
                );
                let delta = if from == change.head {
                    Ok(String::new())
                } else {
                    change
                        .delta
                        .clone()
                        .unwrap_or_else(|| Err("no matching previous head".into()))
                };
                section(&mut parts, &label, Rank::Evidence, delta);
            }
            section(
                &mut parts,
                &format!("changed functions {range}"),
                Rank::Evidence,
                change.functions.clone(),
            );
        }
        parts
    }
}

impl crate::Host {
    pub(crate) fn preview(
        &self,
        selector: &str,
        stage: &str,
        json: bool,
    ) -> Result<crate::Answer, String> {
        use crate::flow::Kind;
        let w = self.world();
        let id = if let Some(key) = selector.strip_prefix('#') {
            let mut known = w.issues.keys().filter(|id| id.key == key);
            let id = known
                .next()
                .ok_or_else(|| format!("unknown issue {selector}. Give project#key"))?;
            if known.next().is_some() {
                return Err(format!("{selector} is ambiguous. Give project#key"));
            }
            id.clone()
        } else {
            IssueId::parse(selector).ok_or("give an issue as project#key or #key")?
        };
        let i = w
            .issues
            .get(&id)
            .ok_or_else(|| format!("unknown issue {id}"))?;
        let flow = w.issue_flow(&id);
        let arbiter = stage.strip_suffix(" (arbiter)");
        let name = arbiter.unwrap_or(stage);
        let role = match (flow.stage_by_name(name).map(|s| s.kind), arbiter.is_some()) {
            (Some(Kind::Review), true) => Role::Arbiter,
            (Some(Kind::Review), false) => Role::Reviewer,
            (Some(Kind::Session), false) if flow.is_pre_worktree(name) => Role::Refiner,
            (Some(Kind::Session), false) => Role::Author,
            _ => {
                return Err(format!(
                    "no session stage {stage} for {id}. Choose from {}",
                    flow.stages
                        .iter()
                        .filter(|s| matches!(s.kind, Kind::Review | Kind::Session))
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        };
        let round = i.review_for(Some(name)).map_or(i.round.max(1), |r| r.round);
        if matches!(role, Role::Reviewer | Role::Arbiter)
            && let Some(request) = w.change_request(i, name, round)
        {
            let read = self.change_reader(&request);
            let mut world = w.clone();
            let name = name.to_owned();
            return Ok(crate::Answer::Later(Box::new(move || {
                world.gathered.insert(
                    request.key(),
                    Gather {
                        request,
                        changes: Some(std::sync::Arc::new(read())),
                    },
                );
                world.show_prompt(&id, &name, role, json)
            })));
        }
        w.show_prompt(&id, name, role, json).map(crate::Answer::Now)
    }
}

impl World {
    fn show_prompt(
        &self,
        id: &IssueId,
        stage: &str,
        role: Role,
        json: bool,
    ) -> Result<String, String> {
        use crate::model::Step;
        let i = &self.issues[id];
        let review = i.review_for(Some(stage));
        let seat = review
            .and_then(|r| r.seats.iter().find(|s| !r.seat_done(s) && !r.seat_told(s)))
            .map(String::as_str);
        let mut modes = Vec::new();
        if let Some(agent) = self
            .running_for(id, role, Some(stage), seat)
            .or_else(|| i.flow.is_none().then(|| self.running(id, role)).flatten())
            && i.to_tell() == Some(role)
            && !i.told
        {
            let n = (role == Role::Reviewer).then(|| review.map_or(i.round.max(1), |r| r.round));
            let prompt = self.continuation(agent, i, n, &i.fix);
            if let Some(why) = prompt.refusal(self.prompt_limit(id)) {
                return Err(why);
            }
            modes.push(("continuation", prompt));
        } else {
            let group = self
                .stage_group(i, Step::of(role))
                .unwrap_or_else(|| crate::ids::GroupId::new(""));
            let folder = i.folder.as_ref().filter(|_| role == Role::Author);
            let launch = self
                .launch_for(&group, role, id, folder, Some(stage), seat, 0)
                .ok_or("cannot prepare the stage prompt")?;
            if let Some(why) = launch.prompts.refusal {
                return Err(why);
            }
            if let Some(prompt) = launch.prompts.resume {
                modes.push(("resume", prompt));
                if launch
                    .resume
                    .is_some_and(|r| r.messages.is_empty() && !r.by_person)
                {
                    modes.push(("fresh fallback", launch.prompts.fresh));
                }
            } else {
                modes.push(("fresh", launch.prompts.fresh));
            }
        }
        if json {
            let mut data = serde_json::to_value(&modes[0].1).map_err(|e| e.to_string())?;
            data["mode"] = modes[0].0.into();
            data["issue"] = id.to_string().into();
            data["stage"] = stage.into();
            if let Some((mode, prompt)) = modes.get(1) {
                data["fallback"] = serde_json::to_value(prompt).map_err(|e| e.to_string())?;
                data["fallback"]["mode"] = (*mode).into();
            }
            return Ok(data.to_string());
        }
        let mut out = String::new();
        for (mode, prompt) in modes {
            out.push_str(&format!(
                "{stage} ({mode}) — {} bytes, about {} tokens\n",
                prompt.bytes, prompt.tokens
            ));
            for p in &prompt.parts {
                out.push_str(&format!(
                    "  {} — {} bytes, about {} tokens\n",
                    p.source, p.bytes, p.tokens
                ));
            }
            out.push('\n');
            out.push_str(&prompt.text());
            out.push('\n');
        }
        Ok(out)
    }
}

impl World {
    pub fn pending_prompt(&self, agent: &crate::ids::AgentId) -> bool {
        self.agents
            .get(agent)
            .and_then(|a| a.issue.as_ref())
            .and_then(|id| {
                let step = self.agent_step(id, agent)?;
                self.steps
                    .get(&(id.clone(), step))?
                    .by_loop
                    .as_ref()?
                    .prompts
                    .last()
            })
            .is_some_and(|p| !p.delivered)
    }

    pub fn prompt_refusal(&self, id: &IssueId, prompt: &Prompt) -> Option<String> {
        prompt.refusal(self.prompt_limit(id))
    }

    pub(crate) fn receipt(
        &self,
        id: &IssueId,
        stage: Option<&str>,
        prompt: &Prompt,
        alternative: Option<&Prompt>,
        delivered: bool,
        texts: &mut Vec<(String, String)>,
    ) -> Receipt {
        let i = &self.issues[id];
        let round = i.review_for(stage).map_or_else(
            || {
                i.flow
                    .as_ref()
                    .map_or(i.round.max(1), |f| f.current_round())
            },
            |r| r.round,
        );
        let heads = prompt.heads.clone().unwrap_or_else(|| self.prompt_heads(i));
        Receipt {
            round,
            heads,
            parts: prompt.refs(texts),
            alternative: alternative.map(|p| p.refs(texts)),
            delivered,
        }
    }
}

impl World {
    pub(crate) fn with_heads(&self, mut prompt: Prompt, i: &Issue) -> Prompt {
        prompt.heads = Some(self.prompt_heads(i));
        prompt
    }

    fn prompt_heads(&self, i: &Issue) -> Heads {
        let changes = self
            .gathered
            .values()
            .find(|g| {
                g.request.issue == i.id
                    && g.request.pulls == i.pulls
                    && g.request.heads == i.heads
                    && g.changes.is_some()
            })
            .and_then(|g| g.changes.as_ref());
        i.pulls
            .iter()
            .filter_map(|(p, pull)| {
                let head = changes
                    .and_then(|c| c.iter().find(|c| &c.project == p && c.head != "unknown"))
                    .map(|c| &c.head)
                    .or_else(|| i.heads.get(p))?;
                Some((
                    p.clone(),
                    Revision {
                        pull: pull.clone(),
                        head: head.clone(),
                    },
                ))
            })
            .collect()
    }
}
