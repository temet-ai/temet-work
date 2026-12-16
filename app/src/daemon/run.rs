//! Which run of the daemon's process answers on a connection, and which one the window drew. A
//! daemon names its run anew each time it starts, whatever its socket and database.

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::rc::Rc;

use temet_work_view::{Command, Reply};

use super::Problem;
use super::decode::{self, Line};

/// What an ask made from an older board is told.
pub const STALE: &str = "The daemon started again after this board was read, so nothing was sent.";

/// What an ask is told when another run's board came before what became of it.
pub const LATE: &str =
    "This result is from an earlier run of the daemon. Check that run before you send it again.";

/// What an ask is told before the first board.
pub(super) const NO_BOARD: &str = "No board has come from the daemon, so nothing was sent.";

/// What a window opened by name is told of a daemon that does not name its run.
pub(super) const UNNAMED: &str = "This daemon is too old to say which run it is, so this window \
     shows its board and sends it nothing. Update that daemon to read a session or act here.";

/// One run of a daemon's process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    Named(String),
    /// The daemon is too old to name its run.
    Unnamed,
}

/// Asks the daemon on `reader`'s connection which run it is. What else goes over the connection
/// reaches that run alone.
pub(super) fn ask(
    reader: &mut BufReader<&UnixStream>,
    failed: impl Fn(io::Error) -> Problem,
) -> Result<Run, Problem> {
    writeln!(reader.get_mut(), r#"{{"ask":"run"}}"#).map_err(&failed)?;
    let mut text = String::new();
    if reader.read_line(&mut text).map_err(failed)? == 0 {
        return Err(Problem::Unreadable {
            why: "the socket closed without a reply".into(),
        });
    }
    Ok(match decode::line(&text, false) {
        Line::Reply(reply, _) => match *reply {
            Reply::Done { text } if !text.is_empty() => Run::Named(text),
            _ => Run::Unnamed,
        },
        _ => Run::Unnamed,
    })
}

#[derive(Debug, Default)]
struct Runs {
    held: Option<Run>,
    drawn: Option<Run>,
}

/// The runs behind a page, shared with what sends its commands: the one its board came from, and
/// the one it last drew.
#[derive(Clone, Debug, Default)]
pub struct Seen(Rc<RefCell<Runs>>);

impl Seen {
    /// The page holds the board of `run`.
    pub(crate) fn hold(&self, run: Option<Run>) {
        self.0.borrow_mut().held = run;
    }

    /// The page drew the board it holds.
    pub(crate) fn draw(&self) {
        let mut runs = self.0.borrow_mut();
        runs.drawn = runs.held.clone();
    }

    /// Whether the page drew the board of the run it holds, so what a person presses is of that run.
    pub(crate) fn current(&self) -> bool {
        let runs = self.0.borrow();
        runs.drawn == runs.held
    }

    /// The run `command` is for: the one drawn for a change or a session's screen, which a
    /// person asked for, and the one held for a read the page makes to fill itself.
    pub fn run_for(&self, command: &Command) -> Option<Run> {
        let runs = self.0.borrow();
        if command.changes() || matches!(command, Command::Screen { .. }) {
            runs.drawn.clone()
        } else {
            runs.held.clone()
        }
    }
}
