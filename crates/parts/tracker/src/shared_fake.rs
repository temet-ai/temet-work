//! A fake tracker that several parts and a test reach at once.

use super::*;

/// A tracker that a test shares with the part, and counts the lists of.
#[derive(Clone)]
pub struct SharedTracker(Arc<Mutex<FakeTracker>>, Arc<Mutex<Lists>>);

#[derive(Default)]
pub struct Lists {
    pub issues: usize,
    /// The next lists of issues and of milestones that fail.
    pub fail_issues: bool,
    pub fail_milestones: bool,
    pub recent_offered: bool,
}

impl SharedTracker {
    pub fn new(fake: FakeTracker) -> Self {
        Self(Arc::new(Mutex::new(fake)), Arc::default())
    }
    /// Reads or changes the tracker behind it.
    pub fn look<T>(&self, f: impl FnOnce(&mut FakeTracker) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
    pub fn lists<T>(&self, f: impl FnOnce(&mut Lists) -> T) -> T {
        f(&mut self.1.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl BlockingTracker for SharedTracker {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        let fail = self.lists(|l| {
            l.issues += 1;
            std::mem::take(&mut l.fail_issues)
        });
        if fail {
            return Err(TrackerError::Other("the clacks is down".into()));
        }
        self.look(|t| BlockingTracker::issues(t, project))
    }
    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        if self.lists(|l| std::mem::take(&mut l.fail_milestones)) {
            return Err(TrackerError::Other("the clacks broke".into()));
        }
        self.look(|t| BlockingTracker::milestones(t, project))
    }
    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        self.look(|t| BlockingTracker::closed(t, project, key))
    }
    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        self.look(|t| BlockingTracker::comment(t, project, key, text))
    }
    fn address(&self, _: &str) -> Option<String> {
        None
    }
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.look(|t| BlockingTracker::reopen(t, project, key))
    }
    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        self.look(|t| BlockingTracker::retitle(t, project, key, title))
    }
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.look(|t| BlockingTracker::close(t, project, key))
    }
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        self.look(|t| BlockingTracker::create(t, project, title, body, milestone))
    }
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        self.look(|t| BlockingTracker::open(t, project, draft))
    }
    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        if !self.lists(|l| l.recent_offered) {
            return Err(TrackerError::NotOffered("recent".into()));
        }
        self.look(|t| BlockingTracker::recent(t, project, since_ms))
    }
}
