//! Versions of shared records and the guards clients send with edits.

use crate::World;
use crate::model::Role;
use crate::settings::{self, Scope};
use crate::write::Write;
pub use temet_work_model::version::{
    Guard, MirrorKey, MirrorObject, Refusal, Target, Version, mirror_key, mirror_mark,
    same_repository, token,
};

impl World {
    pub(crate) fn advance_mirror(&mut self, repo: &str, write: &Write) -> u64 {
        MirrorObject::edited(write).map_or(0, |object| {
            let revision = self
                .mirror_revisions
                .entry(mirror_key(repo, object))
                .or_default();
            *revision += 1;
            *revision
        })
    }

    pub(crate) fn finish_mirror(&mut self, id: &str) {
        if let Some(record) = self
            .writes
            .get(id)
            .filter(|record| record.progress == crate::write::Progress::Pending)
            && let Some(object) = MirrorObject::edited(&record.write)
        {
            *self
                .mirror_revisions
                .entry(mirror_key(&record.repo, object))
                .or_default() += 1;
        }
    }

    /// The displayed version of a setting at its resolved storage key.
    pub fn setting_version(&self, scope: &Scope, role: Option<Role>, key: &str) -> Version {
        let id = (scope.clone(), role, key.to_string());
        let revision = self.setting_revisions.get(&id).copied().unwrap_or(0);
        let fallback = (role.is_none()
            && matches!(scope, Scope::Task(_))
            && settings::for_author(key))
        .then(|| {
            let author = (scope.clone(), Some(Role::Author), key.to_string());
            self.setting_revisions.get(&author).copied().unwrap_or(0)
        });
        token(&(id, revision, fallback))
    }
}

impl World {
    /// The currently bound storage key of a setting, including plain model.
    pub fn setting_binding(&self, scope: &Scope, role: Option<Role>, key: &str) -> String {
        match scope {
            Scope::Task(issue) if key == "model" => self
                .task_runtime(issue, role)
                .map_or_else(|| key.to_string(), |runtime| format!("model.{runtime}")),
            _ => self.bound_key(key),
        }
    }
}
