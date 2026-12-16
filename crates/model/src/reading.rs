//! Whether the daemon is answering a request of a read-only run ([`crate::Request::read_only`]).
//! A part looks while it makes its answer, on the daemon's loop, and refuses there what the run
//! may not do, so the answer's own threads and futures need not know.

use std::cell::Cell;

thread_local! {
    static READ_ONLY: Cell<bool> = const { Cell::new(false) };
}

/// Puts back what was there before, also when the answer panics.
struct Before(bool);

impl Drop for Before {
    fn drop(&mut self) {
        READ_ONLY.set(self.0);
    }
}

/// Runs `answer` for a read-only run: [`read_only`] is true on this thread until it returns.
pub fn within<T>(answer: impl FnOnce() -> T) -> T {
    let _before = Before(READ_ONLY.replace(true));
    answer()
}

/// Whether what this thread is answering now is for a read-only run.
pub fn read_only() -> bool {
    READ_ONLY.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_ends_with_the_answer_and_stays_on_its_thread() {
        assert!(!read_only());
        let later = within(|| {
            assert!(read_only());
            assert!(within(read_only));
            assert!(read_only(), "the inner answer's end is not the outer one's");
            assert!(!std::thread::spawn(read_only).join().expect("joined"));
            async { read_only() }
        });
        assert!(!read_only());
        assert!(!crate::work::block_on(later), "a future run after it");
        let panicked =
            std::panic::catch_unwind(|| within(|| std::panic::resume_unwind(Box::new(()))));
        assert!(panicked.is_err() && !read_only());
    }
}
