//! What the read-only status page shows: for each project, what waits on a
//! person, each open issue with its stage and pull requests, and the issues done
//! in the last fourteen days. It names each field it shows from the [`World`].

pub use temet_work_view::public::{
    DAY_MS, DONE_FOR_MS, DoneIssue, OpenIssue, PublicProject, PublicPull, PublicView, Subject,
    Waiting, subject,
};
