//! A folder of a test's own, for its Unix sockets or for files it need not keep on disk.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// A new folder with a random name, open to its owner only, removed when dropped. A socket
/// path in it fits macOS's 104 bytes in any checkout.
pub struct ShortDir(PathBuf);

impl ShortDir {
    /// A folder in /tmp.
    pub fn new() -> Self {
        Self::within(Path::new("/tmp")).unwrap_or_else(|e| panic!("a folder in /tmp: {e}"))
    }

    /// A folder in memory (`/dev/shm`) where one can be made there, else in /tmp, by a path
    /// with no symbolic link. Programs may not run from it.
    pub fn in_memory() -> Self {
        Self::within(Path::new("/dev/shm")).unwrap_or_else(|_| {
            let tmp = std::fs::canonicalize("/tmp").expect("/tmp");
            Self::within(&tmp).unwrap_or_else(|e| panic!("a folder in /tmp: {e}"))
        })
    }

    /// Makes the folder in `base`, with a name no other test or program can know first.
    fn within(base: &Path) -> std::io::Result<Self> {
        use std::hash::{BuildHasher, RandomState};
        use std::os::unix::fs::DirBuilderExt;
        loop {
            let n = RandomState::new().hash_one(std::time::SystemTime::now());
            let dir = base.join(format!("temet-work-{n:016x}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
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
