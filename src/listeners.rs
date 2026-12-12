//! Per-connection interest and ordered delivery of committed list rows.

use crate::daemon::Input;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use temet_work_core::ids::ProjectId;
use temet_work_core::list::Frame;
use tokio::sync::mpsc;

type Listeners = BTreeMap<ProjectId, Vec<Weak<Interest>>>;
pub(crate) type Disconnect = Arc<dyn Fn() + Send + Sync>;
type Update = (Weak<Interest>, Frame);

#[derive(Clone, Default)]
pub(crate) struct Hub(Arc<Mutex<Listeners>>);

pub(crate) struct Interest {
    send: mpsc::Sender<Update>,
    lagged: Arc<AtomicBool>,
    disconnect: Disconnect,
    wake: mpsc::WeakSender<Input>,
}

impl Drop for Interest {
    fn drop(&mut self) {
        if let Some(tx) = self.wake.upgrade() {
            let _ = tx.try_send(Input::ListClosed);
        }
    }
}

impl Hub {
    pub(crate) fn connect(&self, tx: mpsc::WeakSender<Input>, disconnect: Disconnect) -> Listener {
        let (send, inbox) = mpsc::channel(crate::daemon::NEWS);
        Listener {
            hub: self.clone(),
            send,
            inbox,
            wake: tx,
            held: BTreeMap::new(),
            lagged: Arc::default(),
            disconnect,
        }
    }

    pub(crate) fn sweep(&self) {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|_, listeners| {
            listeners.retain(|weak| weak.strong_count() != 0);
            !listeners.is_empty()
        });
    }

    pub(crate) fn active(&self, project: &ProjectId) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(listeners) = all.get_mut(project) {
            listeners.retain(|w| w.strong_count() != 0);
            if !listeners.is_empty() {
                return true;
            }
        }
        all.remove(project);
        false
    }

    pub(crate) fn publish(&self, frame: Frame) {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(listeners) = all.get_mut(&frame.project) {
            listeners.retain(|weak| {
                let Some(slot) = weak.upgrade() else {
                    return false;
                };
                if slot.send.try_send((weak.clone(), frame.clone())).is_err() {
                    if !slot.lagged.swap(true, Ordering::AcqRel) {
                        (slot.disconnect)();
                    }
                    return false;
                }
                true
            });
        }
    }

    pub(crate) fn invalidate(&self) {
        let all = std::mem::take(&mut *self.0.lock().unwrap_or_else(|p| p.into_inner()));
        for (project, listeners) in all {
            let frame = Frame {
                project,
                version: u64::MAX,
                changes: None,
            };
            for weak in listeners {
                if let Some(slot) = weak.upgrade() {
                    if !slot.lagged.swap(true, Ordering::AcqRel) {
                        (slot.disconnect)();
                    }
                    let _ = slot.send.try_send((weak, frame.clone()));
                }
            }
        }
    }
}

pub(crate) struct Listener {
    hub: Hub,
    send: mpsc::Sender<Update>,
    inbox: mpsc::Receiver<Update>,
    wake: mpsc::WeakSender<Input>,
    lagged: Arc<AtomicBool>,
    disconnect: Disconnect,
    held: BTreeMap<ProjectId, (Arc<Interest>, u64)>,
}

impl Listener {
    pub(crate) fn version(&self, project: &ProjectId) -> Option<u64> {
        self.held.get(project).map(|(_, version)| *version)
    }

    pub(crate) fn register(&self, project: &ProjectId) -> Arc<Interest> {
        let slot = Arc::new(Interest {
            send: self.send.clone(),
            lagged: self.lagged.clone(),
            disconnect: self.disconnect.clone(),
            wake: self.wake.clone(),
        });
        let mut all = self.hub.0.lock().unwrap_or_else(|p| p.into_inner());
        let listeners = all.entry(project.clone()).or_default();
        listeners.retain(|weak| weak.strong_count() != 0);
        listeners.push(Arc::downgrade(&slot));
        slot
    }

    pub(crate) fn accept(&mut self, project: ProjectId, slot: Arc<Interest>, version: u64) {
        self.held.insert(project, (slot, version));
    }

    pub(crate) fn remove(&mut self, project: &ProjectId) {
        self.held.remove(project);
    }

    pub(crate) async fn recv(&mut self) -> Option<Frame> {
        while !self.lagged.load(Ordering::Acquire) {
            let (weak, frame) = self.inbox.recv().await?;
            if self.lagged.load(Ordering::Acquire) {
                return None;
            }
            let Some((current, cursor)) = self.held.get_mut(&frame.project) else {
                continue;
            };
            if !weak.ptr_eq(&Arc::downgrade(current)) || frame.version <= *cursor {
                continue;
            }
            *cursor = frame.version;
            return Some(frame);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::work::block_on;

    #[test]
    fn replaced_and_lagging_subscriptions_cannot_mix_rows_with_a_new_baseline() {
        let hub = Hub::default();
        let (tx, _rx) = mpsc::channel(2);
        let closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = closed.clone();
        let mut client = hub.connect(
            tx.downgrade(),
            Arc::new(move || {
                calls.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let project = ProjectId::new("watch");
        let frame = |version| Frame {
            project: project.clone(),
            version,
            changes: Some(Arc::new(Vec::new())),
        };
        let first = client.register(&project);
        hub.publish(frame(4));
        client.accept(project.clone(), first, 4);
        hub.publish(frame(5));
        assert_eq!(block_on(client.recv()).unwrap().version, 5);
        hub.publish(frame(6));
        client.remove(&project);
        let again = client.register(&project);
        client.accept(project.clone(), again, 5);
        hub.publish(frame(7));
        assert_eq!(block_on(client.recv()).unwrap().version, 7);
        let mut other = hub.connect(tx.downgrade(), Arc::new(|| panic!("caught up")));
        other.accept(project.clone(), other.register(&project), 7);
        for version in 8..=crate::daemon::NEWS as u64 + 8 {
            hub.publish(frame(version));
            assert_eq!(block_on(other.recv()).unwrap().version, version);
        }
        assert!(block_on(client.recv()).is_none());
        assert_eq!(closed.load(Ordering::Relaxed), 1);
        assert!(hub.active(&project));
        drop(other);
        assert!(!hub.active(&project));
    }
}
