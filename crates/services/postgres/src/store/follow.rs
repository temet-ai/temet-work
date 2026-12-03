//! Following the kept events: a `LISTEN` on the store's channel, and a read
//! after the cursor whenever a notification names one of the kinds followed.
//!
//! A notification can come before its events can be read: a reader takes only
//! the events of transactions older than the oldest one still running anywhere
//! on the server. So each notification is owed until a read was made below its
//! transaction, and while one is owed the follower reads again after 50 ms,
//! doubling to 1 s. A notification sent while the connection was down is lost,
//! so after each connection the follower reads from its cursor first. sqlx's
//! `PgListener::recv` reconnects without saying so; `try_recv` gives `None`
//! after a lost connection, so the follower uses it.

use std::time::Duration;

use ::store::contract::{Cursor, Follower, Page};
use ::store::{Call, StoreError};
use sqlx::postgres::PgListener;
use tokio::task::JoinHandle;

use super::{CHANNEL, PgStore};

/// How many events a follower reads at once.
const PAGE: usize = 1_000;

/// The follower's state between calls.
struct State {
    store: PgStore,
    listener: Option<PgListener>,
    cursor: Cursor,
    kinds: Vec<String>,
    /// Whether the next read is owed whatever the notifications say: at the
    /// start, and after the connection was lost.
    fresh: bool,
    /// The transactions notified of and not yet read below.
    owed: Vec<u64>,
    wait: Duration,
}

/// A follower of the PostgreSQL store. Between calls it holds its state; during
/// one, the state is in a task on the store's runtime, and the follower holds
/// that task. A call whose future is dropped leaves the task running, and the
/// next call gives that task's answer, so no page read is lost.
pub(crate) struct PgFollower {
    idle: Option<State>,
    running: Option<JoinHandle<(State, Result<Page, StoreError>)>>,
}

impl PgFollower {
    pub fn new(store: PgStore, cursor: Cursor, kinds: Vec<String>) -> Self {
        Self {
            idle: Some(State {
                store,
                listener: None,
                cursor,
                kinds,
                fresh: true,
                owed: Vec::new(),
                wait: Duration::from_millis(50),
            }),
            running: None,
        }
    }
}

/// The kinds a notification's payload names, and its transaction.
fn notified(payload: &str) -> Option<(u64, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    let xid = v.get("xid")?.as_str()?.parse().ok()?;
    let kinds = v
        .get("kinds")?
        .as_array()?
        .iter()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();
    Some((xid, kinds))
}

impl State {
    async fn next(&mut self) -> Result<Page, StoreError> {
        let lost = |e: sqlx::Error| StoreError(format!("the database: following events: {e}"));
        loop {
            if self.listener.is_none() {
                let mut l = PgListener::connect_with(&self.store.0.pools.listen)
                    .await
                    .map_err(lost)?;
                l.listen(CHANNEL).await.map_err(lost)?;
                self.listener = Some(l);
                self.fresh = true;
            }
            if self.fresh || !self.owed.is_empty() {
                let (page, below) = self.store.page(self.cursor, &self.kinds, PAGE).await?;
                self.fresh = false;
                self.owed.retain(|x| *x >= below);
                // An event this build cannot read stops the follower in front
                // of it: the page says so, and the cursor stays before it.
                if !page.events.is_empty() || page.unread.is_some() {
                    self.cursor = page.next;
                    self.wait = Duration::from_millis(50);
                    if page.more {
                        // The rest is read at once on the next call.
                        self.fresh = true;
                    }
                    return Ok(page);
                }
                if !self.owed.is_empty() {
                    tokio::time::sleep(self.wait).await;
                    self.wait = (self.wait * 2).min(Duration::from_secs(1));
                    continue;
                }
            }
            let listener = self.listener.as_mut().expect("connected above");
            match listener.try_recv().await.map_err(lost)? {
                Some(n) => {
                    if let Some((xid, kinds)) = notified(n.payload())
                        && (self.kinds.is_empty() || kinds.iter().any(|k| self.kinds.contains(k)))
                    {
                        self.owed.push(xid);
                    }
                }
                // The connection was lost; sqlx connects again on the next
                // call, and whatever was sent meanwhile is read from the cursor.
                None => self.fresh = true,
            }
        }
    }
}

impl Drop for PgFollower {
    /// sqlx hands the listener's connection back to its pool from a task it
    /// spawns, so the state is dropped inside the store's runtime: the caller
    /// may be on any thread.
    fn drop(&mut self) {
        if let Some(state) = self.idle.take() {
            let runtime = state.store.0.runtime.clone();
            let _inside = runtime.enter();
            drop(state);
        }
        // A task still running is left to finish; it drops the state on the
        // runtime itself.
    }
}

impl Follower for PgFollower {
    fn next(&mut self) -> Call<'_, Result<Page, StoreError>> {
        if self.running.is_none() {
            let Some(mut state) = self.idle.take() else {
                return Box::pin(async {
                    Err(StoreError(
                        "the database: following events: an earlier call failed and ended the follower"
                            .into(),
                    ))
                });
            };
            let runtime = state.store.0.runtime.clone();
            self.running = Some(runtime.spawn(async move {
                let out = state.next().await;
                (state, out)
            }));
        }
        Box::pin(async move {
            let task = self.running.as_mut().expect("a task was started above");
            let done = task.await;
            self.running = None;
            match done {
                Ok((state, out)) => {
                    self.idle = Some(state);
                    out
                }
                Err(e) => Err(StoreError(format!(
                    "the database: following events: the call ended: {e}"
                ))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_names_its_transaction_and_kinds() {
        assert_eq!(
            notified(r#"{"stream":"issue:ankh#12","xid":"812","position":4,"kinds":["Told"]}"#),
            Some((812, vec!["Told".to_string()]))
        );
        assert_eq!(notified("not json"), None);
    }
}
