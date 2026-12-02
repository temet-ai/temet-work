//! An incoming webhook, such as a Slack channel's: one HTTP POST of a JSON
//! body `{"text": ...}` to an address that carries its own key. It serves the
//! notify part (`webhook::notify`).

#[cfg(feature = "notify")]
pub mod notify;
