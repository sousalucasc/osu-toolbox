//! Shows the picture in the window. Each system does it in its own way, with
//! the same functions, so the painter never asks which one it is on.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::Presenter;
#[cfg(windows)]
pub use self::windows::Presenter;
