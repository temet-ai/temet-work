//! GitLab as a code host, through `glab`.

#[cfg(feature = "codehost")]
pub mod codehost;

#[cfg(any(all(test, feature = "codehost"), feature = "fixture"))]
pub mod fixture;
