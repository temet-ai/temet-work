//! Parts on a host with their outside service faked: the mirror, the notices to a webhook and
//! the stage check.

mod each;

#[path = "fake_services/mirror.rs"]
mod mirror;
#[path = "fake_services/notify.rs"]
mod notify;
#[path = "fake_services/stage_check.rs"]
mod stage_check;
