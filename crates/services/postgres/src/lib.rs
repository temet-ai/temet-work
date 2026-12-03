//! PostgreSQL as temet-work's store: the events and the objects the core keeps,
//! in one database that several daemons share. It serves the store part
//! (`postgres::store`). This is the only crate that may depend on a database
//! driver or hold SQL: every statement is a named file under `sql/`, every
//! schema change a file under `migrations/`.

#[cfg(feature = "store")]
pub mod store;
