//! Agents whose turn ended on a usage limit. The daemon keeps no limit of its
//! own: it sends such an agent `continue` after a wait that grows with each turn
//! in a row that ends on a limit ([`wait_ms`]).

pub use temet_work_model::limit::wait_ms;
