//! Conditional deletion of verified source branches. One batch per repository.
use super::{Arc, BTreeMap, CodeHostError, CodeHosts, Mutex, Pull, PullState, World};
pub use temet_work_core::tidy::{Action, Checked, Source};
use temet_work_core::tidy::{Checks, Request, full_oid};

#[derive(Clone, Default)]
pub enum Lease {
    #[default]
    Git,
    Fixture(Arc<Mutex<Ref>>),
}

#[derive(Default)]
pub struct Ref {
    pub tip: Option<String>,
    pub attempts: usize,
}

impl Lease {
    pub fn remove(&self, url: &str, target: &Delete) -> Result<(), CodeHostError> {
        let refused = || CodeHostError::Other("source comparison failed".into());
        let disposable = std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty())
            && url.starts_with('/');
        if !target.valid()
            || target.dry_run
            || target.retired
            || !(url.starts_with("https://") || disposable)
        {
            return Err(refused());
        }
        match self {
            Self::Git => {
                super::copy::delete_head(url, &target.branch, &target.head).map_err(|_| refused())
            }
            Self::Fixture(state) => {
                let mut state = state.lock().map_err(|_| refused())?;
                state.attempts += 1;
                if state.tip.as_ref() != Some(&target.head) {
                    return Err(refused());
                }
                state.tip = None;
                Ok(())
            }
        }
    }
}

pub fn valid_repo(repo: &str) -> bool {
    repo.contains('/')
        && repo.split('/').all(|s| {
            !matches!(s, "" | "." | "..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

#[derive(Clone, Debug)]
pub struct Delete {
    pub number: String,
    pub branch: String,
    pub head: String,
    pub dry_run: bool,
    pub retired: bool,
}

impl Delete {
    pub fn valid(&self) -> bool {
        !self.number.is_empty()
            && self.number.bytes().all(|c| c.is_ascii_digit())
            && full_oid(&self.head)
            && !self.branch.is_empty()
            && !self.branch.starts_with(['-', '/'])
            && !self.branch.ends_with(['/', '.'])
            && !self.branch.contains("..")
            && !self.branch.contains("@{")
            && !self.branch.contains("//")
            && self
                .branch
                .split('/')
                .all(|s| !s.starts_with('.') && !s.ends_with(".lock"))
            && !self
                .branch
                .chars()
                .any(|c| c.is_control() || " ~^:?*[\\".contains(c))
    }
}

pub fn keep(why: &str) -> Checked {
    Checked {
        action: Action::Keep(why.into()),
        local_safe: false,
    }
}

pub fn failed() -> Checked {
    Checked {
        action: Action::Failed(
            "verify repository identity, access and source head before retrying".into(),
        ),
        local_safe: false,
    }
}

pub fn verified(
    target: &Delete,
    auto: bool,
    current: Option<&str>,
    remove: impl FnOnce() -> Result<(), CodeHostError>,
) -> Checked {
    let action = match current {
        None => Action::Absent,
        Some(head) if head != target.head || target.retired => {
            return keep("source moved or was reused");
        }
        Some(_) if auto => Action::Automatic,
        Some(_) if target.dry_run => Action::Remove,
        Some(_) => match remove() {
            Ok(()) => Action::Remove,
            Err(_) => return failed(),
        },
    };
    Checked {
        action,
        local_safe: true,
    }
}

impl CodeHosts {
    pub(super) fn check_sources(&self, world: &World, request: &Request) -> Checks {
        let mut grouped = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
        let mut answers = BTreeMap::new();
        for (source, retired) in request.sources() {
            let target = Delete {
                number: source.number.clone(),
                branch: source.branch.clone(),
                head: source.head.clone(),
                dry_run: request.dry_run,
                retired,
            };
            let Ok((host, id, name)) = self.host_for(world, &source.project) else {
                answers.insert(source, keep("no code host configured"));
                continue;
            };
            if source.host != id || source.repo != name || !target.valid() {
                answers.insert(source, keep("unverified source"));
                continue;
            }
            grouped
                .entry((id, name))
                .or_default()
                .entry(source.branch.clone())
                .or_default()
                .push((source, target, host));
        }
        Box::pin(async move {
            for ((_, repo), branches) in grouped {
                let mut selected = Vec::new();
                let mut targets = Vec::new();
                let mut service = None;
                for same in branches.into_values() {
                    let mut all = same.into_iter();
                    let Some((first, target, host)) = all.next() else {
                        continue;
                    };
                    let mut aliases = vec![first];
                    let mut conflict = false;
                    for (alias, other, _) in all {
                        conflict |= target.number != other.number
                            || target.head != other.head
                            || other.retired != target.retired;
                        aliases.push(alias);
                    }
                    if conflict {
                        for alias in aliases {
                            answers.insert(alias, keep("conflicting source evidence"));
                        }
                    } else {
                        selected.push(aliases);
                        targets.push(target);
                        service = Some(host);
                    }
                }
                if let Some(host) = service {
                    let checked = match host.delete_branch(&repo, &targets).await {
                        Ok(items) if items.len() == targets.len() => items,
                        Err(e) if super::is_not_offered(&e) => {
                            vec![keep("code host does not offer branch deletion"); targets.len()]
                        }
                        _ => vec![failed(); targets.len()],
                    };
                    for (aliases, check) in selected.into_iter().zip(checked) {
                        for source in aliases {
                            answers.insert(source, check.clone());
                        }
                    }
                }
            }
            answers
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Fake {
    pub automatic: bool,
    pub refs: BTreeMap<String, String>,
    pub removed: Arc<Mutex<Vec<String>>>,
    pub batches: Arc<Mutex<usize>>,
}

impl Fake {
    pub(super) fn delete(
        &mut self,
        repo: &str,
        targets: &[Delete],
        pulls: &[(String, Pull)],
    ) -> Vec<Checked> {
        *self.batches.lock().unwrap() += 1;
        targets
            .iter()
            .map(|t| {
                let matches = |p: &&(String, Pull)| p.0 == repo && p.1.branch == t.branch;
                if !t.valid()
                    || !pulls.iter().filter(matches).any(|(_, p)| {
                        p.number == t.number
                            && !p.from_fork
                            && p.state == PullState::Merged
                            && p.head == t.head
                    })
                    || pulls
                        .iter()
                        .filter(matches)
                        .any(|(_, p)| p.state == PullState::Open)
                {
                    return keep("unverified or in use");
                }
                let current = self.refs.get(&t.branch).cloned();
                verified(t, self.automatic, current.as_deref(), || {
                    self.refs.remove(&t.branch);
                    self.removed.lock().unwrap().push(t.branch.clone());
                    Ok(())
                })
            })
            .collect()
    }
}
