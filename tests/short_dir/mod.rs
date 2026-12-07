//! A folder of a test's own in /tmp, for its Unix sockets.

use std::path::{Path, PathBuf};

/// A new folder in /tmp with a random name, open to its owner only, removed when dropped,
/// so a socket path in it fits macOS's 104 bytes in any checkout.
pub struct ShortDir(PathBuf);

impl ShortDir {
    /// Makes the folder, with a name no other test or program can know first.
    pub fn new() -> Self {
        use std::hash::{BuildHasher, RandomState};
        use std::os::unix::fs::DirBuilderExt;
        loop {
            let n = RandomState::new().hash_one(std::time::SystemTime::now());
            let dir = PathBuf::from(format!("/tmp/temet-work-{n:016x}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("a folder in /tmp: {e}"),
            }
        }
    }

    /// Where the folder is.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl std::ops::Deref for ShortDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ShortDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Default for ShortDir {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ShortDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
