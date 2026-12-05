//! The mike part: each note an agent records in its session
//! ([`Effect::Noted`]) is written to mike as a session note on that session,
//! through the part's [`SessionNotes`] service, so mike's own readers find it
//! beside the session's turns. Without a service, as when mike's address is not
//! configured, the part does nothing. A write runs as work away from the loop;
//! one that fails is not tried again, and the part's problem line says so until
//! a later write succeeds.

use std::sync::{Arc, Mutex, PoisonError};

use temet_work_core::model::Note as Written;
use temet_work_core::{Effect, Note, Outcome, Part, Work, World};

/// A service that keeps notes on a session.
pub trait SessionNotes: Send + Sync {
    /// Writes `note` on the session `session`. It blocks, and ends in a
    /// bounded time.
    fn write(&self, session: &str, note: &Written) -> Result<(), String>;
}

/// The part, with its service when one is configured.
#[derive(Default)]
pub struct Mike {
    notes: Option<Arc<dyn SessionNotes>>,
    /// Why the last write failed, until one succeeds.
    failed: Option<String>,
}

impl Mike {
    /// The part writing through `notes`.
    pub fn with(notes: Arc<dyn SessionNotes>) -> Self {
        Self {
            notes: Some(notes),
            failed: None,
        }
    }
}

/// What a write brought back.
struct Wrote(Result<(), String>);

impl Part for Mike {
    fn id(&self) -> &'static str {
        "mike"
    }

    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        let Effect::Noted { note } = effect else {
            return Outcome::NotMine;
        };
        let (Some(notes), Some(session)) = (self.notes.clone(), note.session.clone()) else {
            return Outcome::NotMine;
        };
        let note = (**note).clone();
        Outcome::later(Work::blocking_or(
            move || Wrote(notes.write(&session, &note)),
            |why| Wrote(Err(why)),
        ))
    }

    fn settled(&mut self, note: Note, _world: &World, _now_ms: u64) -> Outcome {
        if let Ok(wrote) = note.downcast::<Wrote>() {
            self.failed = wrote.0.err();
        }
        Outcome::done()
    }

    fn problem(&self) -> Option<String> {
        self.failed
            .as_ref()
            .map(|why| format!("the last note was not written to mike: {why}"))
    }
}

/// A [`SessionNotes`] that keeps what it is given, for tests: each session
/// with the note written on it, and a failure to give instead when set.
#[derive(Clone, Default)]
pub struct FakeNotes {
    written: Arc<Mutex<Vec<(String, Written)>>>,
    fails: Arc<Mutex<Option<String>>>,
}

impl FakeNotes {
    /// What was written, oldest first.
    pub fn written(&self) -> Vec<(String, Written)> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Makes each write fail with `why`, or succeed again with none.
    pub fn fail(&self, why: Option<&str>) {
        *self.fails.lock().unwrap_or_else(PoisonError::into_inner) = why.map(String::from);
    }
}

impl SessionNotes for FakeNotes {
    fn write(&self, session: &str, note: &Written) -> Result<(), String> {
        if let Some(why) = self
            .fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Err(why);
        }
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((session.to_string(), note.clone()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::Event;
    use temet_work_core::Host;
    use temet_work_core::ids::IssueId;
    use temet_work_core::model::NoteKind;

    const SESSION: &str = "5c1d6e2a-8b3f-4c7d-9e0a-1f2b3c4d5e6f";

    fn noted(n: u32, session: Option<&str>) -> Event {
        Event::NoteWritten {
            note: Written {
                id: format!("0193a1b2-7c3d-7e4f-8a5b-{n:012x}"),
                issue: IssueId::new("ankh", "1"),
                kind: NoteKind::Finding,
                by: None,
                stage: None,
                round: None,
                step: None,
                session: session.map(String::from),
                heads: Default::default(),
                replaces: None,
                at: 0,
                at_ms: 0,
                text: "The clock is wound backwards".into(),
            },
        }
    }

    fn host(part: Mike) -> Host {
        Host::new(World::default(), vec![Box::new(part)])
    }

    #[test]
    fn a_note_written_in_a_session_becomes_one_session_note_on_it() {
        let fake = FakeNotes::default();
        let mut host = host(Mike::with(Arc::new(fake.clone())));
        host.handle(1, noted(1, Some(SESSION))).expect("handled");
        // The same note again, and one written outside any session.
        host.handle(2, noted(1, Some(SESSION))).expect("handled");
        host.handle(3, noted(2, None)).expect("handled");
        let written = fake.written();
        assert_eq!(written.len(), 1, "{written:?}");
        assert_eq!(written[0].0, SESSION);
        assert_eq!(written[0].1.text, "The clock is wound backwards");
        assert!(host.problems().is_empty(), "{:?}", host.problems());
    }

    #[test]
    fn without_a_service_nothing_is_written_and_nothing_is_wrong() {
        let mut host = host(Mike::default());
        host.handle(1, noted(1, Some(SESSION))).expect("handled");
        assert!(host.problems().is_empty(), "{:?}", host.problems());
        assert_eq!(host.world().notes.len(), 1);
    }

    #[test]
    fn a_failed_write_is_the_parts_problem_until_one_succeeds() {
        let fake = FakeNotes::default();
        let mut host = host(Mike::with(Arc::new(fake.clone())));
        fake.fail(Some("mike did not answer"));
        host.handle(1, noted(1, Some(SESSION))).expect("handled");
        host.advance(2).expect("advanced");
        assert_eq!(
            host.problems().get("mike").map(String::as_str),
            Some("the last note was not written to mike: mike did not answer")
        );
        fake.fail(None);
        host.handle(3, noted(2, Some(SESSION))).expect("handled");
        host.advance(4).expect("advanced");
        assert!(host.problems().is_empty(), "{:?}", host.problems());
        assert_eq!(fake.written().len(), 1);
    }
}
