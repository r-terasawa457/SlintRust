#!/usr/bin/env bash
set -euo pipefail

# Build a reproducible AppDir for apps/ui-showcase (and .AppImage if appimagetool is installed).
# Output defaults to _agents/working/dist/ (gitignored).

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

PROFILE="release-thin"
OUT_DIR="${REPO_ROOT}/_agents/working/dist"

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

APPDIR="${OUT_DIR}/ui-showcase-${PROFILE}.AppDir"
rm -rf "${APPDIR}"
mkdir -p \
  "${APPDIR}/usr/bin" \
  "${APPDIR}/usr/share/applications" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps" \
  "${APPDIR}/usr/share/doc/slintrust-ui-showcase"

install -m 0755 "${BIN_PATH}" "${APPDIR}/usr/bin/ui-showcase"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.desktop" \
  "${APPDIR}/dev.slintrust.ui-showcase.desktop"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.desktop" \
  "${APPDIR}/usr/share/applications/dev.slintrust.ui-showcase.desktop"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.svg" \
  "${APPDIR}/dev.slintrust.ui-showcase.svg"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.svg" \
  "${APPDIR}/.DirIcon"
install -m 0644 \
  "${SCRIPT_DIR}/dev.slintrust.ui-showcase.svg" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps/dev.slintrust.ui-showcase.svg"
install -m 0644 \
  "${REPO_ROOT}/LICENSE" \
  "${APPDIR}/usr/share/doc/slintrust-ui-showcase/LICENSE"

cat > "${APPDIR}/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(dirname "$(readlink -f "${0}")")"
exec "${HERE}/usr/bin/ui-showcase" "$@"
EOF
chmod 0755 "${APPDIR}/AppRun"

echo "Built AppDir: ${APPDIR}"

if command -v appimagetool >/dev/null 2>&1; then
  OUT_APPIMAGE="${OUT_DIR}/SlintRust-UI-Showcase-0.1.0-${PROFILE}-x86_64.AppImage"
  ARCH=x86_64 appimagetool "${APPDIR}" "${OUT_APPIMAGE}"
  echo "Built AppImage: ${OUT_APPIMAGE}"
else
  echo "Note: appimagetool is not installed; AppDir is ready."
  echo "To convert to AppImage: ARCH=x86_64 appimagetool \"${APPDIR}\""
fi
