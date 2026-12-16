//! Reading what a replaced author pushed and posted on its issue's pull
//! requests: one set of reads per replacement, however often the loop asks.

use super::*;
use temet_work_world::handover::{
    COMMENT_CHARS, HandoverAsk, HandoverComment, MOST_COMMENTS, MOST_COMMITS, RepoHandover, cut,
};
use temet_work_world::ids::AgentId;

/// What the code host said of one pull request to read.
pub(crate) struct Asked {
    ask: HandoverAsk,
    pull: read::Pull,
    comments: Vec<PullComment>,
}

/// What asking the code host for a replaced author's pull requests found.
pub(crate) struct HandoverPulled {
    issue: IssueId,
    from: AgentId,
    since_ms: u64,
    asked: Result<Vec<Asked>, String>,
}

/// What reading a replaced author's pull requests found.
pub(crate) struct HandoverDone {
    issue: IssueId,
    from: AgentId,
    repos: Result<Vec<RepoHandover>, String>,
}

fn unread(issue: &IssueId, from: &AgentId, why: String) -> Outcome {
    Outcome::Done {
        events: vec![Event::HandoverRead {
            issue: issue.clone(),
            from: from.clone(),
            repos: Vec::new(),
            unread: Some(why),
        }],
        effects: Vec::new(),
    }
}

impl CodeHosts {
    /// Reads, away from the loop, each pull request in `asks` from its code host
    /// and from the shared copy. One replacement already being read starts
    /// nothing; any failure is an [`Event::HandoverRead`] that says why.
    pub(crate) fn read_handover(
        &mut self,
        world: &World,
        issue: &IssueId,
        from: &AgentId,
        since_ms: u64,
        asks: &[HandoverAsk],
    ) -> Outcome {
        if self.handing.contains(from) {
            return Outcome::done();
        }
        if let Err(why) = self.shared_copies() {
            return unread(issue, from, why);
        }
        let mut routes = Vec::new();
        for ask in asks {
            match self.host_for(world, &ask.project) {
                Ok(route) => routes.push((ask.clone(), route)),
                Err(why) => return unread(issue, from, why),
            }
        }
        self.handing.insert(from.clone());
        let blocks = routes.iter().any(|(_, r)| r.0.blocks());
        let (issue, from) = (issue.clone(), from.clone());
        let (lost_issue, lost_from) = (issue.clone(), from.clone());
        Outcome::later(work(
            blocks,
            async move {
                let mut asked = Vec::new();
                for (ask, route) in routes {
                    let (host, _, name) = &route;
                    let what = format!("pull request {} of {name}", ask.number);
                    let found = async {
                        host.pull(name, &ask.number, false)
                            .await
                            .map_err(|e| format!("{what}: {e}"))?;
                        let comments = host
                            .comments(name, &ask.number, since_ms)
                            .await
                            .map_err(|e| format!("the comments of {what}: {e}"))?;
                        let repo = repo_of(&route, &ask.project)?;
                        let pull = read::Pull {
                            head: host.pull_ref(&ask.number),
                            number: ask.number.clone(),
                            repo,
                        };
                        Ok::<_, String>((pull, comments))
                    }
                    .await;
                    match found {
                        Ok((pull, comments)) => asked.push(Asked {
                            ask,
                            pull,
                            comments,
                        }),
                        Err(why) => {
                            return HandoverPulled {
                                issue,
                                from,
                                since_ms,
                                asked: Err(why),
                            };
                        }
                    }
                }
                HandoverPulled {
                    issue,
                    from,
                    since_ms,
                    asked: Ok(asked),
                }
            },
            move |why| HandoverPulled {
                issue: lost_issue,
                from: lost_from,
                since_ms,
                asked: Err(why),
            },
        ))
    }

    /// Takes in what the code host said, and reads the branches' commits from
    /// the shared copy next.
    pub(crate) fn handover_pulled(&mut self, pulled: HandoverPulled) -> Outcome {
        let HandoverPulled {
            issue,
            from,
            since_ms,
            asked,
        } = pulled;
        let (asked, copies) = match (asked, self.shared_copies()) {
            (Ok(asked), Ok(copies)) => (asked, copies),
            (Err(why), _) | (_, Err(why)) => {
                self.handing.remove(&from);
                return unread(&issue, &from, why);
            }
        };
        let (lost_issue, lost_from) = (issue.clone(), from.clone());
        Outcome::later(Work::blocking_or(
            move || {
                let repos = asked
                    .into_iter()
                    .map(|a| {
                        let pushed = read::pushed_since(
                            &copies,
                            &a.pull,
                            a.ask.then.as_deref(),
                            MOST_COMMITS,
                        )?;
                        Ok(repo_handover(&a, since_ms, pushed))
                    })
                    .collect::<Result<Vec<_>, String>>();
                HandoverDone { issue, from, repos }
            },
            move |why| HandoverDone {
                issue: lost_issue,
                from: lost_from,
                repos: Err(why),
            },
        ))
    }

    /// Reports what a replaced author's pull requests got.
    pub(crate) fn handover_done(&mut self, done: HandoverDone) -> Outcome {
        let HandoverDone { issue, from, repos } = done;
        self.handing.remove(&from);
        match repos {
            Ok(repos) => Outcome::Done {
                events: vec![Event::HandoverRead {
                    issue,
                    from,
                    repos,
                    unread: None,
                }],
                effects: Vec::new(),
            },
            Err(why) => unread(&issue, &from, why),
        }
    }
}

/// What one pull request got: its commits and the comments posted since.
fn repo_handover(a: &Asked, since_ms: u64, pushed: read::Pushed) -> RepoHandover {
    let mut posted: Vec<&PullComment> = a.comments.iter().filter(|c| c.at_ms >= since_ms).collect();
    posted.sort_by_key(|c| c.at_ms);
    let comments_more = posted.len().saturating_sub(MOST_COMMENTS) as u64;
    RepoHandover {
        project: a.ask.project.clone(),
        number: a.ask.number.clone(),
        then: a.ask.then.clone(),
        now: pushed.now,
        commits: pushed.commits,
        commits_more: pushed.more,
        rewritten: pushed.rewritten,
        comments: posted
            .into_iter()
            .take(MOST_COMMENTS)
            .map(|c| HandoverComment {
                by: c.by.clone(),
                text: cut(&c.text, COMMENT_CHARS),
            })
            .collect(),
        comments_more,
    }
}
