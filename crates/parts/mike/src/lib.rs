//! The mike part: each note an agent records in its session
//! ([`Effect::Noted`]) is written to mike as a session note on that session,
//! through the part's [`SessionNotes`] service, so mike's own readers find it
//! beside the session's turns. Without a service, as when mike's address is not
//! configured, the part does nothing. A write runs as work away from the loop;
//! one that fails is not tried again, and the part's problem line says so until
//! a later write succeeds.

use std::sync::{Arc, Mutex, PoisonError};

use temet_work_core::model::Note as Written;
use temet_work_core::{Effect, Event, Note, Outcome, Part, Work, World};

/// A service that keeps notes on a session.
pub trait SessionNotes: Send + Sync {
    /// Writes `note` on the session `session`. It blocks, and ends in a
    /// bounded time.
    fn write(&self, session: &str, note: &Written) -> Result<(), String>;

    /// Records `text` as a lesson for `project` and gives mike's id for it. It
    /// blocks, and ends in a bounded time. A service that keeps no lessons
    /// refuses.
    fn lesson(&self, _text: &str, _project: &str) -> Result<String, String> {
        Err("this mike service keeps no lessons".into())
    }

    /// Deletes the lesson mike gave `lesson` as its id.
    fn forget(&self, _lesson: &str) -> Result<(), String> {
        Err("this mike service keeps no lessons".into())
    }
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

/// What sending a lesson brought back, for the variant it is of.
struct Taught(temet_work_core::ids::VariantId, Result<String, String>);

/// What deleting a lesson brought back.
struct Forgot(Result<(), String>);

impl Part for Mike {
    fn id(&self) -> &'static str {
        "mike"
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::Lesson { variant, text } => {
                let id = *variant;
                let Some(notes) = self.notes.clone() else {
                    return Outcome::Done {
                        events: vec![Event::VariantLessonFailed {
                            id,
                            reason: "no mike service is configured".into(),
                        }],
                        effects: vec![],
                    };
                };
                let project = world
                    .variants
                    .get(&id)
                    .and_then(|v| world.groups.get(&v.group))
                    .and_then(|g| world.group_repos(g).into_iter().next())
                    .map_or_else(String::new, |p| {
                        world
                            .readers_folder(&p)
                            .map_or_else(|| p.to_string(), |f| f.display().to_string())
                    });
                let text = text.clone();
                return Outcome::later(Work::blocking_or(
                    move || Taught(id, notes.lesson(&text, &project)),
                    move |why| Taught(id, Err(why)),
                ));
            }
            Effect::ForgetLesson { lesson, .. } => {
                let Some(notes) = self.notes.clone() else {
                    return Outcome::NotMine;
                };
                let lesson = lesson.clone();
                return Outcome::later(Work::blocking_or(
                    move || Forgot(notes.forget(&lesson)),
                    |why| Forgot(Err(why)),
                ));
            }
            _ => {}
        }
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
        let note = match note.downcast::<Taught>() {
            Ok(taught) => {
                let Taught(id, result) = *taught;
                let event = match result {
                    Ok(lesson) => Event::VariantLessonSent { id, lesson },
                    Err(reason) => Event::VariantLessonFailed { id, reason },
                };
                return Outcome::Done {
                    events: vec![event],
                    effects: vec![],
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<Forgot>() {
            Ok(forgot) => {
                self.failed = forgot
                    .0
                    .err()
                    .map(|why| format!("a withdrawn lesson was not deleted in mike: {why}"));
                return Outcome::done();
            }
            Err(note) => note,
        };
        if let Ok(wrote) = note.downcast::<Wrote>() {
            self.failed = wrote.0.err();
        }
        Outcome::done()
    }

    fn problem(&self) -> Option<String> {
        self.failed.as_ref().map(|why| {
            if why.starts_with("a withdrawn lesson") {
                why.clone()
            } else {
                format!("the last note was not written to mike: {why}")
            }
        })
    }
}

/// A [`SessionNotes`] that keeps what it is given, for tests: each session
/// with the note written on it, and a failure to give instead when set.
#[derive(Clone, Default)]
pub struct FakeNotes {
    written: Arc<Mutex<Vec<(String, Written)>>>,
    fails: Arc<Mutex<Option<String>>>,
    lessons: Arc<Mutex<Vec<(String, String)>>>,
    forgotten: Arc<Mutex<Vec<String>>>,
}

impl FakeNotes {
    /// What was written, oldest first.
    pub fn written(&self) -> Vec<(String, Written)> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The lessons sent, each with its id and its text.
    pub fn lessons(&self) -> Vec<(String, String)> {
        self.lessons
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The ids of the lessons deleted.
    pub fn forgotten(&self) -> Vec<String> {
        self.forgotten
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
    fn lesson(&self, text: &str, _project: &str) -> Result<String, String> {
        if let Some(why) = self
            .fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Err(why);
        }
        let mut lessons = self.lessons.lock().unwrap_or_else(PoisonError::into_inner);
        let id = (lessons.len() + 1).to_string();
        lessons.push((id.clone(), text.to_string()));
        Ok(id)
    }

    fn forget(&self, lesson: &str) -> Result<(), String> {
        self.forgotten
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(lesson.to_string());
        Ok(())
    }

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

    /// A world with a group, an analyst's variant that is a lesson, and nothing else.
    fn lesson_world() -> World {
        use temet_work_core::eval::{Offer, OfferKind};
        use temet_work_core::ids::{AgentId, GroupId, MilestoneId, ProjectId};
        use temet_work_core::model::Step;
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: vec![],
            milestones: vec![MilestoneId::new("First")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(vec![Step::Analyse]),
            agents: Default::default(),
        });
        w.apply(&Event::CaseFiled {
            case: temet_work_core::ids::CaseId::new("w1"),
            issue: IssueId::new("ankh", "1"),
            set: temet_work_core::eval::CaseSet::Working,
        });
        w.apply(&Event::AnalysisStarted {
            group: GroupId::new("watch"),
            agent: AgentId::new("analyst-1"),
            trigger: temet_work_core::eval::Trigger::Weekly,
            score_group: "review:v1:deep".into(),
            at_ms: 1,
        });
        w.apply(&Event::AgentStarted {
            agent: AgentId::new("analyst-1"),
            group: GroupId::new("watch"),
            role: temet_work_core::model::Role::Analyst,
            issue: None,
            machine: temet_work_core::ids::MachineId::new("local"),
            folder: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        let offer = Offer {
            stage: Step::Review,
            pattern: "a settled point is raised again".into(),
            kind: OfferKind::Lesson {
                text: "Do not raise a point the plan settled.".into(),
            },
            expects_fix: vec![temet_work_core::ids::CaseId::new("w1")],
            expects_break: vec![],
        };
        let event = w
            .offer_variant(Some(&AgentId::new("analyst-1")), &offer)
            .expect("accepted");
        w.apply_at(2, &event);
        w
    }

    #[test]
    fn a_lesson_is_posted_to_the_fake_mike_and_fails_without_a_service() {
        let fake = FakeNotes::default();
        let mut host = Host::new(lesson_world(), vec![Box::new(Mike::with(Arc::new(fake.clone())))]);
        // The offer's effect, as the daemon carries it out when it logs the offer.
        host.perform(
            4,
            &Effect::Lesson {
                variant: temet_work_core::ids::VariantId(1),
                text: "Do not raise a point the plan settled.".into(),
            },
        )
        .expect("performed");
        host.advance(5).expect("advanced");
        assert_eq!(
            fake.lessons(),
            [("1".to_string(), "Do not raise a point the plan settled.".to_string())]
        );
        assert_eq!(
            host.world().variants[&temet_work_core::ids::VariantId(1)].lesson.as_deref(),
            Some("1")
        );
        // With no service the variant is lost at once, with the reason.
        let mut bare = Host::new(lesson_world(), vec![Box::new(Mike::default())]);
        bare.perform(
            4,
            &Effect::Lesson {
                variant: temet_work_core::ids::VariantId(1),
                text: "x".into(),
            },
        )
        .expect("performed");
        let v = &bare.world().variants[&temet_work_core::ids::VariantId(1)];
        assert!(matches!(v.state, temet_work_core::eval::VariantState::Lost(_)), "{v:?}");
    }

    #[test]
    fn a_withdrawn_lesson_is_forgotten_in_mike() {
        let fake = FakeNotes::default();
        let mut host = Host::new(lesson_world(), vec![Box::new(Mike::with(Arc::new(fake.clone())))]);
        host.perform(
            3,
            &Effect::Lesson {
                variant: temet_work_core::ids::VariantId(1),
                text: "Do not raise a point the plan settled.".into(),
            },
        )
        .expect("performed");
        host.advance(4).expect("advanced");
        let overturn = host
            .world()
            .overturn_variant(
                None,
                temet_work_core::ids::VariantId(1),
                temet_work_core::eval::VariantGate::Offer,
                "not worth it",
            )
            .expect("a person may");
        host.handle(5, overturn).expect("handled");
        host.advance(6).expect("advanced");
        assert_eq!(fake.forgotten(), ["1"]);
    }
}
