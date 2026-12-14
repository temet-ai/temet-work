//! The committed notices, for the connections that follow the daemon: what lasts now, and
//! each change in the order it was kept, encoded once for every follower.

use std::sync::{Arc, Mutex, MutexGuard};

use temet_work_core::Reply;
use temet_work_core::follow;
use temet_work_core::notice::{Board, Change};
use tokio::sync::broadcast;

/// Where the writer publishes and a connection listens.
#[derive(Clone)]
pub(crate) struct Hub(Arc<Mutex<State>>);

struct State {
    board: Board,
    /// How many changes were published.
    cursor: u64,
    lines: broadcast::Sender<Arc<str>>,
}

/// What a connection starts from: the notices shown now, and the changes after them.
pub(crate) struct Listening {
    pub(crate) cursor: u64,
    pub(crate) shown: Vec<follow::Change>,
    pub(crate) lines: broadcast::Receiver<Arc<str>>,
}

impl State {
    fn send(&mut self, changes: Vec<follow::Change>) {
        self.cursor += 1;
        if self.lines.receiver_count() == 0 {
            return;
        }
        let reply = Reply::Changed {
            version: self.cursor,
            changes,
        };
        if let Ok(line) = serde_json::to_string(&reply) {
            let _ = self.lines.send(line.into());
        }
    }
}

impl Hub {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            board: Board::default(),
            cursor: 0,
            lines: broadcast::Sender::new(crate::daemon::NEWS),
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The notices shown now with every change after them: none is missed between the two.
    pub(crate) fn listen(&self) -> Listening {
        let state = self.state();
        Listening {
            cursor: state.cursor,
            shown: state.board.puts(),
            lines: state.lines.subscribe(),
        }
    }

    /// Takes the notices as a load gave them, and tells followers what differs.
    pub(crate) fn reset(&self, board: Board) {
        let mut state = self.state();
        let changes = state.board.until(&board);
        state.board = board;
        if !changes.is_empty() {
            state.send(changes);
        }
    }

    /// Takes in kept changes in order, one frame for each a follower can see.
    pub(crate) fn publish<'a>(&self, changes: impl IntoIterator<Item = &'a Change>) {
        let mut state = self.state();
        for change in changes {
            if let Some(told) = state.board.apply(change) {
                state.send(vec![told]);
            }
        }
    }
}
