//! The instruction files a step or agent's runtime loads, from the config folder and from the
//! work folder at the base commit, by path, SHA-256 and size. No file text is in an event or a
//! log: texts reach the store by hash through [`crate::Effect::KeepTexts`], which prints keys only.

pub use temet_work_world::corpus::unkept;

pub use temet_work_model::corpus::{
    Ask, Corpus, CorpusFile, Dir, Half, Rule, Side, Spec, Subject, Texts, hash_of, matches,
};
