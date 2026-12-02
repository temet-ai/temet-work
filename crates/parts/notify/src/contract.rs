//! The contract every poster service runs: the same steps against the fake in
//! this crate and against each service in this repository.

use temet_work_core::work::block_on;

use crate::{PostError, Poster};

/// What a poster's tests supply so the contract can drive it.
pub trait Harness {
    /// A reference whose address takes posts.
    fn reachable(&mut self) -> String;

    /// The texts the address of [`Harness::reachable`] has taken so far, in
    /// order, as they were given to the poster.
    fn taken(&mut self) -> Vec<String>;

    /// A reference whose address takes no post: it answers with an error, or
    /// cannot be reached.
    fn refusing(&mut self) -> String;

    /// The address `reference` names, so the contract can check that no error
    /// repeats it.
    fn address(&self, reference: &str) -> String;

    /// The name of an environment variable the poster finds unset.
    fn unset(&self) -> String;
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

/// Runs the contract. Returns the first step that failed, in words.
pub fn check(poster: &dyn Poster, harness: &mut dyn Harness) -> Result<(), String> {
    let post = |reference: &str, text: &str| block_on(poster.post(reference, text));
    // Two posts arrive, in order, as they were given.
    let reachable = harness.reachable();
    for text in ["The Watch is on its way", "Sam Vimes took watch#12"] {
        post(&reachable, text).map_err(|e| format!("a post to {reachable} failed: {e}"))?;
    }
    ensure(
        harness.taken() == ["The Watch is on its way", "Sam Vimes took watch#12"],
        "the address did not take the two posts in order",
    )?;
    // A post the address refuses fails, to be tried again, without its address.
    let refusing = harness.refusing();
    match post(&refusing, "Nobody hears this") {
        Err(PostError::Failed(why)) => ensure(
            !why.contains(&harness.address(&refusing)),
            &format!("a failed post names its address: {why}"),
        )?,
        other => return Err(format!("a refused post gave {other:?}, not Failed")),
    }
    // A reference that cannot be read sends nothing and is not tried again.
    let unset = format!("env:{}", harness.unset());
    ensure(
        matches!(
            post(&unset, "Nobody hears this"),
            Err(PostError::Unreadable(_))
        ),
        "an unset variable was not unreadable",
    )?;
    let missing = "file:/nonexistent/temet-work/contract/hook";
    ensure(
        matches!(
            post(missing, "Nobody hears this"),
            Err(PostError::Unreadable(_))
        ),
        "a missing file was not unreadable",
    )?;
    ensure(
        matches!(
            post("https://hooks.example.com/x", "Nobody hears this"),
            Err(PostError::Unreadable(_))
        ),
        "a literal address was posted to",
    )?;
    ensure(
        harness.taken().len() == 2,
        "a refused or unreadable post reached the reachable address",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakePoster;
    use std::sync::Arc;

    struct Fake(Arc<FakePoster>);

    impl Harness for Fake {
        fn reachable(&mut self) -> String {
            "env:WATCH_HOOK".into()
        }
        fn taken(&mut self) -> Vec<String> {
            self.0
                .taken()
                .into_iter()
                .filter(|(a, _)| a == "https://hooks.example.com/watch")
                .map(|(_, t)| t)
                .collect()
        }
        fn refusing(&mut self) -> String {
            self.0.refuse("https://hooks.example.com/closed");
            "env:CLOSED_HOOK".into()
        }
        fn address(&self, reference: &str) -> String {
            match reference {
                "env:CLOSED_HOOK" => "https://hooks.example.com/closed".into(),
                _ => "https://hooks.example.com/watch".into(),
            }
        }
        fn unset(&self) -> String {
            "NOBODY_SET_THIS".into()
        }
    }

    #[test]
    fn the_fake_passes_the_contract() {
        let fake = Arc::new(FakePoster::new(|name| match name {
            "WATCH_HOOK" => Some("https://hooks.example.com/watch".into()),
            "CLOSED_HOOK" => Some("https://hooks.example.com/closed".into()),
            _ => None,
        }));
        assert_eq!(check(&*fake, &mut Fake(Arc::clone(&fake))), Ok(()));
    }
}
