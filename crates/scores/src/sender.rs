//! Who sent a request, and whether the daemon takes the sender at its word: an
//! agent by its secret ([`SECRET_VAR`](crate::launch::SECRET_VAR)), of which the log
//! keeps and the core compares only the SHA-256 digest, and a person by [`PERSON_VAR`].

pub use temet_work_command::sender::{Peer, Sender, admit, discusses};

pub use temet_work_model::sender::Digest;
