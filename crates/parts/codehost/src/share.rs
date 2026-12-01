//! Asks for the same fact at the same moment share one call to the code host.
//!
//! An ask made while a call for the same key runs waits for that call's answer
//! instead of making its own. An ask made after the call ended makes a new one:
//! nothing is kept here, so an answer is never older than the ask.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

use temet_work_core::work::{block_on, caught};

/// The calls in flight, by what they ask for.
pub struct Shared<K, T> {
    flying: Mutex<BTreeMap<K, Arc<Flight<T>>>>,
}

/// One call in flight, and the asks that wait for its answer.
struct Flight<T> {
    answer: Mutex<Option<Result<T, String>>>,
    /// The asks waiting for the answer, woken when it lands.
    waiting: Mutex<Vec<Waker>>,
    /// How many asks wait for it, besides the one making the call.
    joined: Mutex<usize>,
}

impl<K, T> Default for Shared<K, T> {
    fn default() -> Self {
        Self {
            flying: Mutex::new(BTreeMap::new()),
        }
    }
}

fn lock<V>(m: &Mutex<V>) -> std::sync::MutexGuard<'_, V> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lands a flight with `answer`: gone from the map first, so an ask from now
/// on makes a new call, then the answer for every ask that waits.
fn land<K: Ord, T>(
    flying: &Mutex<BTreeMap<K, Arc<Flight<T>>>>,
    key: &K,
    flight: &Flight<T>,
    answer: Result<T, String>,
) {
    lock(flying).remove(key);
    *lock(&flight.answer) = Some(answer);
    for waker in lock(&flight.waiting).drain(..) {
        waker.wake();
    }
}

/// Lands its flight with an error if the ask making the call is dropped
/// before the call ends, so no ask waits for ever.
struct Landing<'a, K: Ord, T> {
    flying: &'a Mutex<BTreeMap<K, Arc<Flight<T>>>>,
    key: K,
    flight: Arc<Flight<T>>,
    landed: bool,
}

impl<K: Ord, T> Drop for Landing<'_, K, T> {
    fn drop(&mut self) {
        if !self.landed {
            land(
                self.flying,
                &self.key,
                &self.flight,
                Err("the code host call was dropped".into()),
            );
        }
    }
}

impl<K: Ord + Clone, T: Clone> Shared<K, T> {
    /// What `call` answers for `key`: made by this ask, or, while another ask
    /// for `key` is making it, that ask's answer. Waiting holds no thread. A
    /// call that panics answers every ask with an error.
    pub async fn ask<F>(&self, key: K, call: impl FnOnce() -> F) -> Result<T, String>
    where
        F: Future<Output = Result<T, String>>,
    {
        let (flight, mine) = {
            let mut flying = lock(&self.flying);
            match flying.get(&key) {
                Some(flight) => {
                    *lock(&flight.joined) += 1;
                    (Arc::clone(flight), false)
                }
                None => {
                    let flight = Arc::new(Flight {
                        answer: Mutex::new(None),
                        waiting: Mutex::new(Vec::new()),
                        joined: Mutex::new(0),
                    });
                    flying.insert(key.clone(), Arc::clone(&flight));
                    (flight, true)
                }
            }
        };
        if !mine {
            return std::future::poll_fn(|cx| {
                // Under the answer's lock, so a landing after this look wakes it.
                let answer = lock(&flight.answer);
                match answer.as_ref() {
                    Some(answer) => Poll::Ready(answer.clone()),
                    None => {
                        lock(&flight.waiting).push(cx.waker().clone());
                        Poll::Pending
                    }
                }
            })
            .await;
        }
        let mut landing = Landing {
            flying: &self.flying,
            key,
            flight,
            landed: false,
        };
        let answer = caught(call())
            .await
            .unwrap_or_else(|_| Err("the code host call panicked".into()));
        landing.landed = true;
        land(
            landing.flying,
            &landing.key,
            &landing.flight,
            answer.clone(),
        );
        answer
    }

    /// [`Shared::ask`] for a call that blocks, waiting on this thread.
    pub fn ask_here(&self, key: K, call: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        block_on(self.ask(key, || async move { call() }))
    }

    /// How many asks wait for a call another ask is making, over every key.
    pub fn waiting(&self) -> usize {
        lock(&self.flying)
            .values()
            .map(|flight| *lock(&flight.joined))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// Waits, up to a second, until `n` asks wait on `shared`.
    fn until_waiting(shared: &Shared<&str, String>, n: usize) {
        let start = Instant::now();
        while shared.waiting() < n {
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "{n} asks never joined the call"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn asks_for_the_same_key_at_once_share_one_call() {
        let shared = Arc::new(Shared::<&str, String>::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let (release, released) = mpsc::channel::<()>();
        let first = {
            let (shared, calls) = (Arc::clone(&shared), Arc::clone(&calls));
            std::thread::spawn(move || {
                shared.ask_here("57", || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    released.recv().map_err(|e| e.to_string())?;
                    Ok("rust: failed".to_string())
                })
            })
        };
        // The first call is in flight once it is counted.
        while calls.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        let second = {
            let (shared, calls) = (Arc::clone(&shared), Arc::clone(&calls));
            std::thread::spawn(move || {
                shared.ask_here("57", || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok("a second call".to_string())
                })
            })
        };
        until_waiting(&shared, 1);
        release.send(()).expect("release");
        assert_eq!(first.join().expect("first"), Ok("rust: failed".to_string()));
        assert_eq!(
            second.join().expect("second"),
            Ok("rust: failed".to_string())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(shared.waiting(), 0);
    }

    #[test]
    fn an_ask_after_the_call_ended_and_one_for_another_key_make_their_own() {
        let shared = Shared::<&str, String>::default();
        let calls = AtomicUsize::new(0);
        let call = |text: &str| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(text.to_string())
        };
        assert_eq!(shared.ask_here("57", || call("one")), Ok("one".into()));
        assert_eq!(shared.ask_here("57", || call("two")), Ok("two".into()));
        assert_eq!(shared.ask_here("58", || call("three")), Ok("three".into()));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_call_that_panics_answers_every_ask_with_an_error_and_the_next_ask_calls_again() {
        let shared = Arc::new(Shared::<&str, String>::default());
        let (release, released) = mpsc::channel::<()>();
        let (started, start) = mpsc::channel::<()>();
        let first = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                shared.ask_here("57", || {
                    started.send(()).expect("started");
                    let _ = released.recv();
                    panic!("the clacks tower fell")
                })
            })
        };
        start.recv().expect("in flight");
        let second = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || shared.ask_here("57", || Ok("not asked".to_string())))
        };
        until_waiting(&shared, 1);
        release.send(()).expect("release");
        let failed = Err("the code host call panicked".to_string());
        assert_eq!(first.join().expect("first"), failed);
        assert_eq!(second.join().expect("second"), failed);
        assert_eq!(
            shared.ask_here("57", || Ok("again".into())),
            Ok("again".into())
        );
    }
}
