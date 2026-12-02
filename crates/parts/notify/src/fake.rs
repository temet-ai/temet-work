//! A poster that posts nowhere: it reads the address as a service does and
//! keeps what each address was sent, and fails the posts a test asks it to.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::{Call, Env, PostError, Poster, address};

/// A [`Poster`] for tests. It reads each reference with [`address`] through
/// its own environment, so a test sets variables without touching the
/// process's.
pub struct FakePoster {
    env: Env,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Every post that arrived, in order: the address and the text.
    taken: Vec<(String, String)>,
    /// Every attempt, in order, whether or not it arrived.
    attempts: Vec<(String, String)>,
    /// How many of the next posts to each address fail; `usize::MAX` for all.
    failing: BTreeMap<String, usize>,
}

impl FakePoster {
    /// A poster whose variables are `env`'s.
    pub fn new(env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            env: Arc::new(env),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fails the next `times` posts to `address`, as an answer of 500 would.
    pub fn fail(&self, address: &str, times: usize) {
        self.state().failing.insert(address.to_string(), times);
    }

    /// Fails every post to `address`, as one that refuses connections would.
    pub fn refuse(&self, address: &str) {
        self.fail(address, usize::MAX);
    }

    /// The posts that arrived, in order, each with its address.
    pub fn taken(&self) -> Vec<(String, String)> {
        self.state().taken.clone()
    }

    /// Every post made, in order, each with its address.
    pub fn attempts(&self) -> Vec<(String, String)> {
        self.state().attempts.clone()
    }
}

impl Poster for FakePoster {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn post<'a>(&'a self, reference: &'a str, text: &'a str) -> Call<'a, Result<(), PostError>> {
        Box::pin(async move {
            let to = address(reference, &*self.env)?;
            let mut state = self.state();
            state.attempts.push((to.clone(), text.to_string()));
            if let Some(left) = state.failing.get_mut(&to)
                && *left > 0
            {
                if *left != usize::MAX {
                    *left -= 1;
                }
                return Err(PostError::Failed("status 500".into()));
            }
            state.taken.push((to, text.to_string()));
            Ok(())
        })
    }
}
