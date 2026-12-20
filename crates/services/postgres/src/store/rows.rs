//! Where each kind of object is kept, and its body: the table, the row's kind and
//! key (and round, for a review round), and the object's serde form as JSON, by an
//! exhaustive match over [`ObjectKey`].

use ::store::core::activity::Track;
use ::store::core::cases::{Case, CaseBody, CaseProject};
use ::store::core::experiment::Experiment;
use ::store::core::files::ProjectFileState;
use ::store::core::ids::{
    AgentId, DecisionId, ExperimentId, FolderId, GroupId, IssueId, MachineId, MilestoneId,
    OfferingId, ProjectId, RuleId,
};
#[cfg(test)]
use ::store::core::model::OpenMilestone;
use ::store::core::model::{
    Account, AccountFolder, Agent, Area, Channel, ClientLease, Decision, DecisionKind, Folder,
    FolderKind, Group, Investigation, Issue, IssueStep, IssueWorkflow, Note, Plan, Project, Review,
    Role, Rule,
};
use ::store::core::offering::{Analysis, Fall, Offering};
use ::store::core::records::{Record, Text};
use ::store::core::settings::{Entry, Key, Scope};
use ::store::core::trend::TrendsRead;
use ::store::core::write::WriteRecord;
use ::store::core::{Object, ObjectKey};
use serde_json::{Value, json};

/// Where an object is kept: its table, and its row's kind, key and round.
/// The kind is the fact's kind in `facts` and empty elsewhere until the
/// object's own kind is known ([`kind_of`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub table: &'static str,
    pub kind: String,
    pub key: String,
    pub round: Option<i64>,
}

fn fact(kind: &str, key: impl ToString) -> Place {
    Place {
        table: "facts",
        kind: kind.to_string(),
        key: key.to_string(),
        round: None,
    }
}

fn row(table: &'static str, key: impl ToString) -> Place {
    Place {
        table,
        kind: String::new(),
        key: key.to_string(),
        round: None,
    }
}

/// The issue `project#key` names, split at its first `#`: a project id holds
/// none and an issue's tracker key may.
pub(crate) fn issue_id(text: &str) -> Result<IssueId, String> {
    text.split_once('#')
        .filter(|(p, k)| !p.is_empty() && !k.is_empty())
        .map(|(p, k)| IssueId::new(p, k))
        .ok_or_else(|| format!("{text:?} names no issue"))
}

/// Where `key` is kept.
pub(crate) fn place(key: &ObjectKey) -> Place {
    match key {
        ObjectKey::Notices(k) => fact("notices", serde_json::to_string(k).unwrap_or_default()),
        ObjectKey::Tidy(k) => fact("tidy", serde_json::to_string(k).unwrap_or_default()),
        ObjectKey::SummaryBudget => fact("summary_budget", ""),
        ObjectKey::SummaryBody(i) => fact("summary_body", i),
        ObjectKey::SummaryInput(i) => fact("summary_input", i),
        ObjectKey::SummaryHistory(i) => fact("summary_history", i),
        ObjectKey::Log => fact("log", ""),
        ObjectKey::Held => fact("held", ""),
        ObjectKey::HeldSince => fact("held_since", ""),
        ObjectKey::Applied => fact("applied", ""),
        ObjectKey::Counters => fact("counters", ""),
        ObjectKey::PlainModels => fact("plain_models", ""),
        ObjectKey::AsOf => fact("as_of", ""),
        ObjectKey::Project(p) => row("projects", p),
        ObjectKey::Gone(p) => fact("gone", p),
        ObjectKey::Area(p) => fact("area", p),
        ObjectKey::ProjectFile(p) => fact("project_file", p),
        ObjectKey::Merge(k) => fact("merge", serde_json::to_string(k).unwrap_or_default()),
        ObjectKey::RepositoryFeed(p) => fact("repository_feed", p),
        ObjectKey::Milestones(p) => fact("milestones", p),
        ObjectKey::Channel(p) => fact("channel", p),
        ObjectKey::ProjectPause(p) => fact("project_pause", p),
        ObjectKey::MilestoneRun(p, m) => fact("milestone_run", format!("{p} {m}")),
        ObjectKey::ForkFailures(i) => fact("fork_failures", i),
        ObjectKey::Warm(p, stage) => fact("warm", format!("{p} {stage}")),
        ObjectKey::Issue(i) => row("issues", i),
        ObjectKey::Plan(i) => row("plans", i),
        ObjectKey::Round(i, n) => Place {
            table: "rounds",
            kind: String::new(),
            key: i.to_string(),
            round: Some(i64::try_from(*n).unwrap_or(i64::MAX)),
        },
        ObjectKey::StoppedIssue(i) => fact("stopped_issue", i),
        ObjectKey::MachineSlots(m) => fact("machine_slots", m),
        ObjectKey::SlotRequest(k) => {
            fact("slot_request", serde_json::to_string(k).unwrap_or_default())
        }
        ObjectKey::SlotGrant(k) => fact("slot_grant", serde_json::to_string(k).unwrap_or_default()),
        ObjectKey::SlotHolder(i) => fact("slot_holder", i),
        ObjectKey::Launches(key) => {
            fact("launches", serde_json::to_string(key).unwrap_or_default())
        }
        ObjectKey::Quota(key) => fact("quota", serde_json::to_string(key).unwrap_or_default()),
        ObjectKey::Health(a) => fact(
            "account_health",
            serde_json::to_string(a).unwrap_or_else(|_| String::new()),
        ),
        ObjectKey::Account(name) => fact("account", name),
        ObjectKey::Listing(machine) => fact("machine_listing", machine),
        ObjectKey::PersonalSchedules(p) => fact("personal_schedule", p.to_string()),
        ObjectKey::ScheduleRun(p, id) => fact("schedule_run", format!("{p} {id}")),
        ObjectKey::ScheduleQueue(p) => fact("schedule_queue", p.to_string()),
        ObjectKey::ScheduleReport(p, name, to) => {
            fact("schedule_report", format!("{p} {name} {to}"))
        }
        ObjectKey::Variant(name) => fact("variant", name),
        ObjectKey::Group(g) => row("groups", g),
        ObjectKey::Investigation(g) => fact("investigation", g),
        ObjectKey::Analysis(g) => fact("analysis", g),
        ObjectKey::Offering(o) => fact("offering", o.0),
        ObjectKey::Fall(group) => fact("fall", group),
        ObjectKey::Trends => fact("trends", ""),
        ObjectKey::Agent(a) => row("agents", a),
        ObjectKey::Activity(a) => fact("activity", a),
        ObjectKey::PersonStop(a) => fact("person_stop", a),
        ObjectKey::Folder(f) => row("folders", f),
        ObjectKey::Decision(d) => row("decisions", d.0),
        ObjectKey::Rule(r) => row("rules", r.0),
        ObjectKey::Experiment(e) => row("experiments", e.0),
        ObjectKey::Setting(k) => fact(
            "setting",
            serde_json::to_string(k).unwrap_or_else(|_| String::new()),
        ),
        ObjectKey::SettingRevision(key) => fact(
            "setting_revision",
            serde_json::to_string(key).unwrap_or_default(),
        ),
        ObjectKey::MirrorRevision(key) => fact(
            "mirror_revision",
            serde_json::to_string(key).unwrap_or_default(),
        ),
        ObjectKey::Write(id) => row("writes", id),
        ObjectKey::Note(id) => row("notes", id),
        ObjectKey::Workflow(i) => row("workflows", i),
        ObjectKey::Step(i, n) => Place {
            table: "steps",
            kind: String::new(),
            key: i.to_string(),
            round: Some(i64::from(*n)),
        },
        ObjectKey::Record(p, kind, key) => Place {
            table: "records",
            kind: kind.clone(),
            key: format!("{p} {key}"),
            round: None,
        },
        ObjectKey::RecordTop(p) => row("record_versions", p),
        ObjectKey::Text(p, key) => row("texts", format!("{p} {key}")),
        ObjectKey::Lease(p, kind, key) => Place {
            table: "leases",
            kind: kind.clone(),
            key: format!("{p}#{key}"),
            round: None,
        },
        ObjectKey::CaseProject(p) => row("case_projects", p),
        ObjectKey::Case(p, key) => row("cases", format!("{p}#{key}")),
        ObjectKey::CaseBody(p, key) => row("case_bodies", format!("{p}#{key}")),
    }
}

/// The kind a row of `object`'s table carries: an agent's role, a decision's
/// kind, a folder's kind or a write's; none for a table without kinds.
fn kind_of(object: &Object) -> Option<String> {
    match object {
        Object::Agent(a) => Some(a.role.name().to_string()),
        Object::Decision(d) => Some(
            match d.kind {
                DecisionKind::Ruling { .. } => "ruling",
                DecisionKind::Choice => "choice",
                DecisionKind::Question { .. } => "question",
                DecisionKind::Experiment { .. } => "experiment",
            }
            .to_string(),
        ),
        Object::Folder(f) => Some(
            match f.kind {
                FolderKind::Clone => "clone",
                FolderKind::Worktree { .. } => "worktree",
                FolderKind::Main => "main",
            }
            .to_string(),
        ),
        Object::Note(n) => Some(n.kind.name().to_string()),
        Object::Write(w) => Some(
            serde_json::to_value(&w.write)
                .ok()
                .and_then(|v| v.get("kind").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default(),
        ),
        _ => None,
    }
}

fn to<T: serde::Serialize>(v: &T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

fn from<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// The row an object is put as, and its body.
pub(crate) fn put(key: &ObjectKey, object: &Object) -> Result<(Place, String), String> {
    let mut at = place(key);
    if let Some(kind) = kind_of(object) {
        at.kind = kind;
    }
    let body = match object {
        Object::Notices(v) => to(v)?,
        Object::Tidy(v) => to(v)?,
        Object::SummaryBudget(v) => to(v)?,
        Object::SummaryBody(v) => to(v)?,
        Object::SummaryInput(v) => to(v)?,
        Object::SummaryHistory(v) => to(v)?,
        Object::Log(v) => to(v)?,
        Object::Held(v) => to(v)?,
        Object::HeldSince(v) => to(v)?,
        Object::Applied(v) => to(v)?,
        Object::Counters(v) => to(v)?,
        Object::PlainModels(v) => to(&v.iter().collect::<Vec<_>>())?,
        Object::AsOf(v) => to(v)?,
        Object::Project(v) | Object::Gone(v) => to(v)?,
        Object::Area(v) => to(v)?,
        Object::ProjectFile(v) => to(v)?,
        Object::Merge(v) => to(v)?,
        Object::RepositoryFeed(v) => to(v)?,
        Object::Milestones(v) => to(v)?,
        Object::Channel(v) => to(v)?,
        Object::ProjectPause(v) => to(v)?,
        Object::MilestoneRun(v) => to(v)?,
        Object::Warm(v) => to(v)?,
        Object::ForkFailures(v) => to(v)?,
        Object::Issue {
            issue,
            updated,
            revision,
        } => json!({"issue": to(issue)?, "updated": updated, "revision": revision}),
        Object::Plan(v) => to(v)?,
        Object::Round(v) => to(v)?,
        Object::StoppedIssue(v) => to(v)?,
        Object::MachineSlots(v) => to(v)?,
        Object::SlotRequest(v) | Object::SlotGrant(v) => to(v)?,
        Object::SlotHolder(v) => to(v)?,
        Object::Health(v) => to(v)?,
        Object::Launches(v) => to(v)?,
        Object::Quota(v) => to(v)?,
        Object::Account(v) => to(v)?,
        Object::Listing(v) => to(v)?,
        Object::PersonalSchedules(v) => to(v)?,
        Object::ScheduleRun(v) => to(v)?,
        Object::ScheduleQueue(v) => to(v)?,
        Object::ScheduleReport(v) => to(v)?,
        Object::Variant(v) => to(v)?,
        Object::Group(v) => to(v)?,
        Object::Investigation(v) => to(v)?,
        Object::Analysis(v) => to(v)?,
        Object::Offering(v) => to(v)?,
        Object::Fall(v) => to(v)?,
        Object::Trends(v) => to(v)?,
        Object::Agent(v) => to(v)?,
        Object::Activity(v) => to(v)?,
        Object::PersonStop(v) => to(v)?,
        Object::Folder(v) => to(v)?,
        Object::Decision(v) => to(v)?,
        Object::Rule(v) => to(v)?,
        Object::Experiment(v) => to(v)?,
        Object::Setting(v) => to(v)?,
        Object::SettingRevision(v) | Object::MirrorRevision(v) => to(v)?,
        Object::Write(v) => to(v)?,
        Object::Note(v) => {
            at.round = v.round.map(i64::from);
            to(v)?
        }
        Object::Workflow(v) => to(v)?,
        Object::Step(v) => to(v)?,
        Object::Record(v) => to(v)?,
        Object::RecordTop(v) => to(v)?,
        Object::Text(v) => to(v)?,
        Object::Lease(v) => to(v)?,
        Object::CaseProject(v) => to(v)?,
        Object::Case(v) => to(v)?,
        Object::CaseBody(v) => {
            let ObjectKey::CaseBody(project, case) = key else {
                return Err(format!("a case's diff and text put under {key:?}"));
            };
            json!({"project": project, "key": case, "diff": v.diff, "text": v.text})
        }
    };
    Ok((at, body.to_string()))
}

/// The object a row holds, read back from its table, kind, key, round and
/// body.
pub(crate) fn get(
    table: &str,
    kind: &str,
    key: &str,
    round: Option<i64>,
    body: &str,
) -> Result<(ObjectKey, Object), String> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let bad = || format!("a row of {table} ({kind} {key}) is of no kind this build keeps");
    Ok(match (table, kind) {
        ("facts", "notices") => (
            ObjectKey::Notices(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::Notices(from(v)?),
        ),
        ("facts", "tidy") => (
            ObjectKey::Tidy(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::Tidy(from(v)?),
        ),
        ("facts", "summary_budget") => (ObjectKey::SummaryBudget, Object::SummaryBudget(from(v)?)),
        ("facts", "summary_body") => (
            ObjectKey::SummaryBody(issue_id(key)?),
            Object::SummaryBody(from(v)?),
        ),
        ("facts", "summary_input") => (
            ObjectKey::SummaryInput(issue_id(key)?),
            Object::SummaryInput(from(v)?),
        ),
        ("facts", "summary_history") => (
            ObjectKey::SummaryHistory(issue_id(key)?),
            Object::SummaryHistory(from(v)?),
        ),
        ("facts", "log") => (ObjectKey::Log, Object::Log(from(v)?)),
        ("facts", "held") => (ObjectKey::Held, Object::Held(from(v)?)),
        ("facts", "held_since") => (ObjectKey::HeldSince, Object::HeldSince(from(v)?)),
        ("facts", "applied") => (ObjectKey::Applied, Object::Applied(from(v)?)),
        ("facts", "counters") => (ObjectKey::Counters, Object::Counters(from(v)?)),
        ("facts", "plain_models") => {
            let pairs: Vec<((Scope, Option<Role>), String)> = from(v)?;
            (
                ObjectKey::PlainModels,
                Object::PlainModels(pairs.into_iter().collect()),
            )
        }
        ("facts", "as_of") => (ObjectKey::AsOf, Object::AsOf(from(v)?)),
        ("facts", "gone") => (
            ObjectKey::Gone(ProjectId::new(key)),
            Object::Gone(from::<Project>(v)?),
        ),
        ("facts", "area") => (
            ObjectKey::Area(ProjectId::new(key)),
            Object::Area(from::<Area>(v)?),
        ),
        ("facts", "merge") => (
            ObjectKey::Merge(serde_json::from_str(key).map_err(|e| e.to_string())?),
            Object::Merge(from(v)?),
        ),
        ("facts", "repository_feed") => (
            ObjectKey::RepositoryFeed(ProjectId::new(key)),
            Object::RepositoryFeed(from(v)?),
        ),
        ("facts", "project_file") => (
            ObjectKey::ProjectFile(ProjectId::new(key)),
            Object::ProjectFile(from::<ProjectFileState>(v)?),
        ),
        ("facts", "milestones") => (
            ObjectKey::Milestones(ProjectId::new(key)),
            Object::Milestones(from(v)?),
        ),
        ("facts", "channel") => (
            ObjectKey::Channel(ProjectId::new(key)),
            Object::Channel(from::<Channel>(v)?),
        ),
        ("facts", "project_pause") => (
            ObjectKey::ProjectPause(ProjectId::new(key)),
            Object::ProjectPause(from(v)?),
        ),
        ("facts", "milestone_run") => {
            let (project, milestone) = key.split_once(' ').ok_or_else(bad)?;
            (
                ObjectKey::MilestoneRun(ProjectId::new(project), MilestoneId::new(milestone)),
                Object::MilestoneRun(from(v)?),
            )
        }
        ("facts", "fork_failures") => (
            ObjectKey::ForkFailures(issue_id(key)?),
            Object::ForkFailures(from(v)?),
        ),
        ("facts", "warm") => {
            let (project, stage) = key.split_once(' ').ok_or_else(bad)?;
            (
                ObjectKey::Warm(ProjectId::new(project), stage.to_string()),
                Object::Warm(Box::new(from(v)?)),
            )
        }
        ("facts", "stopped_issue") => (
            ObjectKey::StoppedIssue(issue_id(key)?),
            Object::StoppedIssue(from::<AgentId>(v)?),
        ),
        ("facts", "machine_slots") => (
            ObjectKey::MachineSlots(MachineId::new(key)),
            Object::MachineSlots(if v.is_number() {
                ::store::core::machine::Limits::sessions(Some(from::<usize>(v)?))
            } else {
                from(v)?
            }),
        ),
        ("facts", "slot_request") => (
            ObjectKey::SlotRequest(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::SlotRequest(from(v)?),
        ),
        ("facts", "slot_grant") => (
            ObjectKey::SlotGrant(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::SlotGrant(from(v)?),
        ),
        ("facts", "slot_holder") => (
            ObjectKey::SlotHolder(issue_id(key)?),
            Object::SlotHolder(from::<MachineId>(v)?),
        ),
        ("facts", "launches") => (
            ObjectKey::Launches(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::Launches(from(v)?),
        ),
        ("facts", "quota") => (
            ObjectKey::Quota(serde_json::from_str(key).map_err(|e| format!("{e}"))?),
            Object::Quota(from(v)?),
        ),
        ("facts", "account_health") => {
            let account: Account = serde_json::from_str(key).map_err(|e| e.to_string())?;
            (
                ObjectKey::Health(account),
                Object::Health(from::<::store::core::outage::Health>(v)?),
            )
        }
        ("facts", "account") => (
            ObjectKey::Account(key.to_string()),
            Object::Account(from::<AccountFolder>(v)?),
        ),
        ("facts", "machine_listing") => (
            ObjectKey::Listing(MachineId::new(key)),
            Object::Listing(from(v)?),
        ),
        ("facts", "personal_schedule") => (
            ObjectKey::PersonalSchedules(ProjectId::new(key)),
            Object::PersonalSchedules(from(v)?),
        ),
        ("facts", "schedule_run") => {
            let (project, id) = key.rsplit_once(' ').ok_or("missing schedule run id")?;
            (
                ObjectKey::ScheduleRun(
                    ProjectId::new(project),
                    id.parse().map_err(|_| "invalid schedule run id")?,
                ),
                Object::ScheduleRun(from(v)?),
            )
        }
        ("facts", "schedule_report") => {
            let mut parts = key.rsplitn(3, ' ');
            let (Some(to), Some(name), Some(project)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err("schedule report key without its parts".into());
            };
            (
                ObjectKey::ScheduleReport(ProjectId::new(project), name.into(), to.into()),
                Object::ScheduleReport(from(v)?),
            )
        }
        ("facts", "schedule_queue") => (
            ObjectKey::ScheduleQueue(ProjectId::new(key)),
            Object::ScheduleQueue(from(v)?),
        ),
        ("facts", "variant") => (
            ObjectKey::Variant(key.to_string()),
            Object::Variant(from::<::store::core::variants::Variant>(v)?),
        ),
        ("facts", "investigation") => (
            ObjectKey::Investigation(GroupId::new(key)),
            Object::Investigation(from::<Investigation>(v)?),
        ),
        ("facts", "analysis") => (
            ObjectKey::Analysis(GroupId::new(key)),
            Object::Analysis(from::<Analysis>(v)?),
        ),
        ("facts", "offering") => (
            ObjectKey::Offering(OfferingId(key.parse().map_err(|_| bad())?)),
            Object::Offering(Box::new(from::<Offering>(v)?)),
        ),
        ("facts", "fall") => (
            ObjectKey::Fall(key.to_string()),
            Object::Fall(from::<Fall>(v)?),
        ),
        ("facts", "trends") => (
            ObjectKey::Trends,
            Object::Trends(from::<Option<TrendsRead>>(v)?.map(Box::new)),
        ),
        ("facts", "activity") => (
            ObjectKey::Activity(AgentId::new(key)),
            Object::Activity(from::<Track>(v)?),
        ),
        ("facts", "person_stop") => (
            ObjectKey::PersonStop(AgentId::new(key)),
            Object::PersonStop(from(v)?),
        ),
        ("facts", "setting") => {
            let k: Key = serde_json::from_str(key).map_err(|e| e.to_string())?;
            (ObjectKey::Setting(k), Object::Setting(from::<Entry>(v)?))
        }
        ("facts", "setting_revision") => (
            ObjectKey::SettingRevision(serde_json::from_str(key).map_err(|e| e.to_string())?),
            Object::SettingRevision(from(v)?),
        ),
        ("facts", "mirror_revision") => (
            ObjectKey::MirrorRevision(serde_json::from_str(key).map_err(|e| e.to_string())?),
            Object::MirrorRevision(from(v)?),
        ),
        ("projects", _) => (
            ObjectKey::Project(ProjectId::new(key)),
            Object::Project(from::<Project>(v)?),
        ),
        ("issues", _) => {
            let mut v = v;
            let issue: Issue = from(v.get_mut("issue").map(Value::take).ok_or_else(bad)?)?;
            let updated: Option<u64> =
                from(v.get_mut("updated").map(Value::take).unwrap_or(Value::Null))?;
            (
                ObjectKey::Issue(issue_id(key)?),
                Object::Issue {
                    issue,
                    updated,
                    revision: v
                        .get("revision")
                        .and_then(Value::as_u64)
                        .unwrap_or_default(),
                },
            )
        }
        ("plans", _) => (
            ObjectKey::Plan(issue_id(key)?),
            Object::Plan(from::<Plan>(v)?),
        ),
        ("rounds", _) => (
            ObjectKey::Round(
                issue_id(key)?,
                usize::try_from(round.ok_or_else(bad)?).map_err(|e| e.to_string())?,
            ),
            Object::Round(from::<Review>(v)?),
        ),
        ("groups", _) => (
            ObjectKey::Group(GroupId::new(key)),
            Object::Group(from::<Group>(v)?),
        ),
        ("agents", _) => (
            ObjectKey::Agent(AgentId::new(key)),
            Object::Agent(from::<Agent>(v)?),
        ),
        ("folders", _) => (
            ObjectKey::Folder(FolderId::new(key)),
            Object::Folder(from::<Folder>(v)?),
        ),
        ("decisions", _) => (
            ObjectKey::Decision(DecisionId(key.parse().map_err(|_| bad())?)),
            Object::Decision(from::<Decision>(v)?),
        ),
        ("workflows", _) => (
            ObjectKey::Workflow(issue_id(key)?),
            Object::Workflow(from::<IssueWorkflow>(v)?),
        ),
        ("steps", _) => (
            ObjectKey::Step(
                issue_id(key)?,
                u32::try_from(round.ok_or_else(bad)?).map_err(|e| e.to_string())?,
            ),
            Object::Step(from::<IssueStep>(v)?),
        ),
        ("records", _) => {
            let r = from::<Record>(v)?;
            (
                ObjectKey::Record(r.project.clone(), r.kind.clone(), r.key.clone()),
                Object::Record(r),
            )
        }
        ("record_versions", _) => (
            ObjectKey::RecordTop(ProjectId::new(key)),
            Object::RecordTop(from::<u64>(v)?),
        ),
        ("texts", _) => {
            let t = from::<Text>(v)?;
            (
                ObjectKey::Text(t.project.clone(), t.key.clone()),
                Object::Text(t),
            )
        }
        ("leases", _) => {
            let lease: ClientLease = from(v)?;
            (
                ObjectKey::Lease(lease.project.clone(), lease.kind.clone(), lease.key.clone()),
                Object::Lease(lease),
            )
        }
        ("case_projects", _) => (
            ObjectKey::CaseProject(ProjectId::new(key)),
            Object::CaseProject(from::<CaseProject>(v)?),
        ),
        ("cases", _) => {
            let c = from::<Case>(v)?;
            (
                ObjectKey::Case(c.project.clone(), c.key.clone()),
                Object::Case(c),
            )
        }
        ("case_bodies", _) => {
            let (project, case) = key.split_once('#').ok_or_else(bad)?;
            let text = |field: &str| v.get(field).and_then(Value::as_str).map(str::to_string);
            (
                ObjectKey::CaseBody(ProjectId::new(project), case.to_string()),
                Object::CaseBody(CaseBody {
                    diff: text("diff"),
                    text: text("text"),
                }),
            )
        }
        ("rules", _) => (
            ObjectKey::Rule(RuleId(key.parse().map_err(|_| bad())?)),
            Object::Rule(from::<Rule>(v)?),
        ),
        ("experiments", _) => (
            ObjectKey::Experiment(ExperimentId(key.parse().map_err(|_| bad())?)),
            Object::Experiment(Box::new(from::<Experiment>(v)?)),
        ),
        ("notes", _) => (
            ObjectKey::Note(key.to_string()),
            Object::Note(from::<Note>(v)?),
        ),
        ("writes", _) => (
            ObjectKey::Write(key.to_string()),
            Object::Write(from::<WriteRecord>(v)?),
        ),
        _ => return Err(bad()),
    })
}

#[cfg(test)]
use ::store::core as schedule_core;
#[cfg(test)]
#[path = "../../../../../tests/common/scheduled.rs"]
mod scheduled;

#[cfg(test)]
mod tests {
    use super::*;
    use ::store::core::model::{Outcome, Stage, WorkflowStages};
    use ::store::core::settings::Value as SettingValue;

    /// A count that outlived its first two records, and a hidden third one.
    fn notices() -> ::store::core::notice::Owned {
        use ::store::core::notice::{Kind, Live, Owned, Record, Source};
        let owner = ::store::core::Stream::Origin("omit".into());
        Owned {
            begun: 3,
            live: vec![Live {
                source: Source::Problem {
                    owner,
                    key: "tracker".into(),
                },
                notice: Record {
                    id: "c0ffee-3".into(),
                    kind: Kind::Problem,
                    project: None,
                    issue: None,
                    text: "tracker: the clacks are down".into(),
                    version: 2,
                    began_ms: 1_000,
                    ended_ms: None,
                },
                dismissed: true,
            }],
        }
    }

    /// One object of every kind with values in it, as a world keeps them.
    pub(crate) fn every_kind() -> Vec<(ObjectKey, Object)> {
        let ankh = ProjectId::new("ankh");
        let twelve = IssueId::new("ankh", "nowhere#12");
        let world = ::store::core::World::default();
        let mut issue = ::store::core::model::Issue {
            labels: Some(vec!["lamps".into()]),
            paths: vec![],
            publication: ::store::core::plans::Publication {
                revision: 1,
                deleted: [::store::core::plans::Entry::Label("lamps".into())].into(),
                ..Default::default()
            },
            pieces: Vec::new(),
            id: twelve.clone(),
            title: "Find who rang the bell".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: vec![IssueId::new("ankh", "3")],
            order: 7,
            from_outside: true,
            stage: Stage::InReview { round: 2 },
            home: Some(MachineId::new("sto-lat")),
            group: Some(GroupId::new("watch")),
            folder: None,
            other_folders: vec![],
            plan: None,
            review_ok: false,
            checks_ok: Some(true),
            main_red: vec![],
            pulls: [(ankh.clone(), "57".to_string())].into(),
            merged: Default::default(),
            fork_pulls: Default::default(),
            branches_checked: Default::default(),
            open_pull_branches: Default::default(),
            linked_branches: Default::default(),
            branches: Default::default(),
            heads: Default::default(),
            closed: Default::default(),
            fix: vec!["say which tower".into()],
            told: true,
            fix_keeps_round: false,
            review_meters: Vec::new(),
            round: 2,
            closed_by_loop: false,
            after_merge: Default::default(),
            was_open: true,
            has_merged: false,
            review_waived: false,
            preparation: Default::default(),
            reviews: vec![],
            person_checks: vec![],
            moved: None,
            send_backs: 1,
            escalations: vec![],
            renewed_at: None,
            started_by: None,
            measured: None,
            outcomes: vec![::store::core::model::OutcomeCount {
                role: Role::Reviewer,
                ran_as: Some("vimes".into()),
                outcome: Outcome::BorneOut,
                count: 2,
            }],
            messages: Vec::new(),
            peers: Default::default(),
            tests: None,
            revised_from: [(ankh.clone(), "c0ffee".to_string())].into(),
            tells_from: 40,
            questions: Vec::new(),
            flow: None,
            tidy: Default::default(),
            selection: Default::default(),
        };
        issue.plan = None;
        let snapshot =
            world.snapshot_merge(&issue, &ankh, "57", "feed", Some(vec!["watch.rs".into()]));
        let mut world = world;
        world.apply(&::store::core::Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&::store::core::Event::Landed {
            project: ankh.clone(),
            upto: "feed".into(),
            baseline: None,
            commits: vec![],
            history: vec![snapshot],
        });
        let merge = world
            .objects()
            .objects
            .into_iter()
            .find(|(k, _)| matches!(k, ObjectKey::Merge(_)))
            .unwrap();
        vec![
            merge,
            (ObjectKey::Log, Object::Log(Some("log-1".into()))),
            (ObjectKey::Held, Object::Held(true)),
            (ObjectKey::HeldSince, Object::HeldSince(Some(5))),
            (ObjectKey::Applied, Object::Applied(42)),
            (
                ObjectKey::PlainModels,
                Object::PlainModels(
                    [(
                        (Scope::Project(ankh.clone()), Some(Role::Author)),
                        "opus".to_string(),
                    )]
                    .into(),
                ),
            ),
            (ObjectKey::AsOf, Object::AsOf(Some(1_700_000_000_000))),
            (
                ObjectKey::PersonalSchedules(ankh.clone()),
                Object::PersonalSchedules(Default::default()),
            ),
            (
                ObjectKey::ScheduleQueue(ankh.clone()),
                Object::ScheduleQueue(Default::default()),
            ),
            (
                ObjectKey::Milestones(ankh.clone()),
                Object::Milestones(
                    [
                        (
                            MilestoneId::new("Hogswatch"),
                            OpenMilestone {
                                due: Some("2026-12-24".into()),
                                number: None,
                            },
                        ),
                        (
                            MilestoneId::new("Night Watch 1"),
                            OpenMilestone {
                                due: None,
                                number: Some(7),
                            },
                        ),
                    ]
                    .into(),
                ),
            ),
            (
                ObjectKey::Channel(ankh.clone()),
                Object::Channel(Channel::Lost),
            ),
            (
                ObjectKey::SummaryBody(twelve.clone()),
                Object::SummaryBody(::store::core::summary::Body {
                    hash: "bell".into(),
                    excerpt: "Wind the clock".into(),
                    observed_ms: 2,
                }),
            ),
            (
                ObjectKey::SummaryInput(twelve.clone()),
                Object::SummaryInput(::store::core::summary::Input {
                    fingerprint: "bell".into(),
                    changed_ms: 3,
                }),
            ),
            (
                ObjectKey::SummaryHistory(twelve.clone()),
                Object::SummaryHistory(::store::core::summary::History {
                    attempted: ["bell".into()].into(),
                    latest: Some(::store::core::summary::Summary {
                        line: "Repair the clock".into(),
                        sentences: vec!["The clock stopped.".into(), "Wind it.".into()],
                        stages: [("plan".into(), "Check the key".into())].into(),
                    }),
                    failure: Some(::store::core::summary::Failure::Exit),
                    said: Some(String::new()),
                    unsent: Some("bell".into()),
                }),
            ),
            (
                ObjectKey::Notices(::store::core::Stream::Origin("omit".into())),
                Object::Notices(notices()),
            ),
            (
                ObjectKey::Tidy(::store::core::Stream::Global),
                Object::Tidy(Default::default()),
            ),
            (
                ObjectKey::SummaryBudget,
                Object::SummaryBudget(Default::default()),
            ),
            (
                ObjectKey::ProjectPause(ankh.clone()),
                Object::ProjectPause(1_700_000_000_000),
            ),
            (
                ObjectKey::MilestoneRun(ankh.clone(), MilestoneId::new("Hogswatch")),
                Object::MilestoneRun(::store::core::milestone_run::MilestoneRun {
                    revision: 6,
                    state: ::store::core::milestone_run::RunState::Paused,
                    since_ms: Some(1_700_000_000_000),
                    until: None,
                    until_stage: Some("plan-review".into()),
                    pending: [(
                        ::store::core::milestone_run::Action::Stop,
                        ::store::core::milestone_run::Pending {
                            at_ms: 1_700_000_600_000,
                            until: None,
                            until_stage: None,
                        },
                    )]
                    .into(),
                }),
            ),
            (
                ObjectKey::ForkFailures(IssueId::new("ankh", "12")),
                Object::ForkFailures(vec![::store::core::warm::ForkFailure {
                    warm: "0b1c".into(),
                    why: "no transcript".into(),
                    at_ms: 1_700_000_000_000,
                }]),
            ),
            (
                ObjectKey::Warm(ankh.clone(), "plan review".into()),
                Object::Warm(Box::new(::store::core::warm::Warm {
                    revision: 3,
                    asked: true,
                    session: Some(::store::core::warm::Session {
                        spec: ::store::core::warm::Spec {
                            project: ankh.clone(),
                            stage: "plan review".into(),
                            machine: MachineId::new("pseudopolis"),
                            runtime: "hex".into(),
                            account: None,
                            model: Some("opus".into()),
                            effort: None,
                            source: "sha256:ab".into(),
                        },
                        id: "0b1c".into(),
                        runner: "clacks".into(),
                        folder: "/srv/watch/readers".into(),
                        started_ms: 1_700_000_000_000,
                        terminal: Some("t1".into()),
                        phase: ::store::core::warm::Phase::Stopping {
                            failed: Some("it timed out".into()),
                        },
                    }),
                })),
            ),
            (
                ObjectKey::ProjectFile(ankh.clone()),
                Object::ProjectFile(ProjectFileState {
                    flow_unread: Some("it is not a file".into()),
                    history_from: None,
                    commit: "abc".into(),
                    applied: Some("abc".into()),
                    error: None,
                    tracker: Some(("jira".into(), Some("WATCH".into()))),
                    landed: Some("abc".into()),
                }),
            ),
            (
                ObjectKey::Issue(twelve.clone()),
                Object::Issue {
                    issue,
                    updated: Some(9),
                    revision: 4,
                },
            ),
            (
                ObjectKey::Round(twelve.clone(), 1),
                Object::Round(Review {
                    size: None,
                    opened: None,
                    took_ms: None,
                    round: 2,
                    reviewer: Some(AgentId::new("reviewer-1")),
                    approve: false,
                    points: vec!["name the tower".into()],
                    replies: vec![],
                    states: vec![],
                    outcome: Some(Outcome::BorneOut),
                    ran_as: Some("vimes".into()),
                    tests: None,
                    heads: [(
                        ankh.clone(),
                        ::store::core::prompt::Revision {
                            pull: "57".into(),
                            head: "c0ffee".into(),
                        },
                    )]
                    .into(),
                }),
            ),
            (
                ObjectKey::StoppedIssue(twelve.clone()),
                Object::StoppedIssue(AgentId::new("author-1")),
            ),
            (
                ObjectKey::MachineSlots(MachineId::new("sto-lat")),
                Object::MachineSlots(::store::core::machine::Limits::sessions(Some(2))),
            ),
            (
                ObjectKey::SlotHolder(twelve.clone()),
                Object::SlotHolder(MachineId::new("sto-lat")),
            ),
            (
                ObjectKey::Health(Account::of("hex", MachineId::new("sto-lat"))),
                Object::Health(::store::core::outage::Health {
                    failures: 3,
                    issues: [IssueId::new("watch", "1"), IssueId::new("watch", "2")].into(),
                    line: "API Error: 529 overloaded".into(),
                    retry_ms: Some(600_000),
                    probe: Some(::store::core::outage::Probe::Issue {
                        issue: IssueId::new("watch", "1"),
                        role: Role::Refiner,
                    }),
                    agent: Some(AgentId::new("refiner-3")),
                }),
            ),
            (
                ObjectKey::Account("night".into()),
                Object::Account(AccountFolder {
                    runtime: "claude".into(),
                    machine: MachineId::new("sto-lat"),
                    folder: "/home/vimes/.claude-night".into(),
                }),
            ),
            (
                ObjectKey::Listing(MachineId::new("ankh")),
                Object::Listing(Box::new(::store::core::listing::Listing {
                    since_ms: 7,
                    folders: vec![::store::core::listing::ListedFolder {
                        project: ProjectId::new("watch"),
                        machine: MachineId::new("ankh"),
                        slot: "main".into(),
                        path: "/srv/watch".into(),
                        kind: ::store::core::model::FolderKind::Main,
                        clones: false,
                    }],
                    settings: vec![(
                        (
                            ::store::core::settings::Scope::Global,
                            Some(Role::Author),
                            "starts".into(),
                        ),
                        ::store::core::settings::Value::Number(4),
                    )],
                    ..Default::default()
                })),
            ),
            (
                ObjectKey::PersonStop(AgentId::new("author-1")),
                Object::PersonStop(Some(3)),
            ),
            (
                ObjectKey::Workflow(twelve.clone()),
                Object::Workflow(IssueWorkflow {
                    agents: Default::default(),
                    agents_commit: None,
                    issue: twelve.clone(),
                    stages: Some(WorkflowStages::Legacy(
                        json!([{"key": "plan", "prompt": "Ring the bell"}]),
                    )),
                    planned: true,
                    runs: true,
                    until: Some("plan".into()),
                    at_ms: 1_764_770_000_000,
                }),
            ),
            (
                ObjectKey::Step(twelve.clone(), 3),
                Object::Step(IssueStep {
                    model: None,
                    brief: None,
                    runtime: None,
                    effort: None,
                    session: None,
                    base: Some("a".repeat(40)),
                    base_given: true,
                    agent: Some("code-reviewer".into()),
                    issue_text: None,
                    corpus: None,
                    feedback: Some(::store::core::model::SessionFeedback {
                        read_ms: 1_764_772_460_000,
                        judged: true,
                        corrections: vec![::store::core::model::Correction {
                            turn: "41".into(),
                            prompt: "No, the other bell".into(),
                            evidence: None,
                        }],
                        arm: Some("mod".into()),
                        ..Default::default()
                    }),
                    by_loop: None,
                    outcome_sent: Some(::store::core::model::OutcomeSent {
                        at_ms: 1_764_772_460_001,
                        failed: None,
                    }),
                    issue: twelve.clone(),
                    step: 3,
                    stage: "review".into(),
                    seat: Some("reviewer-2".into()),
                    kind: ::store::core::model::StepKind::Session,
                    machine: MachineId::new("sto-lat"),
                    started_ms: 1_764_770_000_000,
                    ended_ms: Some(1_764_770_060_000),
                    until_ms: Some(1_764_770_180_000),
                    result: Some(::store::core::model::StepResult::Failed(
                        "the clacks went down".into(),
                    )),
                    version: 1,
                    again: true,
                    was: Some(::store::core::model::WasStep {
                        machine: MachineId::new("pseudopolis"),
                        step: 9,
                    }),
                    body: json!({"tab": 3, "prompt": "Ring the bell"})
                        .as_object()
                        .cloned()
                        .unwrap_or_default(),
                }),
            ),
            (
                ObjectKey::Record(ankh.clone(), "order".into(), "issues/6".into()),
                Object::Record(Record {
                    project: ankh.clone(),
                    kind: "order".into(),
                    key: "issues/6".into(),
                    version: 7,
                    at_ms: 1_764_770_000_000,
                    body: Some(json!({"milestone": "Hogswatch"})),
                }),
            ),
            (
                ObjectKey::Record(ProjectId::new(""), "tabs".into(), "open".into()),
                Object::Record(Record {
                    project: ProjectId::new(""),
                    kind: "tabs".into(),
                    key: "open".into(),
                    version: 1,
                    at_ms: 1_764_770_000_000,
                    body: Some(json!([3])),
                }),
            ),
            (ObjectKey::RecordTop(ankh.clone()), Object::RecordTop(7)),
            (
                ObjectKey::Text(ankh.clone(), "step/6/1/gathered".into()),
                Object::Text(Text {
                    project: ankh.clone(),
                    key: "step/6/1/gathered".into(),
                    version: 2,
                    at_ms: 1_764_770_000_000,
                    text: Some("The bell rang at the Watch House".into()),
                }),
            ),
            (
                ObjectKey::Lease(ankh.clone(), "drive".into(), "morpork".into()),
                Object::Lease(::store::core::model::ClientLease {
                    project: ankh.clone(),
                    kind: "drive".into(),
                    key: "morpork".into(),
                    holder: Some(::store::core::model::LeaseHolder {
                        machine: MachineId::new("morpork"),
                        pid: 4242,
                    }),
                    epoch: 1,
                    until_ms: 1_764_770_180_000,
                }),
            ),
            (
                ObjectKey::Lease(ankh.clone(), "hub".into(), String::new()),
                Object::Lease(::store::core::model::ClientLease {
                    project: ankh.clone(),
                    kind: "hub".into(),
                    key: String::new(),
                    holder: None,
                    epoch: 3,
                    until_ms: 1_764_770_000_000,
                }),
            ),
            (
                ObjectKey::Setting((Scope::Project(ankh), Some(Role::Reviewer), "rounds".into())),
                Object::Setting(Entry {
                    value: SettingValue::Number(2),
                    by: "person".into(),
                }),
            ),
            (
                ObjectKey::SettingRevision((Scope::Global, None, "sync_every".into())),
                Object::SettingRevision(4),
            ),
            (
                ObjectKey::MirrorRevision((
                    "fake:ankh-morpork/watch".into(),
                    ::store::core::version::MirrorObject::Issue(12),
                )),
                Object::MirrorRevision(3),
            ),
            (
                ObjectKey::CaseProject(ProjectId::new("ankh")),
                Object::CaseProject(CaseProject {
                    pass: 2,
                    listed_ms: Some(1_764_770_000_000),
                    since_ms: None,
                }),
            ),
            (
                ObjectKey::Case(ProjectId::new("ankh"), "nowhere#12".into()),
                Object::Case(Case {
                    slot: Some(MachineId::new("sto-lat")),
                    text_key: Some("case/nowhere#12/text".into()),
                    tests: vec!["tests/bell.rs".into()],
                    ..Case::listed(
                        &ProjectId::new("ankh"),
                        "nowhere#12",
                        Some("57".into()),
                        1_764_770_000_000,
                    )
                }),
            ),
            (
                ObjectKey::CaseBody(ProjectId::new("ankh"), "nowhere#12".into()),
                Object::CaseBody(CaseBody {
                    diff: Some("+ the bell rings at dusk".into()),
                    text: None,
                }),
            ),
            (ObjectKey::Decision(DecisionId(4)), {
                let (cost, point) = Decision::ruling_cost(true);
                Object::Decision(Decision {
                    id: DecisionId(4),
                    issue: twelve,
                    by: AgentId::new("arbiter-1"),
                    kind: DecisionKind::Ruling { approve: true },
                    question: "merge?".into(),
                    options: vec!["merge".into(), "fix first".into()],
                    chosen: 0,
                    reason: "it holds".into(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    outcome: Some(Outcome::Kept),
                    ran_as: Some("vetinari".into()),
                    cost: Some(cost),
                    point: Some(point),
                })
            }),
        ]
    }

    #[test]
    fn every_kind_of_object_reads_back_as_it_was_put() {
        let mut objects = every_kind();
        let (_, run) = scheduled::live();
        objects.push((
            ObjectKey::ScheduleRun(run.window.project.clone(), run.run.id),
            Object::ScheduleRun(Box::new(run)),
        ));
        objects.push((
            ObjectKey::ScheduleReport(ProjectId::new("night watch"), "bell".into(), "5f1c".into()),
            Object::ScheduleReport(
                serde_json::from_value(json!({
                    "place": {
                        "source": {"pull": true, "service": "fake", "name": "ankh-morpork/watch"},
                        "key": "12"
                    },
                    "comment": "9001",
                    "wanted": 7,
                    "settled": 5,
                    "failed": 6,
                    "sent": {"run": 7, "until_ms": 180_000, "again": true},
                    "unsure": true,
                    "absent": true,
                    "problem": "the answer was lost"
                }))
                .unwrap(),
            ),
        ));
        let slot = ::store::core::capacity::Slot {
            machine: MachineId::new("sto-lat"),
            owner: ::store::core::Stream::Issue(IssueId::new("watch", "12")),
            command: true,
            job: "watch#12 check".into(),
        };
        objects.push((ObjectKey::SlotRequest(slot.clone()), Object::SlotRequest(3)));
        objects.push((ObjectKey::SlotGrant(slot), Object::SlotGrant(3)));
        let (key, workflow) = objects
            .iter()
            .find_map(|(k, o)| match o {
                Object::Workflow(w) => Some((k.clone(), w.clone())),
                _ => None,
            })
            .unwrap();
        for stages in [
            None,
            Some(WorkflowStages::from_values(vec![json!({"name":"plan"})])),
        ] {
            objects.push((
                key.clone(),
                Object::Workflow(IssueWorkflow {
                    stages,
                    ..workflow.clone()
                }),
            ));
        }
        for (key, object) in objects {
            let (at, body) = put(&key, &object).unwrap_or_else(|e| panic!("{key:?}: {e}"));
            let back = get(at.table, &at.kind, &at.key, at.round, &body)
                .unwrap_or_else(|e| panic!("{key:?}: {e}"));
            assert_eq!(back, (key.clone(), object), "{key:?} as {at:?}");
        }
    }

    #[test]
    fn an_issue_key_with_a_hash_reads_back() {
        assert_eq!(
            issue_id("ankh#nowhere#5").unwrap(),
            IssueId::new("ankh", "nowhere#5")
        );
        assert!(issue_id("ankh").is_err());
    }
}
