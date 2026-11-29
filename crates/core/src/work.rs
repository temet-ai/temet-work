//! Work a part asks for, which the daemon runs away from the state owner, and
//! what it brings back.
//!
//! A part decides on the owner: it checks an effect against the world, records
//! what it has in flight, and hands back the I/O as [`Work`]. The daemon starts
//! the work once the events before it are on disk, and hands what it returns,
//! a [`Note`], to the same part's [`crate::Part::settled`]. The core runs no
//! work itself except in [`Work::wait`], for tests and one-shot runs.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use crate::event::Event;

/// What a part's work brings back, for that part's [`crate::Part::settled`]
/// alone: each part puts in a type of its own and takes it out again.
pub type Note = Box<dyn Any + Send>;

/// I/O a part asked for.
pub enum Work {
    /// A call that blocks, such as a child process the adapter waits on. The
    /// daemon runs it on a thread of its pool.
    Blocking(Box<dyn FnOnce() -> Note + Send>),
    /// A future. The daemon runs it on its runtime, where waiting holds no
    /// thread.
    Future(Pin<Box<dyn Future<Output = Note> + Send>>),
}

impl Work {
    /// Work that blocks until `f` returns.
    pub fn blocking<T: Any + Send>(f: impl FnOnce() -> T + Send + 'static) -> Self {
        Self::Blocking(Box::new(move || Box::new(f()) as Note))
    }

    /// Work that ends when `f` does.
    pub fn future<T: Any + Send>(f: impl Future<Output = T> + Send + 'static) -> Self {
        Self::Future(Box::pin(async move { Box::new(f.await) as Note }))
    }

    /// Runs it here, to its end, and returns what it brought back: for tests and
    /// one-shot runs. A future is polled on this thread, so one that needs a
    /// runtime of its own cannot run here.
    pub fn wait(self) -> Note {
        match self {
            Self::Blocking(f) => f(),
            Self::Future(f) => block_on(f),
        }
    }
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Blocking(_) => "Work::Blocking(..)",
            Self::Future(_) => "Work::Future(..)",
        })
    }
}

/// The note a part gets back when its work ended without bringing anything,
/// as when it panicked: the reason. A part's `settled` treats it as the work
/// failing, so nothing stays in flight for ever.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost(pub String);

/// Polls `future` on this thread until it is ready, parking between polls: for
/// a thread that waits on a channel's future with no runtime of its own.
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// Asks the daemon to call a part's [`crate::Part::due`] soon. An adapter
/// calls it from a thread of its own when something it follows has news, such
/// as a terminal's new state, so the part takes it in at once and not at a
/// time it set. Calling it again before the part is called costs nothing.
#[derive(Clone)]
pub struct Wake(Option<Arc<dyn Fn() + Send + Sync>>);

impl Wake {
    /// A wake that runs `f`.
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(f)))
    }

    /// A wake that does nothing: for tests and runs with no daemon.
    pub fn none() -> Self {
        Self(None)
    }

    /// Asks for the part to be called.
    pub fn wake(&self) {
        if let Some(f) = &self.0 {
            f();
        }
    }
}

impl Default for Wake {
    fn default() -> Self {
        Self::none()
    }
}

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Wake(..)"
        } else {
            "Wake(none)"
        })
    }
}

/// What a part reports when the owner calls it ([`crate::Part::due`]).
#[derive(Debug, Default)]
pub struct Due {
    /// What it has seen, as events, such as an agent that went idle.
    pub events: Vec<Event>,
    /// The I/O it wants done now, such as a sync with its tracker.
    pub work: Vec<Work>,
    /// When it next has something to do on its own, such as its next sync or a
    /// reminder; `None` when nothing will be due until an event, a wake or its
    /// work coming back.
    pub next_ms: Option<u64>,
}

impl Due {
    /// Nothing now, and nothing later.
    pub fn nothing() -> Self {
        Self::default()
    }

    /// Called again at `next_ms`.
    pub fn at(next_ms: u64) -> Self {
        Self {
            next_ms: Some(next_ms),
            ..Self::default()
        }
    }

    /// The earlier of `next_ms` and the time already set.
    pub fn no_later_than(mut self, next_ms: Option<u64>) -> Self {
        self.next_ms = match (self.next_ms, next_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_work_brings_back_what_it_returned() {
        let note = Work::blocking(|| 7_u32).wait();
        assert_eq!(note.downcast_ref::<u32>(), Some(&7));
    }

    #[test]
    fn a_future_runs_here_to_its_end() {
        let note = Work::future(async { String::from("done") }).wait();
        assert_eq!(
            note.downcast_ref::<String>().map(String::as_str),
            Some("done")
        );
    }

    #[test]
    fn a_future_woken_from_another_thread_ends() {
        // A one-shot channel made of std parts: the future is pending until the
        // thread sets the value and wakes it.
        #[derive(Default)]
        struct Slot {
            value: Option<u8>,
            waker: Option<Waker>,
        }
        struct Recv(Arc<std::sync::Mutex<Slot>>);
        impl Future for Recv {
            type Output = u8;
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u8> {
                let mut slot = self.0.lock().expect("slot");
                match slot.value {
                    Some(v) => Poll::Ready(v),
                    None => {
                        slot.waker = Some(cx.waker().clone());
                        Poll::Pending
                    }
                }
            }
        }
        let slot = Arc::new(std::sync::Mutex::new(Slot::default()));
        let theirs = Arc::clone(&slot);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            let mut s = theirs.lock().expect("slot");
            s.value = Some(3);
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        });
        let note = Work::future(Recv(slot)).wait();
        thread.join().expect("thread");
        assert_eq!(note.downcast_ref::<u8>(), Some(&3));
    }

    #[test]
    fn the_earlier_time_wins() {
        assert_eq!(Due::at(5).no_later_than(Some(3)).next_ms, Some(3));
        assert_eq!(Due::at(5).no_later_than(None).next_ms, Some(5));
        assert_eq!(Due::nothing().no_later_than(Some(9)).next_ms, Some(9));
    }

    #[test]
    fn a_wake_calls_its_function_and_none_does_nothing() {
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&n);
        let wake = Wake::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        wake.wake();
        wake.clone().wake();
        Wake::none().wake();
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
