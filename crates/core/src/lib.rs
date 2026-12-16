//! What works on temet-work's world from outside it: commands, views, scores and the host. It
//! gives the names of the model and the world under its own paths. It does no I/O, names no
//! tool or service, and holds no UI type.

pub use temet_work_world::{Part, Reported, World};

pub use temet_work_model::{
    AfterLoad, Answer, At, Batch, Changes, Claims, Command, Digest, Due, Effect, Event, Fact,
    IssueText, Loaded, Note, Object, ObjectKey, Outcome, Stream, Verdict, Wake, Work,
};

pub mod accounts;
pub mod activity;
pub mod admission;
pub mod after_merge;
mod assign;
pub mod brief;
pub mod capacity;
pub mod cases;
pub mod claims;
pub mod closed;
pub mod command;
pub mod corpus;
pub mod disk;
pub mod effect;
pub mod event;
pub mod experiment;
pub mod files;
pub mod finding;
mod fit;
pub mod flow;
pub mod follow;
pub mod handover;
pub mod health;
pub mod here;
pub mod history;
pub mod host;
pub use temet_work_model::ids;
pub mod investigation;
pub mod launch;
pub mod leases;
pub use temet_work_model::lifecycle;
pub mod limit;
pub mod links;
pub mod list;
pub mod listing;
pub mod machine;
mod memo;
pub mod merge_check;
pub mod milestone_run;
pub mod model;
mod moves;
pub mod notes;
pub mod notice;
pub mod objects;
pub mod offering;
pub mod outage;
mod outcome;
pub mod pane;
pub mod placement;
pub mod plans;
pub use temet_work_model::project_reads;
pub mod prompt;
pub mod public;
pub mod question;
pub mod quota;
pub mod reading;
pub mod records;
pub mod redact;
pub mod refine;
pub mod replay;
pub mod reply;
pub mod repository_change;
pub mod review_requests;
pub mod runs;
pub mod schedule;
pub mod schedule_issue;
pub mod schedule_milestone;
pub mod schedule_report;
pub mod schedule_run;
pub mod scores;
pub mod search;
mod selection;
pub mod sender;
pub mod settings;
mod setup;
pub mod socket;
pub mod stage_check;
pub mod stage_run;
pub mod stagecheck;
pub mod stagetext;
pub mod starts;
pub mod steps;
pub mod stream;
pub mod summary;
pub mod tell;
pub mod tests_changed;
pub mod text;
pub mod tidy;
pub mod transcript;
pub mod trend;
pub mod trial;
pub mod unheld;
pub mod used;
pub mod variants;
pub mod version;
#[cfg(test)]
mod version_tests;
pub mod view;
pub mod warm;
#[cfg(test)]
mod warm_tests;
pub use temet_work_model::wire;
pub mod work;
pub mod work_health;
pub mod workflow;
pub mod world;
pub mod write;
pub use command::{Commands, Request};
pub use host::{Host, Performed};
pub use public::PublicView;
pub use reply::Reply;
pub use sender::{Peer, Sender};
pub use view::View;

pub mod role_choice;

#[cfg(test)]
#[test]
fn editable_workflow_reaches_only_the_followed_issue_detail() {
    follow::tests::editable_workflow_reaches_only_the_followed_issue_detail();
}
