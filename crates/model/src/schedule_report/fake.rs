//! A conversation in memory, which the parts' fake services answer from, and a run driven
//! from its request to its end with no runner.

use super::{Comment, Fault, Recent, has_line};

/// The comments a part's fake service keeps by id, and the calls made on them.
#[derive(Clone, Debug, Default)]
pub struct FakeThreads {
    /// Each comment, with the project and key it is on.
    pub kept: Vec<(String, String, Comment)>,
    /// Each call in order: `create`, `find`, `edit` or `recent`.
    pub calls: Vec<&'static str>,
    /// How many of the next writes are done and then answered with an error.
    pub lose: usize,
    /// What every write answers while set, doing nothing.
    pub refuse: Option<Fault>,
    /// The recent issues its look gives.
    pub recent: Recent,
}

impl FakeThreads {
    /// How many times `call` was made.
    pub fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|c| **c == call).count()
    }

    fn wrote<T>(&mut self, done: T) -> Result<T, Fault> {
        if self.lose > 0 {
            self.lose -= 1;
            return Err(Fault::Unsure("the answer was lost".into()));
        }
        Ok(done)
    }

    pub fn create(&mut self, project: &str, key: &str, text: &str) -> Result<String, Fault> {
        self.calls.push("create");
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        let id = format!("c{}", self.kept.len() + 1);
        self.kept.push((
            project.into(),
            key.into(),
            Comment {
                id: id.clone(),
                text: text.into(),
            },
        ));
        self.wrote(id)
    }

    pub fn find(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Vec<Comment> {
        self.calls.push("find");
        self.kept
            .iter()
            .filter(|(p, k, c)| {
                p == project
                    && k == key
                    && id.map_or_else(|| has_line(&c.text, marker), |id| c.id == id)
            })
            .map(|(_, _, c)| c.clone())
            .collect()
    }

    pub fn edit(&mut self, project: &str, key: &str, id: &str, text: &str) -> Result<(), Fault> {
        self.calls.push("edit");
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        let comment = self
            .kept
            .iter_mut()
            .find(|(p, k, c)| p == project && k == key && c.id == id)
            .ok_or_else(|| Fault::Missing(format!("comment {id}")))?;
        comment.2.text = text.into();
        self.wrote(())
    }
}
