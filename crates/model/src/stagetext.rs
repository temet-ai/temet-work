//! What each stage of an issue's workflow tells a session, as parts in the order the session
//! receives them, each with its source. The core reads no file: the caller gives the files.

use serde::{Deserialize, Serialize};

/// The instruction files a caller read, as (shown path, text), in the order the runtime loads them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    /// The config folder's files.
    #[serde(default)]
    pub config: Vec<(String, String)>,
    /// The work folder's files, by path from its root.
    #[serde(default)]
    pub work: Vec<(String, String)>,
}
