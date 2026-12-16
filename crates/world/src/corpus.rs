//! The instruction files a step or agent's runtime loads, from the config folder and from the
//! work folder at the base commit, by path, SHA-256 and size. No file text is in an event or a
//! log: texts reach the store by hash through [`crate::Effect::KeepTexts`], which prints keys only.

pub use temet_work_model::corpus::{
    Ask, Corpus, CorpusFile, Dir, Half, Rule, Side, Spec, Subject, Texts, hash_of, matches,
};

#[cfg(test)]
#[cfg(test)]
use crate::ids::IssueId;
use crate::ids::ProjectId;
use crate::world::World;

/// The files of `files` whose text is to be kept and whose key has no mark
/// under `project` in `world`: what a read sends. Applying the manifest event
/// marks them, so a second read of the same file sends none.
pub fn unkept<'a>(
    world: &World,
    project: &ProjectId,
    files: &'a [CorpusFile],
) -> Vec<&'a CorpusFile> {
    let mut seen = std::collections::BTreeSet::new();
    files
        .iter()
        .filter(|f| f.kept && world.text_mark(project, &f.key()).is_none())
        .filter(|f| seen.insert(f.sha256.as_str()))
        .collect()
}

#[cfg(test)]
#[path = "corpus_tests.rs"]
mod tests;
