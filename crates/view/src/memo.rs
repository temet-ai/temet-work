//! What one read of a world works out once and uses for every row it draws.

use temet_work_world::memo::{MEMO, Memo};

use std::collections::HashMap;
use std::marker::PhantomData;

use crate::World;

/// Keeps answers about one borrowed world until it is dropped, then puts back what was kept
/// before. The borrow stops the world from changing meanwhile.
pub(crate) struct ReadPass<'a> {
    before: Option<Memo>,
    world: PhantomData<&'a World>,
}

impl<'a> ReadPass<'a> {
    pub(crate) fn begin(world: &'a World) -> Self {
        Self {
            before: MEMO.replace(Some(Memo {
                world,
                flows: HashMap::new(),
                readers: HashMap::new(),
                sessions: HashMap::new(),
            })),
            world: PhantomData,
        }
    }
}

impl Drop for ReadPass<'_> {
    fn drop(&mut self) {
        MEMO.set(self.before.take());
    }
}
