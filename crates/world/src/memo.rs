//! What one read of a world works out once and uses for every row it draws.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::path::PathBuf;

use crate::World;
use crate::flow::Flow;
use crate::ids::{MachineId, ProjectId};

thread_local! {
    pub static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
}

/// The answers kept for one world, by what was asked.
pub struct Memo {
    pub world: *const World,
    pub flows: HashMap<ProjectId, Option<Flow>>,
    pub readers: HashMap<(ProjectId, MachineId), Option<PathBuf>>,
    pub sessions: HashMap<MachineId, usize>,
}

impl World {
    /// The answer for `key` kept in `table` by the pass reading this world, or `work`'s, which
    /// is then kept; with no pass on this world it is always `work`'s.
    pub(crate) fn once<K: Hash + Eq, V: Clone>(
        &self,
        table: fn(&mut Memo) -> &mut HashMap<K, V>,
        key: K,
        work: impl FnOnce() -> V,
    ) -> V {
        let kept = |m: &mut Option<Memo>| m.as_ref().is_some_and(|m| std::ptr::eq(m.world, self));
        let known = MEMO.with_borrow_mut(|m| {
            kept(m).then(|| table(m.as_mut().expect("kept")).get(&key).cloned())
        });
        match known {
            None => work(),
            Some(Some(value)) => value,
            Some(None) => {
                let value = work();
                MEMO.with_borrow_mut(|m| {
                    if kept(m) {
                        table(m.as_mut().expect("kept")).insert(key, value.clone());
                    }
                });
                value
            }
        }
    }
}
