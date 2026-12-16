//! The loop's state as data for a front end and `status --json`. Times are milliseconds since
//! 1970, dates `YYYY-MM-DD`. Left out: agents' secret digests and limit marks, folder paths, a
//! plan's settings and repositories, the fix list, settings, rules and the waiting list.

pub use temet_work_model::view::{ReadFailure, StageWord, StateWord, TrackerState, Wait, WaitKind};

use crate::model;
use crate::world::World;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopState {
    #[default]
    None,
    Going,
    At,
    Past,
    #[serde(other)]
    Unknown,
}

/// An open dependency and its loop stage, absent until synced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub id: String,
    pub stage: Option<StageWord>,
}

/// `line` with each work folder's path in it written as `folder ID`. A path that
/// is a bare name, such as `work`, is a word like any other, so it is replaced
/// only where a part says it cannot trust it.
pub fn without_paths(world: &World, line: &str) -> String {
    if !line.contains('/') && !line.contains("cannot trust ") {
        return line.to_string();
    }
    let mut folders: Vec<(&model::Folder, &str)> = world
        .folders
        .values()
        .flat_map(|f| {
            [
                Some((f, f.path.as_str())),
                f.work.as_deref().map(|w| (f, w)),
            ]
        })
        .flatten()
        .collect();
    folders.sort_by_key(|(_, p)| std::cmp::Reverse(p.len()));
    let mut line = line.to_string();
    for (f, shown) in folders {
        let named = format!("folder {}", f.id);
        let path = shown.trim_end_matches('/');
        if path.contains('/') {
            line = line.replace(path, &named);
        } else {
            for after in [":", " on "] {
                line = line.replace(
                    &format!("cannot trust {}{after}", shown),
                    &format!("cannot trust {named}{after}"),
                );
            }
        }
    }
    line
}
