use crate::Answer;
use crate::ids::{MachineId, ProjectId};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Document {
    pub path: String,
    pub machine: Option<MachineId>,
}

#[derive(Serialize, Deserialize)]
pub struct Documents {
    pub project: ProjectId,
    pub documents: Vec<Document>,
    pub errors: Vec<String>,
}

pub type LocalDocuments = Box<dyn FnOnce() -> Result<Documents, String> + Send>;

impl Documents {
    pub fn encode(mut self) -> Result<String, String> {
        self.documents.sort();
        self.documents.dedup();
        self.errors.sort();
        serde_json::to_string(&self).map_err(|e| e.to_string())
    }

    pub(crate) fn compose(repository: Result<Answer, String>, local: LocalDocuments) -> Answer {
        Answer::Later(Box::new(move || {
            let tracked = repository.and_then(Answer::wait).and_then(|text| {
                serde_json::from_str::<Self>(&text).map_err(|_| "invalid document list".to_owned())
            });
            match (tracked, local()) {
                (Ok(mut a), Ok(b)) => {
                    a.documents.extend(b.documents);
                    a.errors.extend(b.errors);
                    a.encode()
                }
                (Ok(mut a), Err(why)) => {
                    a.errors.push(why);
                    a.encode()
                }
                (Err(why), Ok(mut b)) => {
                    b.errors.push(format!("repository: {why}"));
                    b.encode()
                }
                (Err(a), Err(b)) => Err(format!("repository: {a}, {b}")),
            }
        }))
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct ProjectSession {
    pub runtime: String,
    pub machine: String,
    pub session_id: String,
    pub folder: String,
    pub first_prompt: String,
    pub pull_requests: Vec<String>,
    pub cost_cents: Option<u64>,
    pub last_active_ms: i64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct History {
    pub sessions: Vec<ProjectSession>,
    pub errors: Vec<String>,
}

impl History {
    pub fn order(&mut self) {
        let mut seen = std::collections::BTreeSet::new();
        self.sessions.sort_by(|a, b| {
            b.last_active_ms.cmp(&a.last_active_ms).then_with(|| {
                (&a.machine, &a.runtime, &a.session_id).cmp(&(
                    &b.machine,
                    &b.runtime,
                    &b.session_id,
                ))
            })
        });
        self.sessions
            .retain(|s| seen.insert((s.machine.clone(), s.runtime.clone(), s.session_id.clone())));
        self.errors.sort();
        self.errors.dedup();
    }
}
