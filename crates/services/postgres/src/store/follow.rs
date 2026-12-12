//! Following the kept events: a `LISTEN` on the store's channel, and a read after
//! the cursor whenever a notification names a followed kind, read again until the
//! notification's transaction is visible, and from the cursor after each connection.

use std::time::Duration;

use ::store::contract::{Cursor, Follower, Page, Update};
use ::store::{Call, StoreError};
use serde_json::Value;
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

/// A follower of the PostgreSQL store. During a call its state is in a task on the
/// store's runtime, so a call whose future is dropped leaves the task running and
/// the next call gives that task's answer.
pub(crate) struct PgFollower {
    idle: Option<State>,
    running: Option<JoinHandle<(State, Result<Update, StoreError>)>>,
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
fn notified(v: &Value) -> Option<(u64, Vec<String>)> {
    let xid = v.get("xid")?.as_str()?.parse().ok()?;
    let kinds = v
        .get("kinds")?
        .as_array()?
        .iter()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();
    Some((xid, kinds))
}

fn progress(value: &mut Value) -> Option<Update> {
    let origin = value.get("origin")?.as_str()?.to_owned();
    let transitions = serde_json::from_value(value.get_mut("progress")?.take()).ok()?;
    Some(Update::Progress {
        origin,
        transitions,
    })
}

impl State {
    async fn next(&mut self) -> Result<Update, StoreError> {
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
                if !page.events.is_empty() || page.unread.is_some() {
                    self.cursor = page.next;
                    self.wait = Duration::from_millis(50);
                    if page.more {
                        self.fresh = true;
                    }
                    return Ok(Update::Events(page));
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
                    let Ok(mut payload) = serde_json::from_str(n.payload()) else {
                        continue;
                    };
                    if let Some(progress) = progress(&mut payload) {
                        return Ok(progress);
                    }
                    if let Some((xid, kinds)) = notified(&payload)
                        && (self.kinds.is_empty() || kinds.iter().any(|k| self.kinds.contains(k)))
                    {
                        self.owed.push(xid);
                    }
                }
                None => {
                    return Err(StoreError(
                        "the database: the store listener disconnected".into(),
                    ));
                }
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
    }
}

impl Follower for PgFollower {
    fn next(&mut self) -> Call<'_, Result<Page, StoreError>> {
        Box::pin(async {
            loop {
                if let Update::Events(page) = self.next_update().await? {
                    return Ok(page);
                }
            }
        })
    }

    fn next_update(&mut self) -> Call<'_, Result<Update, StoreError>> {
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
            notified(
                &serde_json::json!({"stream":"issue:ankh#12","xid":"812","position":4,"kinds":["Told"]})
            ),
            Some((812, vec!["Told".to_string()]))
        );
        let mut payload = serde_json::json!({
            "origin":"vimes","progress":[{"id":"vimes-1","state":"pending"}]
        });
        assert_eq!(notified(&payload), None);
        assert!(
            matches!(progress(&mut payload), Some(Update::Progress { origin, transitions })
                if origin == "vimes" && transitions == [::store::core::follow::CommandProgress::pending("vimes-1".into())]
            )
        );
        assert_eq!(notified(&Value::Null), None);
    }
}
