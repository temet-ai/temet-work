//! Ordered command progress for local followers and peers on the same store.

use std::sync::Arc;

use temet_work_core::{Reply, follow::CommandProgress};
use tokio::sync::broadcast;

pub(crate) const CAPACITY: usize = 1024;

#[derive(Clone)]
pub(crate) struct Feed {
    local: broadcast::Sender<Option<Arc<str>>>,
    #[cfg(feature = "store")]
    relay: Option<Relay>,
}

#[cfg(feature = "store")]
#[derive(Clone)]
struct Relay {
    send: tokio::sync::mpsc::Sender<CommandProgress>,
    lost: Arc<tokio::sync::Notify>,
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            local: broadcast::Sender::new(CAPACITY),
            #[cfg(feature = "store")]
            relay: None,
        }
    }
}

impl Feed {
    pub(crate) fn listen(&self) -> broadcast::Receiver<Option<Arc<str>>> {
        self.local.subscribe()
    }

    pub(crate) fn local(&self, progress: CommandProgress) {
        if self.local.receiver_count() > 0
            && let Ok(line) = serde_json::to_string(&Reply::Progress { progress })
        {
            let _ = self.local.send(Some(line.into()));
        }
    }

    pub(crate) fn invalidate(&self) {
        let _ = self.local.send(None);
    }

    pub(crate) fn publish(&self, progress: CommandProgress) {
        #[cfg(feature = "store")]
        if let Some(relay) = &self.relay {
            self.local(progress.clone());
            if relay.send.try_send(progress).is_err() {
                self.invalidate();
                relay.lost.notify_one();
            }
            return;
        }
        self.local(progress);
    }

    pub(crate) fn finish(&self, id: Option<String>, reply: &Reply) {
        if let Some(progress) = id.and_then(|id| CommandProgress::finished(id, reply)) {
            self.publish(progress);
        }
    }

    pub(crate) fn discard(&self, id: Option<String>) {
        if let Some(id) = id {
            self.publish(CommandProgress::discarded(id));
        }
    }

    #[cfg(feature = "store")]
    pub(crate) fn share(
        &mut self,
        store: Arc<dyn store::Store>,
        inbox: tokio::sync::mpsc::Sender<crate::daemon::Input>,
    ) {
        let (send, mut read) = tokio::sync::mpsc::channel(CAPACITY);
        let lost = Arc::new(tokio::sync::Notify::new());
        self.relay = Some(Relay {
            send,
            lost: lost.clone(),
        });
        let local = self.local.clone();
        tokio::spawn(async move {
            let mut retry = crate::retry::Retry::default();
            loop {
                let first = tokio::select! {
                    biased;
                    _ = inbox.closed() => return,
                    _ = lost.notified() => None,
                    next = read.recv() => match next {
                        Some(progress) => Some(progress),
                        None => return,
                    }
                };
                let mut notices = Vec::new();
                if let Some(first) = first {
                    notices.push(first);
                }
                while !notices.is_empty() && notices.len() < CAPACITY {
                    let Ok(next) = read.try_recv() else {
                        break;
                    };
                    notices.push(next);
                }
                let Err(mut error) = store.notify_progress(notices).await else {
                    continue;
                };
                let _ = local.send(None);
                loop {
                    let now = crate::daemon::now_ms();
                    let why = retry.failed(now, 100, 5_000, &error.to_string());
                    if inbox
                        .send(crate::daemon::Input::Problem {
                            key: "store-progress",
                            why: Some(why),
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                    tokio::select! {
                        _ = inbox.closed() => return,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(retry.next_ms - now)) => {}
                    }
                    match store.notify_progress(Vec::new()).await {
                        Ok(()) => break,
                        Err(why) => error = why,
                    }
                }
                retry.succeeded(crate::daemon::now_ms(), 0);
                if inbox
                    .send(crate::daemon::Input::Problem {
                        key: "store-progress",
                        why: None,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
    }
}
