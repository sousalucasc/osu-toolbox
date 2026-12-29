//! Puts the app icon into the Windows exe, so Explorer and the taskbar show it.
//! Other systems get their icon from packaging (the AppImage's .desktop file).

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/osu-toolbox.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }
}

#[cfg(windows)]
fn embed_windows_icon() {
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("packaging/windows/osu-toolbox.ico");
    resource.compile().expect("couldn't embed the Windows icon");
}

/// winresource only builds on Windows, which is where the exe is built (CI's
/// windows-latest), so building for Windows from another system skips the icon.
#[cfg(not(windows))]
fn embed_windows_icon() {}
