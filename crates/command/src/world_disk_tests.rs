//! A machine whose work disk is below its `disk_free_min` starts no new agent
//! and is listed under Problems until it is back above its limit. A machine
//! with no limit, or not read yet, is never held.
