#!/usr/bin/env bash
# Builds osu-toolbox-x86_64.AppImage and osu-toolbox-x86_64.AppImage.zsync from
# target/release/osu-toolbox (run `cargo build --release --locked` first).
#
# Needs: curl, zsyncmake (the `zsync` package), and the C libraries the app is
# linked with (ALSA and xkbcommon). The packaging tools are downloaded once into
# $TOOLS_DIR. Output goes to $OUT_DIR (the current folder by default).
set -euo pipefail
shopt -s inherit_errexit

# Pinned tool releases, verified by sha256 (recorded on first download; the
# projects publish no checksums). Update both lines together when bumping.
LINUXDEPLOY_URL="https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20250213-2/linuxdeploy-x86_64.AppImage"
LINUXDEPLOY_SHA256="4648f278ab3ef31f819e67c30d50f462640e5365a77637d7e6f2ad9fd0b4522a"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-x86_64.AppImage"
APPIMAGETOOL_SHA256="46fdd785094c7f6e545b61afcfb0f3d98d8eab243f644b4b17698c01d06083d1"

UPDATE_INFO="gh-releases-zsync|sousalucasc|osu-toolbox|latest|osu-toolbox-x86_64.AppImage.zsync"
APPIMAGE_NAME="osu-toolbox-x86_64.AppImage"

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tools_dir="${TOOLS_DIR:-$HOME/.cache/osu-toolbox-appimage}"
out_dir="$(realpath -m "${OUT_DIR:-$PWD}")"
work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT

# The tools are AppImages themselves, so run them without needing FUSE.
export APPIMAGE_EXTRACT_AND_RUN=1
# linuxdeploy's bundled strip is too old for libraries built on newer distros
# (it fails on `.relr.dyn`), so nothing in the image is stripped.
export NO_STRIP=1

download_tool() {
    # One `local` can't use a variable it sets itself, so `file` comes after.
    local url="$1" expected_sha256="$2"
    local file="$tools_dir/$(basename "$url")"
    if [ ! -x "$file" ]; then
        mkdir -p "$tools_dir" || return 1
        curl --fail --location --silent --show-error --output "$file.part" "$url" || return 1
        if [ -n "$expected_sha256" ]; then
            echo "$expected_sha256  $file.part" | sha256sum --check --status || return 1
        else
            echo "warning: no sha256 pinned for $(basename "$url")" >&2
        fi
        chmod +x "$file.part" || return 1
        mv "$file.part" "$file" || return 1
    fi
    echo "$file"
}

find_library() {
    local name="$1" path
    # Reads all of ldconfig's output: stopping early would make it die of a
    # broken pipe, which `pipefail` turns into a silent failure of the script.
    path="$(ldconfig -p | awk -v name="$name" '!found && $1 == name && /x86-64/ { print $NF; found = 1 }')"
    if [ -z "$path" ]; then
        echo "error: $name is not installed" >&2
        exit 1
    fi
    echo "$path"
}

command -v curl > /dev/null || { echo "error: curl is not installed" >&2; exit 1; }
# The .zsync is only needed for releases, so CI requires zsyncmake and a local
# build goes on without it.
if command -v zsyncmake > /dev/null; then
    makes_zsync=true
elif [ -n "${CI:-}" ]; then
    echo "error: zsyncmake is not installed" >&2
    exit 1
else
    makes_zsync=false
    echo "warning: zsyncmake is not installed, so no .zsync will be made" >&2
fi
[ -x "$repo_root/target/release/osu-toolbox" ] || { echo "error: run cargo build --release --locked first" >&2; exit 1; }

linuxdeploy="$(download_tool "$LINUXDEPLOY_URL" "$LINUXDEPLOY_SHA256")" || exit 1
appimagetool="$(download_tool "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256")" || exit 1
alsa="$(find_library libasound.so.2)" || exit 1
xkbcommon="$(find_library libxkbcommon.so.0)" || exit 1
xkbcommon_x11="$(find_library libxkbcommon-x11.so.0)" || exit 1

# Bundles what the app links to, plus ALSA and xkbcommon, which are loaded when
# the app starts. The graphics and window system libraries must come from the
# machine running the app, so they stay out, along with glibc.
app_dir="$work_dir/AppDir"
"$linuxdeploy" \
    --appdir "$app_dir" \
    --executable "$repo_root/target/release/osu-toolbox" \
    --desktop-file "$repo_root/packaging/linux/osu-toolbox.desktop" \
    --icon-file "$repo_root/packaging/linux/osu-toolbox.png" \
    --library "$alsa" \
    --library "$xkbcommon" \
    --library "$xkbcommon_x11" \
    --exclude-library "libvulkan.so*" \
    --exclude-library "libwayland-*" \
    --exclude-library "libfontconfig.so*" \
    --exclude-library "libfreetype.so*" \
    --exclude-library "libX11.so*" \
    --exclude-library "libX11-xcb.so*" \
    --exclude-library "libxcb*" \
    --exclude-library "libXau.so*" \
    --exclude-library "libXdmcp.so*" \
    --exclude-library "libc.so*" \
    --exclude-library "libm.so*" \
    --exclude-library "libdl.so*" \
    --exclude-library "libpthread.so*" \
    --exclude-library "librt.so*" \
    --exclude-library "libgcc_s.so*"

# appimagetool writes the .zsync next to the AppImage.
mkdir -p "$out_dir"
(
    cd "$out_dir"
    ARCH=x86_64 "$appimagetool" --updateinformation "$UPDATE_INFO" "$app_dir" "$APPIMAGE_NAME"
)
if [ "$makes_zsync" = false ]; then
    echo "Built $out_dir/$APPIMAGE_NAME (no .zsync)"
    exit 0
fi
[ -f "$out_dir/$APPIMAGE_NAME.zsync" ] || { echo "error: appimagetool did not write the .zsync" >&2; exit 1; }
echo "Built $out_dir/$APPIMAGE_NAME and $out_dir/$APPIMAGE_NAME.zsync"
