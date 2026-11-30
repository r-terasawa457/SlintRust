#!/usr/bin/env bash
set -euo pipefail

# Build a reproducible Debian/Ubuntu (.deb) package for apps/ui-showcase using system dpkg-deb.
# Output defaults to _agents/working/dist/ (gitignored).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

PROFILE="release-thin"
OUT_DIR="${REPO_ROOT}/_agents/working/dist"
PKG_NAME="slintrust-ui-showcase"
PKG_VERSION="0.1.0"
ARCH="amd64"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile)
      PROFILE="$2"
      shift 2
      ;;
    --out-dir)
      OUT_DIR="$2"
      shift 2
      ;;
    *)
      echo "Unknown option: $1" >&2
      echo "Usage: $0 [--profile release-thin|release-small] [--out-dir <dir>]" >&2
      exit 1
      ;;
  esac
done

BIN_PATH="${REPO_ROOT}/target/${PROFILE}/ui-showcase"
if [[ ! -x "${BIN_PATH}" ]]; then
  echo "Binary not found: ${BIN_PATH}" >&2
  echo "Build it first with: cargo build --profile ${PROFILE} -p ui-showcase" >&2
  exit 1
fi

mkdir -p "${OUT_DIR}"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR}"' EXIT

mkdir -p \
  "${STAGE_DIR}/DEBIAN" \
  "${STAGE_DIR}/usr/bin" \
  "${STAGE_DIR}/usr/share/applications" \
  "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps" \
  "${STAGE_DIR}/usr/share/doc/${PKG_NAME}"
chmod 0755 "${STAGE_DIR}" "${STAGE_DIR}/DEBIAN"
find "${STAGE_DIR}/usr" -type d -exec chmod 0755 {} +

install -m 0755 "${BIN_PATH}" "${STAGE_DIR}/usr/bin/ui-showcase"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.desktop" \
  "${STAGE_DIR}/usr/share/applications/dev.slintrust.ui-showcase.desktop"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.svg" \
  "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps/dev.slintrust.ui-showcase.svg"

cat > "${STAGE_DIR}/usr/share/doc/${PKG_NAME}/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: SlintRust
Source: https://github.com/r-terasawa457/SlintRust

Files: *
Copyright: 2026 SlintRust Contributors
License: MIT
 Permission is hereby granted, free of charge, to any person obtaining a copy
 of this software and associated documentation files (the "Software"), to deal
 in the Software without restriction, including without limitation the rights
 to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 copies of the Software, and to permit persons to whom the Software is
 furnished to do so, subject to the following conditions:
 .
 The above copyright notice and this permission notice shall be included in all
 copies or substantial portions of the Software.
 .
 THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 SOFTWARE.

Comment: Third-party Slint Framework Notice
 This binary links against the Slint UI framework (https://slint.dev/),
 which is dual/triple-licensed under GNU GPLv3, the Slint Royalty-Free
 Desktop/Mobile/Web License (attribution displayed via AboutSlint inside the
 application), and a Commercial License.
EOF
chmod 0644 "${STAGE_DIR}/usr/share/doc/${PKG_NAME}/copyright"

INSTALLED_SIZE="$(du -sk "${STAGE_DIR}/usr" | awk '{print $1}')"

cat > "${STAGE_DIR}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${PKG_VERSION}
Section: devel
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Depends: libc6, libfontconfig1, libgcc-s1, libxkbcommon0, libwayland-client0 | libx11-6, libegl1 | libgl1 | libvulkan1
Recommends: xdg-desktop-portal
Maintainer: SlintRust Contributors <https://github.com/r-terasawa457/SlintRust>
Homepage: https://github.com/r-terasawa457/SlintRust
Description: Slint 1.19 + Rust practical desktop UI showcase
 Reusable desktop UI component kit and 7-section workspace showcase built with
 Slint 1.19 and Rust, featuring 10k DataGrid, 10k TreeView, 100k LogViewer,
 Command Palette, Drag & Drop Kanban, and Wayland/X11 integration.
EOF
chmod 0644 "${STAGE_DIR}/DEBIAN/control"

OUT_DEB="${OUT_DIR}/${PKG_NAME}_${PKG_VERSION}_${PROFILE}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "${STAGE_DIR}" "${OUT_DEB}"
echo "Built Debian package: ${OUT_DEB}"
