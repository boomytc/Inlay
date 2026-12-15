#!/usr/bin/env bash
# Native Rust packages: an AppImage with bundled libraries, and a system-managed deb.
set -euo pipefail
target="${1:?a Rust target triple is required}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
source release/linux/target.sh
source release/linux/baseline.env
version="$(node release/common/version.mjs)"
deb_version="${version//-/~}"
release="$root/target/$target/release"
bundle="$release/bundle"
tools="$root/target/release-tools"
stem="Inlay-$version-$platform"
workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT
appdir="$workdir/inlay.AppDir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" "$appdir/usr/share/icons/hicolor/256x256/apps"
install -m755 "$release/inlay" "$release/inlay-pty" "$appdir/usr/bin/"
install -m644 "$bundle/icons/inlay.png" "$appdir/usr/share/icons/hicolor/256x256/apps/inlay.png"
install -m644 release/linux/inlay.desktop "$appdir/usr/share/applications/inlay.desktop"
desktop-file-validate "$appdir/usr/share/applications/inlay.desktop"

sign_helper() {
  [[ -n "${INLAY_COMPONENT_KEY_HEX:-}" ]] || return 0
  mkdir -p "$1/usr/lib/inlay"
  node release/common/components.mjs sign "$target" "$1/usr/bin/inlay-pty" "$1/usr/lib/inlay/inlay-pty.sig"
}

# Keep the deb independent of AppImage's patched RPATHs and bundled libraries.
deb="$workdir/deb"
mkdir -p "$deb/DEBIAN" "$bundle/deb" "$bundle/appimage"
cp -a "$appdir/usr" "$deb/"
sign_helper "$deb"
# File manager context menus and the inlay:// link handler belong to the installed package only: the
# AppImage installs nothing.
install -m644 release/linux/inlay-url-handler.desktop "$deb/usr/share/applications/"
# The .inlay-project type; the shared-mime-info trigger updates the database.
install -Dm644 release/linux/inlay.xml "$deb/usr/share/mime/packages/inlay.xml"
install -Dm644 crates/inlay-app/assets/file-icons/project.svg \
  "$deb/usr/share/icons/hicolor/scalable/mimetypes/application-x-inlay-project.svg"
desktop-file-validate "$deb/usr/share/applications/inlay-url-handler.desktop"
install -Dm644 release/linux/file-manager/inlay-open-file.desktop release/linux/file-manager/inlay-open-folder.desktop \
  -t "$deb/usr/share/kio/servicemenus"
install -Dm644 release/linux/file-manager/*.nemo_action -t "$deb/usr/share/nemo/actions"
cat > "$deb/DEBIAN/control" <<EOF
Package: inlay
Version: $deb_version
Section: editors
Priority: optional
Architecture: $deb_arch
Maintainer: Inlay <86564708+boomytc@users.noreply.github.com>
Homepage: https://inlay.si
Depends: libc6 (>= $GLIBC_FLOOR), libgcc-s1, fontconfig, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrandr2, libwayland-client0
Recommends: fonts-dejavu-core
Description: A lighter, faster desktop code editor
 A native Rust editor with its own rendering engine, Git integration and terminal.
EOF
dpkg-deb --root-owner-group --build "$deb" "$bundle/deb/$stem.deb"

APPIMAGE_EXTRACT_AND_RUN=1 "$tools/linuxdeploy.AppImage" --appimage-extract-and-run \
  --appdir "$appdir" --executable "$appdir/usr/bin/inlay" --executable "$appdir/usr/bin/inlay-pty" \
  --desktop-file "$appdir/usr/share/applications/inlay.desktop" \
  --icon-file "$appdir/usr/share/icons/hicolor/256x256/apps/inlay.png" \
  --exclude-library 'libwayland-*' 2>&1 | tee "${LINUXDEPLOY_DEBUG_LOG:-$workdir/linuxdeploy.log}"
sign_helper "$appdir"
rm -f "$appdir/AppRun"
install -m755 release/linux/AppRun "$appdir/AppRun"
# The architecture of the AppImage is named rather than inferred from the files in the AppDir.
ARCH="$machine" APPIMAGE_EXTRACT_AND_RUN=1 "$tools/appimagetool.AppImage" --appimage-extract-and-run \
  --runtime-file "$tools/runtime" "$appdir" "$bundle/appimage/$stem.AppImage"
