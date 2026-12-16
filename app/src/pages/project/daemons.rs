//! The daemon the window follows, as the page names it: the run its board came from, what is
//! let go when another run answers, and DaemonsDialog.

use std::rc::Rc;

use gpui::{App, Context, SharedString, WeakEntity, Window};
use temet_work_view::Command;

use super::{HoldState, Project};
use crate::composites::daemon::daemons_dialog::{DaemonsDialog, DaemonsDraft, DaemonsEvent};
use crate::daemon::{LATE, Run, STALE, Seen};

/// What a person is told when another run's board came under something they had open.
const STARTED_AGAIN: &str = "The daemon started again. This is the new run's board, and nothing \
     you had open was sent to it.";

/// What a person is told when the connection to a daemon that does not name its run came back.
const CAME_BACK: &str = "The connection came back, and this daemon is too old to say whether it \
     started again.";

/// Why an open dialog's request needs another look.
const LOOK_AGAIN: &str =
    "The daemon started again since you opened this. Check it against the new board, then send it.";

/// Why an overturn or a start was not sent to a daemon that can't say which run it is.
const UNSURE: &str = "The daemon does not answer, and it is too old to say which run it is, so \
     nothing was sent.";

/// The run a request went to, and whether the request changes something there.
#[derive(Clone, Debug)]
pub(super) struct SentTo {
    run: Option<Run>,
    changes: bool,
}

/// How an event of the page's DaemonsDialog reaches the app's windows.
pub type OnDaemons = Rc<dyn Fn(DaemonsEvent, &mut App)>;

/// The page's side of the daemons: which it follows and the dialog that lists them.
#[derive(Default)]
pub(super) struct DaemonsUi {
    /// What the daemon the window follows is called; none on sample data.
    pub name: Option<SharedString>,
    pub draft: Option<DaemonsDraft>,
    pub on_event: Option<OnDaemons>,
    pub run: Option<Run>,
    pub seen: Seen,
    /// Why the window only shows this run's board, when it sends the run nothing.
    pub only_shown: Option<&'static str>,
}

impl Project {
    /// The runs this page holds and has drawn, which its commands are bound to.
    pub fn seen(&self) -> Seen {
        self.daemons.seen.clone()
    }

    /// Takes the run the next view comes from. When it is another than before, it returns true:
    /// what was opened, cleared or asked for on the last one's board is let go, a reason typed to
    /// overturn a decision is cleared, and what else a person typed stays for them to send.
    pub fn set_run(&mut self, run: Option<&Run>) -> bool {
        if self.daemons.run.as_ref() == run {
            return false;
        }
        let first = self.daemons.run.is_none();
        self.daemons.run = run.cloned();
        self.daemons.seen.hold(run.cloned());
        self.dirty = true;
        if first {
            return false;
        }
        let reasons = self.forget_asked();
        let open = self.forget_problems()
            || reasons > 0
            || self.agent_pane.is_some()
            || self.actions_open
            || self.stops.values().any(|stop| stop.pending);
        self.back_to_issue();
        self.forget_closed();
        self.actions_open = false;
        self.nav_menu = None;
        self.stops.clear();
        self.stopped.clear();
        self.hold = HoldState::default();
        self.run.forget_asks();
        self.creation.forget_sent();
        self.cards.retain(|_, card| card.edits.unsent());
        for card in self.cards.values_mut() {
            card.edits.hold_back();
            card.forget_reads();
        }
        self.card_for = None;
        self.card_timer = None;
        self.pane_generation = self.pane_generation.wrapping_add(1);
        self.pane_reads = Default::default();
        self.forget_list();
        if let Some(refining) = &mut self.refining {
            refining.sending = None;
            refining.not_done = Some(LOOK_AGAIN.into());
        }
        if let Some(adding) = self.adding.as_mut().filter(|a| a.done.is_none()) {
            adding.sending = None;
            adding.not_done = Some(LOOK_AGAIN.into());
        }
        if open {
            self.say_let_go(STARTED_AGAIN, reasons);
        }
        true
    }

    /// Takes why the window only shows the daemon's board, or none for one it acts on too.
    pub fn set_only_shown(&mut self, why: Option<&'static str>) {
        self.dirty |= self.daemons.only_shown != why;
        self.daemons.only_shown = why;
    }

    /// Says `what` happened and how many typed `reasons` were cleared, and none of their text.
    fn say_let_go(&mut self, what: &str, reasons: usize) {
        let cleared = match reasons {
            0 => String::new(),
            1 => " 1 reason you typed to overturn a decision was cleared.".into(),
            n => format!(" {n} reasons you typed to overturn decisions were cleared."),
        };
        self.sent(Ok(format!("{what}{cleared}")));
    }

    /// Takes in that the daemon's connection came back. One that does not name its run may be
    /// another run, so what was asked or typed about its decisions and starts is let go.
    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        if self.daemons.run == Some(Run::Unnamed) {
            self.stopped.clear();
            let reasons = self.forget_asked();
            if reasons > 0 {
                self.say_let_go(CAME_BACK, reasons);
            }
            self.changed(cx);
        }
        self.reconcile_label_write(cx);
    }

    /// Why an overturn or a start a person presses now is for no run the page is sure of.
    pub(super) fn unsure(&self) -> Option<&'static str> {
        if !self.daemons.seen.current() {
            Some(STALE)
        } else if self.daemons.run == Some(Run::Unnamed) && !self.view.daemon.answering {
            Some(UNSURE)
        } else {
            None
        }
    }

    /// The run `command` goes to now, for [`Project::late`] to ask once it is answered.
    pub(super) fn sent_to(&self, command: &Command) -> SentTo {
        SentTo {
            run: self.daemons.run.clone(),
            changes: command.changes(),
        }
    }

    /// What to say of `answer` when another run answers by now than it was sent `to`.
    pub(super) fn late<T>(&self, to: &SentTo, answer: &Result<T, String>) -> Option<String> {
        (self.daemons.run != to.run)
            .then(|| answer.as_ref().err().map_or(LATE.into(), Clone::clone))
    }

    /// Whether `answer` is [`Project::late`], and so changes nothing on the page. One to a
    /// command says so in a toast.
    pub(super) fn drop_late<T>(
        &mut self,
        to: &SentTo,
        answer: &Result<T, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(why) = self.late(to, answer) else {
            return false;
        };
        if to.changes {
            self.sent(Err(why));
            cx.notify();
        }
        true
    }

    /// Names the daemon in the status row, and hands what a person does in DaemonsDialog to `on`.
    pub fn set_daemon_name(
        &mut self,
        name: impl Into<SharedString>,
        on: impl Fn(DaemonsEvent, &mut App) + 'static,
    ) {
        self.daemons.name = Some(name.into());
        self.daemons.on_event = Some(Rc::new(on));
        self.dirty = true;
    }

    /// What the daemon the window follows is called.
    pub fn daemon_name(&self) -> Option<&SharedString> {
        self.daemons.name.as_ref()
    }

    /// Opens DaemonsDialog with `draft`, or closes it. The daemon the window follows takes the
    /// name `draft` lists it by.
    pub fn set_daemons(&mut self, draft: Option<DaemonsDraft>) {
        let here = draft.iter().flat_map(|d| &d.entries).find(|e| e.here);
        if let Some(entry) = here {
            self.daemons.name = Some(entry.name.clone());
        }
        self.daemons.draft = draft;
        self.dirty = true;
    }

    /// DaemonsDialog, while it is open.
    pub fn daemons(&self) -> Option<&DaemonsDraft> {
        self.daemons.draft.as_ref()
    }

    /// Takes what a person did in DaemonsDialog: what they type stays here, and the rest goes to
    /// the app's windows once this is done.
    pub(super) fn daemons_event(&mut self, event: &DaemonsEvent, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.daemons.draft else {
            return;
        };
        match event {
            DaemonsEvent::Name(text) => draft.name = text.clone(),
            DaemonsEvent::Socket(text) => draft.socket = text.clone(),
            DaemonsEvent::Close => self.daemons.draft = None,
            DaemonsEvent::List
            | DaemonsEvent::Open(_)
            | DaemonsEvent::Add { .. }
            | DaemonsEvent::Remove(_) => self.ask_daemons(event.clone(), cx),
        }
        cx.notify();
    }

    /// Asks the app's windows for the daemons there are, which opens the dialog.
    pub(super) fn ask_daemons(&self, event: DaemonsEvent, cx: &mut Context<Self>) {
        if let Some(on) = self.daemons.on_event.clone() {
            cx.defer(move |cx| on(event, cx));
        }
    }

    pub(super) fn daemons_dialog(&self, page: &WeakEntity<Self>) -> Option<DaemonsDialog> {
        let draft = self.daemons.draft.clone()?;
        let page = page.clone();
        Some(DaemonsDialog::new(
            draft,
            move |event, _: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| p.daemons_event(event, cx)).ok();
            },
        ))
    }
}
