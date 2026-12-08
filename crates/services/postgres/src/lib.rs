//! PostgreSQL as temet-work's store (`postgres::store`): the events and the objects
//! the core keeps, in one database several daemons share. Every statement is a
//! file under `sql/` and every schema change a file under `migrations/`.

#[cfg(feature = "store")]
pub mod replay;
#[cfg(feature = "store")]
pub mod store;
