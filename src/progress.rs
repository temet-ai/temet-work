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
    lost: Arc<std::sync::atomic::AtomicBool>,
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
        if let Some(relay) = &self.relay
            && relay.send.try_send(progress.clone()).is_err()
        {
            relay.lost.store(true, std::sync::atomic::Ordering::Release);
            self.invalidate();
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
        use std::sync::atomic::{AtomicBool, Ordering};
        let (send, mut read) = tokio::sync::mpsc::channel(CAPACITY);
        let lost = Arc::new(AtomicBool::new(false));
        self.relay = Some(Relay {
            send,
            lost: lost.clone(),
        });
        let local = self.local.clone();
        tokio::spawn(async move {
            let mut failed = false;
            let mut had_problem = false;
            while let Some(first) = read.recv().await {
                let mut notices = vec![first];
                while notices.len() < CAPACITY {
                    let Ok(next) = read.try_recv() else {
                        break;
                    };
                    notices.push(next);
                }
                let overflow = lost.swap(false, Ordering::AcqRel);
                let sent = if overflow || failed {
                    match store.notify_progress(Vec::new()).await {
                        Ok(()) => store.notify_progress(notices).await,
                        Err(error) => Err(error),
                    }
                } else {
                    store.notify_progress(notices).await
                };
                let error = sent.err();
                if error.is_some() {
                    let _ = local.send(None);
                }
                failed = error.is_some();
                let why = error
                    .map(|error| error.to_string())
                    .or_else(|| overflow.then(|| "the command progress relay fell behind".into()));
                if why.is_some() || had_problem {
                    had_problem = why.is_some();
                    if inbox
                        .send(crate::daemon::Input::Problem {
                            key: "store-progress",
                            why,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        });
    }
}
