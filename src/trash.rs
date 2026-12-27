//! Moves files to the trash, so they can be got back.

use std::io;
use std::path::Path;

/// Where removed files go. A trait so the real trash can be swapped, and so
/// tests don't touch it.
pub trait Trash {
    fn move_to_trash(&self, path: &Path) -> io::Result<()>;
}

/// The Recycle Bin on Windows, the freedesktop trash on Linux.
pub struct SystemTrash;

impl Trash for SystemTrash {
    fn move_to_trash(&self, path: &Path) -> io::Result<()> {
        trash::delete(path).map_err(io::Error::other)
    }
}
