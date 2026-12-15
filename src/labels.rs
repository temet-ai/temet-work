//! An issue's labels and milestone on its tracker: `temet-work tracker` reads what it has
//! and can take, `label` adds labels and `assign-milestone` gives it a milestone.

use serde_json::{Value, json};
use temet_work_core::ids::IssueId;
use temet_work_core::version::{Guard, Version};
use temet_work_core::write::{Progress, Write};
use temet_work_core::{Command, Request};

use crate::socket::Reply;

/// How many times a pending write is asked after, one [`pause`] apart.
const ASKS: usize = 30;

/// What to do with the issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Print what the issue has and what its repository offers.
    Show,
    /// Add these labels and keep the ones it has.
    Label(Vec<String>),
    /// Put it in this open milestone, when it has none.
    Milestone(u64),
}

/// One of the three commands, as a person or an MCP client gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub issue: IssueId,
    number: u64,
    pub edit: Edit,
    /// The version the caller decided on; the one read now when none.
    pub expect: Option<Version>,
}

/// The wait between two looks at a pending write.
pub fn pause() {
    std::thread::sleep(std::time::Duration::from_secs(1));
}

impl Ask {
    fn new(issue: &str, edit: Edit, expect: Option<Version>) -> Result<Self, String> {
        let id = IssueId::parse(issue).ok_or_else(|| {
            format!("{issue} is not an issue; write project#key, such as watch#44")
        })?;
        let number = id
            .key
            .parse()
            .map_err(|_| format!("{issue} has no number, so its tracker's labels are not read"))?;
        Ok(Self {
            issue: id,
            number,
            edit,
            expect,
        })
    }

    /// Reads the command line; none when it is another command.
    pub fn parse(args: &[String]) -> Option<Result<Self, String>> {
        let usage = match args.first()?.as_str() {
            "tracker" => "tracker ISSUE",
            "label" => "label ISSUE LABEL... [--expect VERSION]",
            "assign-milestone" => "assign-milestone ISSUE NUMBER [--expect VERSION]",
            _ => return None,
        };
        let usage = || format!("usage: temet-work {usage}");
        let mut words = Vec::new();
        let mut expect = None;
        let mut it = args[1..].iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--expect" if expect.is_none() && args[0] != "tracker" => match it.next() {
                    Some(v) => expect = Some(Version::parse(v)),
                    None => return Some(Err(usage())),
                },
                a if a.starts_with("--") => return Some(Err(usage())),
                a => words.push(a),
            }
        }
        let edit = match (args[0].as_str(), words.as_slice()) {
            ("tracker", [_]) => Edit::Show,
            ("label", [_, labels @ ..]) if !labels.is_empty() => {
                Edit::Label(labels.iter().map(ToString::to_string).collect())
            }
            ("assign-milestone", [_, n]) => match n.parse() {
                Ok(n) => Edit::Milestone(n),
                Err(_) => return Some(Err(usage())),
            },
            _ => return Some(Err(usage())),
        };
        Some(Self::new(words[0], edit, expect))
    }

    /// Reads an MCP tool's arguments; none when it is another tool.
    pub fn tool(name: &str, args: &Value) -> Option<Result<Self, String>> {
        let edit = match name {
            "tracker" => Ok(Edit::Show),
            "label" => args["labels"]
                .as_array()
                .filter(|l| !l.is_empty())
                .and_then(|l| l.iter().map(|v| v.as_str().map(String::from)).collect())
                .map(Edit::Label)
                .ok_or("labels needs a list of label names"),
            "assign_milestone" => args["milestone"]
                .as_u64()
                .map(Edit::Milestone)
                .ok_or("milestone needs an open milestone's number"),
            _ => return None,
        };
        let expect = args["expect"].as_str().map(Version::parse);
        Some(
            edit.map_err(String::from).and_then(|edit| {
                Self::new(args["issue"].as_str().unwrap_or_default(), edit, expect)
            }),
        )
    }

    /// The read the command starts with.
    pub fn read(&self) -> Command {
        Command::Repo {
            repo: self.issue.project.0.clone(),
        }
    }

    /// Reads the repository once as `read` asks, then sends at most one write and asks
    /// after it until it is finished or [`ASKS`] looks have passed.
    pub fn run(
        &self,
        read: &Request,
        send: &mut dyn FnMut(&Request) -> Result<Reply, String>,
        pause: &mut dyn FnMut(),
    ) -> Result<Reply, String> {
        let state = match send(read)? {
            Reply::Repo { state } => state,
            refused @ Reply::Refused { .. } => return Ok(refused),
            _ => return Err("the daemon did not give the repository's state".into()),
        };
        let (write, version) = match self.planned(&state) {
            Ok(Planned::Say(text)) => return Ok(Reply::Done { text }),
            Ok(Planned::Send(write, version)) => (write, version),
            Err(why) => {
                return Ok(Reply::Refused {
                    why,
                    conflict: None,
                });
            }
        };
        let id = crate::cli::fresh_id()?;
        let request = Request {
            command: Command::Write {
                repo: self.issue.project.0.clone(),
                id: id.clone(),
                write,
                guard: Guard {
                    expect: Some(version),
                    force: false,
                },
            },
            ..read.clone()
        };
        let mut reply = send(&request)?;
        for _ in 0..ASKS {
            if !matches!(
                &reply,
                Reply::Write {
                    progress: Progress::Pending,
                    ..
                }
            ) {
                break;
            }
            pause();
            reply = send(&request)?;
        }
        let issue = &self.issue;
        Ok(match reply {
            Reply::Write { progress, .. } => match progress {
                Progress::Done { .. } => Reply::Done {
                    text: match &self.edit {
                        Edit::Milestone(n) => format!("{issue} is in milestone {n}"),
                        Edit::Label(l) => format!("{issue} has the labels {}", l.join(", ")),
                        Edit::Show => String::new(),
                    },
                },
                Progress::Failed { why, .. } => Reply::Refused {
                    why,
                    conflict: None,
                },
                Progress::Pending => Reply::Refused {
                    why: format!(
                        "write {id} is not confirmed yet; temet-work tracker {issue} lists it \
                         under pending until it is"
                    ),
                    conflict: None,
                },
            },
            other => other,
        })
    }

    fn planned(&self, state: &Value) -> Result<Planned, String> {
        let issue = &self.issue;
        let rows = |key: &str| state[key].as_array().map(Vec::as_slice).unwrap_or_default();
        let found = rows("issues")
            .iter()
            .find(|i| i["number"].as_u64() == Some(self.number))
            .ok_or_else(|| format!("{issue} is not an open issue of its repository"))?;
        let has: Vec<&str> = rows_of(&found["labels"], "name");
        let version = || {
            self.expect
                .clone()
                .or_else(|| found["version"].as_str().map(Version::parse))
                .ok_or_else(|| format!("the daemon gave no version of {issue}"))
        };
        match &self.edit {
            Edit::Show => {
                let pick = |row: &Value, keys: &[&str]| -> Value {
                    keys.iter()
                        .map(|k| ((*k).to_string(), row[*k].clone()))
                        .collect::<serde_json::Map<_, _>>()
                        .into()
                };
                let all = |key: &str, keys: &[&str]| -> Vec<Value> {
                    rows(key).iter().map(|row| pick(row, keys)).collect()
                };
                let pending: Vec<Value> = rows("pending")
                    .iter()
                    .filter(|w| w["issue"].as_u64() == Some(self.number) && w["state"] == "pending")
                    .map(|w| pick(w, &["id", "kind"]))
                    .collect();
                let shown = json!({
                    "issue": issue.to_string(),
                    "title": found["title"],
                    "labels": has,
                    "milestone": found["milestone"],
                    "version": found["version"],
                    "pending": pending,
                    "can_take": {
                        "labels": all("labels", &["name", "description"]),
                        "milestones": all("milestones", &["number", "title", "description"]),
                    },
                });
                serde_json::to_string_pretty(&shown)
                    .map(Planned::Say)
                    .map_err(|e| e.to_string())
            }
            Edit::Label(add) => {
                let known = rows_of(&state["labels"], "name");
                let mut labels: Vec<String> = has.iter().map(ToString::to_string).collect();
                for label in add {
                    let name = known
                        .iter()
                        .find(|k| k.eq_ignore_ascii_case(label))
                        .ok_or_else(|| {
                            format!("{} has no label {label}", state_name(state, issue))
                        })?;
                    if !labels.iter().any(|l| l.eq_ignore_ascii_case(name)) {
                        labels.push((*name).to_string());
                    }
                }
                if labels.len() == has.len() {
                    return Ok(Planned::Say(format!(
                        "{issue} has the labels {} already",
                        add.join(", ")
                    )));
                }
                let write = Write::Labels {
                    issue: self.number,
                    labels,
                };
                Ok(Planned::Send(write, version()?))
            }
            Edit::Milestone(n) => {
                match found["milestone"].as_u64() {
                    Some(at) if at == *n => {
                        return Ok(Planned::Say(format!("{issue} is in milestone {n} already")));
                    }
                    Some(at) => {
                        return Err(format!("{issue} is in milestone {at} and stays there"));
                    }
                    None => {}
                }
                if !rows("milestones")
                    .iter()
                    .any(|m| m["number"].as_u64() == Some(*n))
                {
                    return Err(format!(
                        "{} has no open milestone {n}",
                        state_name(state, issue)
                    ));
                }
                let write = Write::Move {
                    issue: self.number,
                    milestone: Some(*n),
                };
                Ok(Planned::Send(write, version()?))
            }
        }
    }
}

/// What the repository's state leaves to do.
enum Planned {
    /// Nothing is sent; the text is the answer.
    Say(String),
    /// One guarded write.
    Send(Write, Version),
}

fn rows_of<'a>(rows: &'a Value, key: &str) -> Vec<&'a str> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[key].as_str())
        .collect()
}

fn state_name(state: &Value, issue: &IssueId) -> String {
    state["repo"]
        .as_str()
        .map_or_else(|| issue.project.0.clone(), String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_pending_write_is_asked_after_a_counted_number_of_times() {
        let ask = Ask::parse(&line(&["label", "watch#12", "area: lamps"]))
            .expect("label")
            .unwrap();
        let state = json!({"repo": "ankh-morpork/watch", "labels": [{"name": "area: lamps"}],
            "issues": [{"number": 12, "labels": [], "milestone": null, "version": "v1-a"}]});
        for (finishes_at, sends, pauses) in [(Some(1), 2, 0), (Some(3), 4, 2), (None, 32, 30)] {
            let (mut sent, mut paused) = (Vec::new(), 0);
            let reply = ask
                .run(
                    &Request::new(None, ask.read()),
                    &mut |r| {
                        sent.push(r.command.clone());
                        let done = finishes_at.is_some_and(|n| sent.len() > n);
                        Ok(match &r.command {
                            Command::Repo { .. } => Reply::Repo {
                                state: state.clone(),
                            },
                            Command::Write { id, .. } => Reply::Write {
                                id: id.clone(),
                                progress: if done {
                                    Progress::Done {
                                        done: temet_work_core::write::Written::Labels {
                                            issue: 12,
                                            labels: vec!["area: lamps".into()],
                                        },
                                    }
                                } else {
                                    Progress::Pending
                                },
                            },
                            other => panic!("{other:?}"),
                        })
                    },
                    &mut || paused += 1,
                )
                .unwrap();
            assert_eq!((sent.len(), paused), (sends, pauses), "{finishes_at:?}");
            assert!(sent[1..].iter().all(|c| c == &sent[1]), "one id, one write");
            assert_eq!(
                matches!(reply, Reply::Done { .. }),
                finishes_at.is_some(),
                "{reply:?}"
            );
        }

        for bad in [
            &["tracker"][..],
            &["tracker", "watch#12", "--expect", "v1-a"],
            &["label", "watch#12"],
            &["label", "watch", "a"],
            &["label", "watch#LAMP-1", "a"],
            &["assign-milestone", "watch#12"],
            &["assign-milestone", "watch#12", "Night"],
            &["assign-milestone", "watch#12", "3", "--force"],
        ] {
            assert!(Ask::parse(&line(bad)).expect("ours").is_err(), "{bad:?}");
        }
        assert!(Ask::parse(&line(&["status"])).is_none());
    }
}
