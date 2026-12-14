//! GitLab as a code host and as a tracker, through `glab`.

pub mod glab;

#[cfg(any(feature = "codehost", feature = "tracker"))]
mod notes;

#[cfg(feature = "codehost")]
pub mod codehost;
#[cfg(feature = "tracker")]
pub mod tracker;

#[cfg(any(
    all(test, any(feature = "codehost", feature = "tracker")),
    feature = "fixture"
))]
pub mod fixture;
