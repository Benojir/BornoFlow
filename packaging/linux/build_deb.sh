#!/usr/bin/env bash
set -euo pipefail

# BornoFlow Linux .deb Package Builder
# Produces: dist/bornoflow_1.0.1_amd64.deb

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
VERSION="1.0.1"
ARCH="amd64"
PKG_NAME="bornoflow"
DIST_DIR="${REPO_ROOT}/dist"
STAGE_DIR="${DIST_DIR}/staging/${PKG_NAME}_${VERSION}_${ARCH}"
OUT_DEB="${DIST_DIR}/${PKG_NAME}_${VERSION}_${ARCH}.deb"

INSTALL_DIR="/usr/local/share/bornoflow"
LIBEXEC_PATH="/usr/local/libexec/ibus-engine-bornoflow"
SETUP_PATH="/usr/local/libexec/bornoflow-settings"
ICON_PATH="/usr/share/icons/hicolor/256x256/apps/bornoflow.png"
ICON_PATH_64="/usr/share/icons/hicolor/64x64/apps/bornoflow.png"
XML_PATH="/usr/share/ibus/component/bornoflow.xml"

echo "=== Building ${PKG_NAME}_${VERSION}_${ARCH}.deb ==="

if ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "[error] dpkg-deb not found. Run this script on Ubuntu / Debian / Zorin OS."
    exit 1
fi

DAEMON_BIN="${REPO_ROOT}/core-engine/target/release/borno-daemon"
if [[ ! -x "${DAEMON_BIN}" ]]; then
    if ! command -v cargo >/dev/null 2>&1; then
        echo "[error] borno-daemon binary missing and 'cargo' not installed."
        exit 1
    fi
    echo "[build] Building borno-daemon (--release)..."
    (cd "${REPO_ROOT}/core-engine" && cargo build --release --bin borno-daemon)
fi

BASE_DB="${REPO_ROOT}/assets/dict/borno_base.db"
if [[ ! -f "${BASE_DB}" ]]; then
    echo "[error] Missing ${BASE_DB}. Run data-pipeline first."
    exit 1
fi

rm -rf "${STAGE_DIR}"
mkdir -p \
    "${STAGE_DIR}/DEBIAN" \
    "${STAGE_DIR}${INSTALL_DIR}" \
    "${STAGE_DIR}/usr/local/libexec" \
    "${STAGE_DIR}/usr/share/ibus/component" \
    "${STAGE_DIR}/usr/share/icons/hicolor/256x256/apps" \
    "${STAGE_DIR}/usr/share/icons/hicolor/64x64/apps" \
    "${STAGE_DIR}/usr/share/doc/${PKG_NAME}"

# Copy engine binary, linguistic database, Python IBus engine, and settings GUI.
install -m 0755 "${DAEMON_BIN}" "${STAGE_DIR}${INSTALL_DIR}/borno-daemon"
install -m 0644 "${BASE_DB}" "${STAGE_DIR}${INSTALL_DIR}/borno_base.db"
install -m 0644 "${REPO_ROOT}/platform-linux/daemon_client.py" "${STAGE_DIR}${INSTALL_DIR}/daemon_client.py"
install -m 0644 "${REPO_ROOT}/platform-linux/input_controller.py" "${STAGE_DIR}${INSTALL_DIR}/input_controller.py"
install -m 0755 "${REPO_ROOT}/platform-linux/ibus_engine.py" "${STAGE_DIR}${INSTALL_DIR}/ibus_engine.py"
install -m 0755 "${REPO_ROOT}/platform-linux/bornoflow_settings.py" "${STAGE_DIR}${INSTALL_DIR}/bornoflow_settings.py"

if [[ -f "${REPO_ROOT}/assets/icons/bornoflow_256.png" ]]; then
    install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_256.png" "${STAGE_DIR}${INSTALL_DIR}/bornoflow.png"
    install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_256.png" "${STAGE_DIR}${ICON_PATH}"
fi
if [[ -f "${REPO_ROOT}/assets/icons/bornoflow_64.png" ]]; then
    install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_64.png" "${STAGE_DIR}${ICON_PATH_64}"
fi
if [[ -f "${REPO_ROOT}/LICENSE" ]]; then
    install -m 0644 "${REPO_ROOT}/LICENSE" "${STAGE_DIR}/usr/share/doc/${PKG_NAME}/copyright"
fi

# Launcher wrappers.
cat > "${STAGE_DIR}${LIBEXEC_PATH}" <<EOF
#!/usr/bin/env bash
exec python3 "${INSTALL_DIR}/ibus_engine.py" "\$@"
EOF
chmod 0755 "${STAGE_DIR}${LIBEXEC_PATH}"

cat > "${STAGE_DIR}${SETUP_PATH}" <<EOF
#!/usr/bin/env bash
exec python3 "${INSTALL_DIR}/bornoflow_settings.py" "\$@"
EOF
chmod 0755 "${STAGE_DIR}${SETUP_PATH}"

# IBus component XML.
sed -e "s|@EXEC_PATH@|${LIBEXEC_PATH}|g" \
    -e "s|@SETUP_PATH@|${SETUP_PATH}|g" \
    -e "s|@ICON_PATH@|${ICON_PATH}|g" \
    -e "s|@VERSION@|${VERSION}|g" \
    "${REPO_ROOT}/platform-linux/bornoflow.xml.in" > "${STAGE_DIR}${XML_PATH}"
chmod 0644 "${STAGE_DIR}${XML_PATH}"

# DEBIAN/control
cat > "${STAGE_DIR}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Maintainer: Benojir <https://github.com/Benojir>
Homepage: https://github.com/Benojir/BornoFlow
Depends: ibus, python3, python3-gi, gir1.2-ibus-1.0, gir1.2-gtk-3.0
Description: BornoFlow - Smart Offline Bengali Keyboard (IBus)
 Combines Avro simplicity with Gboard-style intelligence: 120k+ English
 loanwords, no-Shift Banglish, dynamic Bengali suffixes, typo tolerance,
 next-word predictions, snippets, offline emojis, and Bengali numerals.
EOF

# DEBIAN/postinst
cat > "${STAGE_DIR}/DEBIAN/postinst" <<'EOF'
#!/usr/bin/env bash
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
echo ""
echo "BornoFlow installed! Run 'ibus restart' (or log out and back in), then enable:"
echo "  Settings -> Keyboard -> Input Sources -> Add -> Bangla -> BornoFlow (Smart Phonetic)"
EOF
chmod 0755 "${STAGE_DIR}/DEBIAN/postinst"

# DEBIAN/prerm
cat > "${STAGE_DIR}/DEBIAN/prerm" <<'EOF'
#!/usr/bin/env bash
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 0755 "${STAGE_DIR}/DEBIAN/prerm"

mkdir -p "${DIST_DIR}"
rm -f "${OUT_DEB}"
if dpkg-deb --build --root-owner-group "${STAGE_DIR}" "${OUT_DEB}" 2>/dev/null; then
    :
else
    dpkg-deb --build "${STAGE_DIR}" "${OUT_DEB}"
fi

echo "[ok] Built ${OUT_DEB} ($(du -h "${OUT_DEB}" | cut -f1))"
