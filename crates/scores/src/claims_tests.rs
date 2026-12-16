//! Several daemons on one store: each applies every event, writes the
//! rows of the streams it holds, and starts agents only for its own issues.
