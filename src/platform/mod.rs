//! Everything that differs between operating systems. The rest of the app
//! calls these functions and never asks which system it is on.

use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::{
    is_this_install, osu_dir_candidates, replace_file, send_to_osu, update_target, user_cfg,
    HiddenPointer, UPDATE_ASSET,
};
#[cfg(windows)]
pub use windows::{
    is_this_install, osu_dir_candidates, replace_file, send_to_osu, update_target, user_cfg,
    HiddenPointer, UPDATE_ASSET,
};

#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("osu-toolbox supports Windows and Linux");

/// Where the app keeps its own files, such as backups and settings.
pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("osu-toolbox")
}

/// Where a new file is written beside `target` before it takes its place.
pub fn staged_path(target: &Path) -> PathBuf {
    let mut staged = target.as_os_str().to_owned();
    staged.push(".new");
    PathBuf::from(staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_path_sits_beside_the_target() {
        assert_eq!(
            staged_path(Path::new("/apps/osu-toolbox.AppImage")),
            Path::new("/apps/osu-toolbox.AppImage.new")
        );
    }
}
