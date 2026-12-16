//! A deterministic runner for tests: terminals live in memory, shared by every
//! clone and by its feed, a send echoes its text onto the screen and runs one
//! turn, and tests can set how each terminal behaves.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use temet_work_world::launch::{InputBox, InputCheck};

use crate::{
    Delivery, Feed, Program, Runner, RunnerError, Seen, Start, Status, TerminalId, Update,
};

#[derive(Clone, Debug)]
struct Term {
    labels: BTreeMap<String, String>,
    status: Status,
    screen: Vec<String>,
    /// The line its turn last ended on in an error.
    error: Option<String>,
    /// How the turn each send starts goes.
    turns: Turns,
    /// The turn it is in, when that turn is going to fail.
    failing: Option<Failing>,
    /// Whether a shell holds it in place of its lost program: it is reported
    /// lost, still listed, and takes typed text until it is stopped.
    shell: bool,
    /// The turns it has finished: one for its launch turn, unless the runner
    /// misses launch turns, and one more each time its status leaves working.
    finished: u64,
    /// What its input box shows, drawn as a last line [`BOX`] and the text;
    /// none draws no box.
    input: Option<String>,
    /// How many times Enter was pressed on its own since its last send.
    presses: usize,
    /// Whether text has been sent to it.
    sent: bool,
}

/// How the turn a send starts goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turns {
    /// It ends between turns at once.
    End,
    /// It ends in the error the terminal last ended in.
    Fail,
    /// It stays working until the test ends it.
    Stay,
}

/// How far a turn that is going to fail has come.
#[derive(Clone, Copy, Debug)]
enum Failing {
    /// No call to `updates` has reported it working yet.
    Unreported,
    /// It has been reported working: the next call reports the error.
    Reported,
}

/// An in-memory runner. A clone shares its terminals.
#[derive(Clone, Debug)]
pub struct FakeRunner {
    inner: Arc<Mutex<Fake>>,
}

/// What a fake runner holds.
#[derive(Debug)]
struct Fake {
    offline: Option<String>,
    cleanup: Option<Arc<Mutex<Cleanup>>>,
    id: &'static str,
    next: u64,
    terms: BTreeMap<TerminalId, Term>,
    pending: Vec<Update>,
    starts: Starts,
    calls: Calls,
    #[cfg(test)]
    limits: Vec<std::time::Duration>,
    exec_error: Option<RunnerError>,
    /// What an `exec` prints, by the program's second argument (its command).
    next_outputs: std::collections::VecDeque<String>,
    listed: Option<Vec<Update>>,
    prints: BTreeMap<String, String>,
    /// What the next stops fail with, in order, changing nothing.
    stop_errors: std::collections::VecDeque<RunnerError>,
    /// What the next starts fail with, in order, starting nothing.
    start_errors: std::collections::VecDeque<RunnerError>,
    /// What every send fails with, typing nothing.
    send_error: Option<RunnerError>,
    #[cfg(test)]
    send_attempts: usize,
    /// What every send that types its text answers.
    delivery: Delivery,
    /// Whether a send that answers other than started leaves its text in the
    /// input box, and after how many presses of Enter it goes (never when
    /// `None`).
    leaves: Option<Option<usize>>,
    /// What every press of Enter fails with.
    enter_error: Option<RunnerError>,
    /// What every screen read fails with, from the start or, with `true`,
    /// once the terminal has been sent to.
    screen_error: Option<(RunnerError, bool)>,
    /// Every send and every press of Enter, in order.
    typed: Typed,
    /// Whether the terminals it starts report idle at turn 0, their launch
    /// turn unseen.
    miss_launches: bool,
    composers: BTreeMap<String, String>,
}

/// Every [`Start`] a fake runner was given, shared so a test can read them after
/// the runner has been boxed into a part.
pub type Starts = std::sync::Arc<std::sync::Mutex<Vec<Start>>>;

/// A call a fake runner was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    /// A terminal stopped (its program ended and the terminal removed), or a
    /// stop that failed.
    Stop(TerminalId),
    /// A program run to its end on a machine (this one when `None`).
    Exec {
        /// The machine.
        machine: Option<String>,
        /// The program.
        program: Program,
    },
    /// A terminal started.
    Start(Start),
}

/// Every `exec`, `start` and `stop` a fake runner was given, in order, shared like [`Starts`].
pub type Calls = std::sync::Arc<std::sync::Mutex<Vec<Call>>>;

/// What a fake runner typed into a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keyed {
    /// A send that typed its text.
    Send(TerminalId, String),
    /// A press of Enter on its own.
    Enter(TerminalId),
}

/// Every send that typed and every press of Enter, in order, shared like [`Starts`].
pub type Typed = std::sync::Arc<std::sync::Mutex<Vec<Keyed>>>;

/// How a fake terminal draws its input box: a last line that starts with this.
pub const BOX: &str = "box> ";

/// The check of a fake terminal's input box ([`input_box`]), for a test world's
/// `input_checks`.
pub const CHECK: InputCheck = InputCheck(input_box);

/// What a fake terminal's input box shows, read from its last line after
/// [`BOX`]: no text is empty, `dialog: WHY` a dialog, `pasted: TEXT` pasted
/// text, anything else a draft, and a screen with no such line unrecognised.
pub fn input_box(screen: &str) -> InputBox {
    let Some(text) = screen.lines().last().and_then(|l| l.strip_prefix(BOX)) else {
        return InputBox::Unrecognised;
    };
    if text.is_empty() {
        InputBox::Empty
    } else if let Some(why) = text.strip_prefix("dialog: ") {
        InputBox::Dialog(why.into())
    } else {
        InputBox::Draft {
            pasted: text.starts_with("pasted: "),
            text: text.into(),
        }
    }
}

impl Default for FakeRunner {
    fn default() -> Self {
        Self::named("fake")
    }
}

#[derive(Default, Debug)]
pub struct Cleanup {
    pub lists: usize,
    pub signals: Vec<(u64, &'static str)>,
    pub waits: usize,
    pub closes: usize,
    pub deletions: usize,
}

impl FakeRunner {
    pub fn offline(self, machine: &str) -> Self {
        self.fake().offline = Some(machine.into());
        self
    }

    pub fn with_cleanup(self, cleanup: Arc<Mutex<Cleanup>>) -> Self {
        self.fake().cleanup = Some(cleanup);
        self
    }

    /// A fake runner with the given id.
    pub fn named(id: &'static str) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Fake {
                offline: None,
                cleanup: None,
                id,
                next: 1,
                terms: BTreeMap::new(),
                pending: Vec::new(),
                starts: Starts::default(),
                calls: Calls::default(),
                #[cfg(test)]
                limits: Vec::new(),
                exec_error: None,
                next_outputs: Default::default(),
                listed: None,
                prints: BTreeMap::from([("readiness".into(), "ready".into())]),
                stop_errors: std::collections::VecDeque::new(),
                start_errors: std::collections::VecDeque::new(),
                send_error: None,
                #[cfg(test)]
                send_attempts: 0,
                delivery: Delivery::Started,
                leaves: None,
                enter_error: None,
                screen_error: None,
                typed: Typed::default(),
                miss_launches: false,
                composers: BTreeMap::new(),
            })),
        }
    }

    fn fake(&self) -> MutexGuard<'_, Fake> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The starts this runner is given, in order.
    pub fn starts(&self) -> Starts {
        self.fake().starts.clone()
    }

    /// The `exec`, `start` and `stop` calls this runner is given, in order.
    pub fn calls(&self) -> Calls {
        self.fake().calls.clone()
    }

    #[cfg(test)]
    pub(crate) fn send_attempts(&self) -> usize {
        self.fake().send_attempts
    }

    #[cfg(test)]
    pub(crate) fn limits(&self) -> Vec<std::time::Duration> {
        self.fake().limits.clone()
    }

    /// Makes every `exec` fail with `error`, as a program that exits nonzero
    /// or a machine that cannot be reached does.
    #[must_use]
    pub fn exec_fails(self, error: RunnerError) -> Self {
        self.fake().exec_error = Some(error);
        self
    }

    /// Makes every `exec` work again after [`FakeRunner::exec_fails`].
    #[must_use]
    pub fn exec_works(self) -> Self {
        self.fake().exec_error = None;
        self
    }

    /// Makes the named command print `output` and exit 0. The name is the second
    /// argument or the script name for the check before an automatic stop.
    #[must_use]
    pub fn prints(self, command: &str, output: &str) -> Self {
        self.fake().prints.insert(command.into(), output.into());
        self
    }

    pub fn list_next(&self, updates: Vec<Update>) {
        self.fake().listed = Some(updates);
    }

    pub fn print_next(&self, output: &str) {
        self.fake().next_outputs.push_back(output.into());
    }

    /// Makes the next `stop` fail with `error` and change nothing. Each call
    /// adds one failure, in order; the stop after the last failure works.
    pub fn fail_next_stop(&mut self, error: RunnerError) {
        self.fake().stop_errors.push_back(error);
    }

    /// Makes the next `start` fail with `error` and start nothing. Each call adds
    /// one failure, as with [`FakeRunner::fail_next_stop`]; the call is still
    /// recorded.
    pub fn fail_next_start(&mut self, error: RunnerError) {
        self.fake().start_errors.push_back(error);
    }

    /// Makes every `send` from now on fail with `error` and type nothing, as a
    /// terminal service that cannot be reached does.
    pub fn fail_sends(&mut self, error: RunnerError) {
        self.fake().send_error = Some(error);
    }

    /// Makes every send that types its text answer `delivery`.
    pub fn answer_sends(&mut self, delivery: Delivery) {
        self.fake().delivery = delivery;
    }

    /// Makes a send that answers other than [`Delivery::Started`] leave its text
    /// in the terminal's input box. The text goes, and the turn starts, at the
    /// `presses`th press of Enter; it never goes when `None`.
    pub fn leave_sent_text(&mut self, presses: Option<usize>) {
        self.fake().leaves = Some(presses);
    }

    /// Makes every press of Enter fail with `error`.
    pub fn fail_enter(&mut self, error: RunnerError) {
        self.fake().enter_error = Some(error);
    }

    /// Makes every screen read fail with `error`: from now on, or, with
    /// `after_send`, once the terminal has been sent to.
    pub fn fail_screens(&mut self, error: RunnerError, after_send: bool) {
        self.fake().screen_error = Some((error, after_send));
    }

    /// The empty input screen drawn by fresh starts of this program.
    pub fn composer(self, program: &str, screen: &str) -> Self {
        self.fake().composers.insert(program.into(), screen.into());
        self
    }

    /// Draws `terminal`'s input box showing `text`, as [`input_box`] reads
    /// it; `None` draws no box.
    pub fn show_input(&mut self, terminal: &TerminalId, text: Option<&str>) {
        if let Some(t) = self.fake().terms.get_mut(terminal) {
            t.input = text.map(String::from);
        }
    }

    /// Every send that typed and every press of Enter, in order.
    pub fn typed(&self) -> Typed {
        self.fake().typed.clone()
    }

    /// Makes each terminal started from now on report idle at turn 0, with no
    /// working and no finished turn until a send, or a test, starts and ends a
    /// turn in it.
    pub fn miss_launch_turns(&mut self) {
        self.fake().miss_launches = true;
    }

    /// Puts a terminal at a prompt of the given kind.
    pub fn block(&mut self, terminal: &TerminalId, kind: &str) {
        self.fake().block(terminal, kind);
    }

    /// Puts a terminal between turns: its prompt was answered, or its turn ended
    /// well. It no longer keeps failing or working.
    pub fn unblock(&mut self, terminal: &TerminalId) {
        self.fake().unblock(terminal);
    }

    /// Ends a terminal's turn in an error that shows `line` on its screen, as a
    /// session at its usage limit does. The status carries no message, so the
    /// line is read from the screen. Text sent after it starts a new turn.
    pub fn end_in_error(&mut self, terminal: &TerminalId, line: &str) {
        self.fake().end_in_error(terminal, line);
    }

    /// Ends a terminal's turn in an error whose status carries `message`, with
    /// nothing added to its screen.
    pub fn end_in_reported_error(&mut self, terminal: &TerminalId, message: &str) {
        self.fake().set(
            terminal,
            Status::Error {
                message: Some(message.to_string()),
            },
        );
    }

    /// Puts a terminal in a turn, as an agent that took text in.
    pub fn work(&mut self, terminal: &TerminalId) {
        self.fake().set(terminal, Status::Working);
    }

    /// Makes a terminal report no status, as an agent does before its first
    /// report and a plain shell always does.
    pub fn no_status(&mut self, terminal: &TerminalId) {
        self.fake().set(terminal, Status::Unknown);
    }

    /// Loses a terminal's program to a shell: the terminal is reported lost,
    /// stays listed with its labels, and takes typed text into the shell until it
    /// is stopped.
    pub fn lose_to_shell(&mut self, terminal: &TerminalId) {
        self.fake().lose_to_shell(terminal);
    }

    /// Ends a terminal's program by itself, as herdr-core reports one that has
    /// finished: the terminal is reported gone and takes no more text.
    pub fn end_program(&mut self, terminal: &TerminalId) {
        self.fake().set(terminal, Status::Gone);
    }

    /// Makes a terminal that ended in an error keep failing: a send to it is
    /// working on the next call to `updates`, and the call after that reports the
    /// error again. It no longer keeps working.
    pub fn keep_failing(&mut self, terminal: &TerminalId) {
        self.fake().keep_failing(terminal);
    }

    /// Makes the turn each send starts stay working until the test ends it with
    /// [`FakeRunner::end_in_error`], [`FakeRunner::block`] or
    /// [`FakeRunner::unblock`]. It no longer keeps failing.
    pub fn keep_working(&mut self, terminal: &TerminalId) {
        if let Some(t) = self.fake().terms.get_mut(terminal) {
            t.turns = Turns::Stay;
        }
    }

    /// Reports every terminal that has not ended once more, with its labels and
    /// status, as a runner does when it connects again after a restart. A
    /// terminal a shell holds is still there, and is reported lost.
    pub fn reconnect(&mut self) {
        self.fake().reconnect();
    }

    /// The updates since the last call, oldest first, as its feed hands them
    /// out: for a test that drives the fake by hand.
    pub fn updates(&mut self) -> Vec<Update> {
        self.fake().updates()
    }

    /// The latest status of `terminal` among the updates not handed out yet,
    /// as its feed answers it.
    pub fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        crate::latest_of(&self.fake().pending, terminal)
    }
}

impl Fake {
    fn update(&mut self, terminal: &TerminalId, doing: Option<String>) {
        if let Some(t) = self.terms.get(terminal) {
            self.pending.push(Update {
                terminal: terminal.clone(),
                labels: t.labels.clone(),
                status: t.status.clone(),
                doing,
                turns: Some(t.finished),
            });
        }
    }

    /// Reports a terminal's new status. A turn that was going to fail will not.
    /// Leaving working finishes a turn.
    fn set(&mut self, terminal: &TerminalId, status: Status) {
        if let Some(t) = self.terms.get_mut(terminal) {
            if t.status == Status::Working && status != Status::Working {
                t.finished += 1;
            }
            t.status = status;
            t.failing = None;
            self.update(terminal, None);
        }
    }

    /// Puts a terminal at a prompt of the given kind.
    fn block(&mut self, terminal: &TerminalId, kind: &str) {
        self.set(terminal, Status::Blocked { kind: kind.into() });
    }

    /// Puts a terminal between turns: its prompt was answered, or its turn ended
    /// well. It no longer keeps failing or working.
    fn unblock(&mut self, terminal: &TerminalId) {
        if let Some(t) = self.terms.get_mut(terminal) {
            t.turns = Turns::End;
        }
        self.set(terminal, Status::Between);
    }

    /// Ends a terminal's turn in an error that shows `line` on its screen, as a
    /// session at its usage limit does. The status carries no message, so the
    /// line is read from the screen. Text sent after it starts a new turn.
    fn end_in_error(&mut self, terminal: &TerminalId, line: &str) {
        if let Some(t) = self.terms.get_mut(terminal) {
            t.screen.push(line.to_string());
            t.error = Some(line.to_string());
        }
        self.set(terminal, Status::Error { message: None });
    }

    /// Loses a terminal's program to a shell: the terminal is reported lost,
    /// stays listed with its labels, and takes typed text into the shell until it
    /// is stopped.
    fn lose_to_shell(&mut self, terminal: &TerminalId) {
        if let Some(t) = self.terms.get_mut(terminal) {
            t.shell = true;
            t.turns = Turns::End;
        }
        self.set(terminal, Status::Lost);
    }

    /// Makes a terminal that ended in an error keep failing: a send to it is
    /// working on the next call to `updates`, and the call after that reports the
    /// error again. It no longer keeps working.
    fn keep_failing(&mut self, terminal: &TerminalId) {
        if let Some(t) = self.terms.get_mut(terminal) {
            t.turns = if t.error.is_some() {
                Turns::Fail
            } else {
                Turns::End
            };
        }
    }

    /// Moves each turn that is going to fail on by one call to `updates`.
    fn fail_turns(&mut self) {
        let mut over = Vec::new();
        for (id, t) in &mut self.terms {
            match t.failing {
                Some(Failing::Unreported) => t.failing = Some(Failing::Reported),
                Some(Failing::Reported) => over.extend(t.error.clone().map(|e| (id.clone(), e))),
                None => {}
            }
        }
        for (id, line) in over {
            self.end_in_error(&id, &line);
        }
    }

    /// Reports every terminal that has not ended once more, with its labels and
    /// status, as a runner does when it connects again after a restart. A
    /// terminal a shell holds is still there, and is reported lost.
    fn reconnect(&mut self) {
        let live: Vec<TerminalId> = self
            .terms
            .iter()
            .filter(|(_, t)| t.status != Status::Gone)
            .map(|(id, _)| id.clone())
            .collect();
        for id in live {
            self.update(&id, None);
        }
    }
}

impl Fake {
    fn start(&mut self, start: &Start) -> Result<TerminalId, RunnerError> {
        if let Ok(mut starts) = self.starts.lock() {
            starts.push(start.clone());
        }
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call::Start(start.clone()));
        }
        if let Some(e) = self.start_errors.pop_front() {
            return Err(e);
        }
        let id = TerminalId(match &start.machine {
            Some(m) => format!("{m}/t{}", self.next),
            None => format!("t{}", self.next),
        });
        self.next += 1;
        let status = if start.program.argv.first().map(String::as_str) == Some(PROMPT_PROGRAM) {
            Status::Blocked {
                kind: "question".into(),
            }
        } else {
            Status::Between
        };
        let mut screen = vec![format!("$ {}", start.program.argv.join(" "))];
        if start.labels.contains_key("first")
            && let Some(composer) = start
                .program
                .argv
                .first()
                .and_then(|p| self.composers.get(p))
        {
            screen.push(composer.clone());
        }
        self.terms.insert(
            id.clone(),
            Term {
                labels: start.labels.clone(),
                status,
                screen,
                error: None,
                turns: Turns::End,
                failing: None,
                shell: false,
                finished: u64::from(!self.miss_launches),
                input: None,
                presses: 0,
                sent: false,
            },
        );
        self.update(&id, None);
        Ok(id)
    }

    /// Runs nothing: it records the call, fails as [`FakeRunner::exec_fails`] set
    /// or when the program is [`FAIL_PROGRAM`], and otherwise answers with what
    /// [`FakeRunner::prints`] set for the program's second argument.
    fn exec(&mut self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call::Exec {
                machine: machine.map(String::from),
                program: program.clone(),
            });
        }
        if machine.is_some() && machine == self.offline.as_deref() {
            return Err(RunnerError::Unreached("offline".into()));
        }
        if let Some(counts) = &self.cleanup
            && program.argv.get(3).is_some_and(|s| s == "tidy")
        {
            let mut state = counts.lock().unwrap();
            let mut out = String::from("ready\n");
            for _ in program.argv[6..].as_chunks::<4>().0 {
                if state.deletions > 0 {
                    out.push_str("absent\n");
                    continue;
                }
                out.push_str("removed\n");
                state.deletions += usize::from(program.argv[5] == "apply");
            }
            return Ok(out);
        }
        if let Some(e) = &self.exec_error {
            return Err(e.clone());
        }
        if program.argv.first().map(String::as_str) == Some(FAIL_PROGRAM) {
            return Err(RunnerError::Other(format!("{FAIL_PROGRAM} exited 1")));
        }
        let command = match program.argv.get(3).map(String::as_str) {
            Some(crate::unpushed::SCRIPT_NAME) => crate::unpushed::SCRIPT_NAME,
            Some(name) if self.prints.contains_key(name) => name,
            _ => program.argv.get(1).map_or("", String::as_str),
        };
        if let Some(out) = self.next_outputs.pop_front() {
            return Ok(out);
        }
        let output = self.prints.get(command).cloned().unwrap_or_default();
        if output.trim() == "done"
            && program
                .argv
                .get(2)
                .is_some_and(|script| script.ends_with(crate::rebase::SCRIPT))
        {
            let head = program.argv.last().cloned().unwrap_or_default();
            return Ok(format!("@@current same {head}\n"));
        }
        Ok(output)
    }

    fn send(
        &mut self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        #[cfg(test)]
        {
            self.send_attempts += 1;
        }
        if let Some(e) = &self.send_error {
            return Err(e.clone());
        }
        let t = self
            .terms
            .get_mut(terminal)
            .ok_or_else(|| RunnerError::Unknown(terminal.clone()))?;
        if t.shell {
            t.screen.push(text.to_string());
            return Ok(Delivery::Unknown);
        }
        match t.status {
            Status::Gone => return Err(RunnerError::Gone),
            Status::Blocked { .. } => return Err(RunnerError::Blocked),
            Status::Working if only_if_idle => return Err(RunnerError::Busy),
            _ => {}
        }
        if let Ok(mut typed) = self.typed.lock() {
            typed.push(Keyed::Send(terminal.clone(), text.to_string()));
        }
        t.sent = true;
        t.presses = 0;
        let delivery = self.delivery;
        if delivery != Delivery::Started && self.leaves.is_some() {
            t.input = Some(text.to_string());
            return Ok(delivery);
        }
        t.screen.push(text.to_string());
        self.turn(terminal, text);
        Ok(delivery)
    }

    /// Starts the turn typed text starts, as a send does.
    fn turn(&mut self, terminal: &TerminalId, text: &str) {
        let Some(t) = self.terms.get_mut(terminal) else {
            return;
        };
        t.status = Status::Working;
        let turns = t.turns;
        t.failing = (turns == Turns::Fail).then_some(Failing::Unreported);
        self.update(terminal, Some(format!("reading: {text}")));
        if turns == Turns::End {
            self.set(terminal, Status::Between);
        }
    }

    /// Presses Enter: the text a send left in the box goes, and its turn
    /// starts, at the press [`FakeRunner::leave_sent_text`] names.
    fn enter(&mut self, terminal: &TerminalId) -> Result<(), RunnerError> {
        if let Ok(mut typed) = self.typed.lock() {
            typed.push(Keyed::Enter(terminal.clone()));
        }
        if let Some(e) = &self.enter_error {
            return Err(e.clone());
        }
        let goes_at = self.leaves.flatten();
        let t = self
            .terms
            .get_mut(terminal)
            .ok_or_else(|| RunnerError::Unknown(terminal.clone()))?;
        if t.status == Status::Gone {
            return Err(RunnerError::Gone);
        }
        t.presses += 1;
        if goes_at.is_some_and(|n| t.presses >= n)
            && let Some(text) = t.input.replace(String::new()).filter(|x| !x.is_empty())
        {
            t.screen.push(text.clone());
            self.turn(terminal, &text);
        }
        Ok(())
    }

    fn screen(&mut self, terminal: &TerminalId) -> Result<String, RunnerError> {
        let t = self
            .terms
            .get(terminal)
            .ok_or_else(|| RunnerError::Unknown(terminal.clone()))?;
        if let Some((e, after_send)) = &self.screen_error
            && (!after_send || t.sent)
        {
            return Err(e.clone());
        }
        let mut lines = t.screen.clone();
        lines.extend(
            t.input
                .as_ref()
                .map(|i| format!("{BOX}{}", i.replace('\n', " "))),
        );
        Ok(lines.join("\n"))
    }

    fn stop(&mut self, terminal: &TerminalId) -> Result<(), RunnerError> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call::Stop(terminal.clone()));
        }
        let Some(t) = self.terms.get_mut(terminal) else {
            return Err(RunnerError::Unknown(terminal.clone()));
        };
        if let Some(e) = self.stop_errors.pop_front() {
            return Err(e);
        }
        t.shell = false;
        self.set(terminal, Status::Gone);
        Ok(())
    }

    fn updates(&mut self) -> Vec<Update> {
        self.fail_turns();
        std::mem::take(&mut self.pending)
    }
}

impl Runner for FakeRunner {
    fn start_with_core(&self, start: &Start) -> Result<(TerminalId, Option<String>), RunnerError> {
        self.start(start)
            .map(|terminal| (terminal, Some("watch".into())))
    }

    fn tracks_terminals(&self) -> bool {
        self.fake().cleanup.is_some()
    }

    fn tidy_terminals(
        &self,
        _on: Option<&str>,
        terminals: &[crate::tidy::Terminal],
        dry_run: bool,
    ) -> Result<crate::tidy::Terminals, RunnerError> {
        use crate::tidy::{Action, Item, Terminals};
        let fake = self.fake();
        let mut state = fake
            .cleanup
            .as_ref()
            .expect("tracking enabled")
            .lock()
            .unwrap();
        state.lists += 1;
        let mut result = Terminals::default();
        for t in terminals {
            let target = if t.closed {
                format!("process 12 ({})", t.terminal)
            } else {
                format!("tab {}", t.terminal)
            };
            result.items.push(Item {
                target,
                action: Action::Remove,
            });
            if !dry_run {
                if t.closed {
                    state.signals.push((0, "TERM"));
                } else {
                    state.closes += 1;
                }
                result.finished.push(t.clone());
            }
        }
        if !dry_run && terminals.iter().any(|t| t.closed) {
            state.waits += 1;
            state.lists += 1;
            for _ in terminals.iter().filter(|t| t.closed) {
                state.signals.push((5000, "KILL"));
            }
        }
        Ok(result)
    }
    fn id(&self) -> &'static str {
        self.fake().id
    }

    fn is_default(&self) -> bool {
        true
    }

    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.fake().start(start)
    }

    /// Runs nothing: it records the call, and fails as told to by
    /// [`FakeRunner::exec_fails`], or when the program is [`FAIL_PROGRAM`];
    /// otherwise it answers with what [`FakeRunner::prints`] set.
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.fake().exec(machine, program)
    }

    #[cfg(test)]
    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: std::time::Duration,
    ) -> Result<String, RunnerError> {
        self.fake().limits.push(limit);
        self.exec(machine, program)
    }

    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        self.fake().send(terminal, text, only_if_idle)
    }

    fn enter(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.fake().enter(terminal)
    }

    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        self.fake().screen(terminal)
    }

    fn status(&self, terminal: &TerminalId) -> Result<Seen, RunnerError> {
        let fake = self.fake();
        fake.terms
            .get(terminal)
            .map(|t| Seen {
                status: t.status.clone(),
                turns: Some(t.finished),
            })
            .ok_or_else(|| RunnerError::Unknown(terminal.clone()))
    }

    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.fake().stop(terminal)
    }

    fn feed(&self) -> Arc<dyn Feed> {
        Arc::new(FakeFeed(Arc::clone(&self.inner)))
    }
}

/// A fake runner's feed: its terminals' updates, which it hands out as a call
/// to `updates` moves each failing turn on.
struct FakeFeed(Arc<Mutex<Fake>>);

impl Feed for FakeFeed {
    fn listed(&self) -> Option<Vec<Update>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .listed
            .take()
    }

    fn updates(&self) -> Vec<Update> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .updates()
    }

    fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        crate::latest_of(
            &self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending,
            terminal,
        )
    }
}

/// A program name the fake starts already stopped at a prompt.
pub const PROMPT_PROGRAM: &str = "fake-prompt";

/// A program the fake runs to a nonzero exit, as `false` does everywhere.
pub const FAIL_PROGRAM: &str = "false";
