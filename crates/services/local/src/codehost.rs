//! The local folder as a code host: it reads `pulls.json`, clones from `repo.git` and
//! refuses every merge.

use ::codehost::{
    BlockingCodeHost, CheckRun, Checks, CodeHostError, Pull, PullOfCommit, PullState,
};

use crate::{Folder, ID, Missing, PullRecord, REFUSED};

/// The code host on a [`Folder`].
#[derive(Clone, Debug)]
pub struct Local {
    folder: Folder,
}

impl Local {
    /// The code host on `folder`.
    pub fn new(folder: Folder) -> Self {
        Self { folder }
    }

    fn find(&self, repo: &str, number: &str) -> Result<PullRecord, CodeHostError> {
        let pulls = self.folder.pulls(repo).map_err(|m| match m {
            Missing::Project => CodeHostError::NotFound(format!("no local repository {repo}")),
            Missing::File(why) => CodeHostError::Other(why),
        })?;
        pulls
            .into_iter()
            .find(|p| p.number == number)
            .ok_or_else(|| CodeHostError::NotFound(format!("{repo} has no pull request {number}")))
    }
}

impl Default for Local {
    fn default() -> Self {
        Self::new(Folder::from_env())
    }
}

impl BlockingCodeHost for Local {
    fn id(&self) -> &'static str {
        ID
    }

    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError> {
        let p = self.find(repo, number)?;
        Ok(Pull {
            title: None,
            base: None,
            number: p.number,
            state: if p.merged {
                PullState::Merged
            } else {
                PullState::Open
            },
            checks: ci.then_some(Checks::None),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: p.branch,
            head: p.head,
            runs: None,
        })
    }

    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        _how: &str,
        _head: Option<&str>,
    ) -> Result<(), CodeHostError> {
        self.folder.refuse("merge", repo, number);
        Err(CodeHostError::Denied(REFUSED.into()))
    }

    fn post_comment(
        &mut self,
        repo: &str,
        number: &str,
        _text: &str,
    ) -> Result<String, CodeHostError> {
        self.folder.refuse("post_comment", repo, number);
        Err(CodeHostError::Other(::codehost::NO_COMMENTS.into()))
    }

    fn edit_comment(
        &mut self,
        repo: &str,
        number: &str,
        _id: &str,
        _text: &str,
    ) -> Result<(), CodeHostError> {
        self.folder.refuse("edit_comment", repo, number);
        Err(CodeHostError::Other(::codehost::NO_COMMENTS.into()))
    }

    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        if self.find(repo, number)?.merged {
            Ok(Checks::None)
        } else {
            Err(CodeHostError::Other(format!(
                "pull request {number} of {repo} has not merged"
            )))
        }
    }

    fn pull_of_commit(
        &mut self,
        repo: &str,
        _commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError> {
        self.folder
            .project(repo)
            .map(|_| None)
            .ok_or_else(|| CodeHostError::NotFound(format!("no local repository {repo}")))
    }

    fn address(&self, repo: &str) -> Option<String> {
        Some(crate::address(repo))
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        self.folder
            .project(repo)
            .map(|dir| dir.join("repo.git").to_string_lossy().into_owned())
    }

    fn pull_ref(&self, number: &str) -> String {
        format!("refs/pull/{number}/head")
    }

    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        self.find(repo, number).map(|_| Vec::new())
    }
}
