//! The stream each event belongs to: an issue, a project, or the global
//! stream for what is under neither. A store numbers each stream's events in
//! order, and a daemon writes a stream only while it holds the claim covering it.

pub use temet_work_model::stream::Stream;
