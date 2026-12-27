#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
INSTALL_DIR="/usr/local/share/bornoflow"
LIBEXEC_PATH="/usr/local/libexec/ibus-engine-bornoflow"
SETUP_PATH="/usr/local/libexec/bornoflow-settings"
ICON_PATH="/usr/share/icons/hicolor/256x256/apps/bornoflow.png"
ICON_PATH_64="/usr/share/icons/hicolor/64x64/apps/bornoflow.png"
XML_PATH="/usr/share/ibus/component/bornoflow.xml"
VERSION="0.1.0"

echo "=== BornoFlow Linux IBus Installer ==="

# Detect package manager for helpful install commands.
PKG_CMD=""
INSTALL_HINT=""
if command -v apt-get >/dev/null 2>&1; then
    PKG_CMD="apt"
    INSTALL_HINT="sudo apt update && sudo apt install -y ibus python3-gi gir1.2-ibus-1.0"
elif command -v dnf >/dev/null 2>&1; then
    PKG_CMD="dnf"
    INSTALL_HINT="sudo dnf install -y ibus python3-gobject ibus-libs"
elif command -v pacman >/dev/null 2>&1; then
    PKG_CMD="pacman"
    INSTALL_HINT="sudo pacman -S --needed ibus python-gobject"
else
    INSTALL_HINT="Install ibus, Python 3 GObject bindings (python3-gi / python3-gobject), and IBus GIR typelib (gir1.2-ibus-1.0)."
fi

MISSING=0
if ! command -v ibus >/dev/null 2>&1; then
    echo "[missing] ibus command not found."
    MISSING=1
fi
if ! command -v python3 >/dev/null 2>&1; then
    echo "[missing] python3 not found."
    MISSING=1
elif ! python3 -c "import gi; gi.require_version('IBus', '1.0'); from gi.repository import IBus" >/dev/null 2>&1; then
    echo "[missing] Python IBus GI bindings (python3-gi / gir1.2-ibus-1.0) not available."
    MISSING=1
fi

if [[ "${MISSING}" -ne 0 ]]; then
    echo ""
    echo "Please install the required Linux dependencies first (${PKG_CMD:-unknown distro}):"
    echo "  ${INSTALL_HINT}"
    exit 1
fi

# Verify or build borno-daemon in release mode.
DAEMON_BIN="${REPO_ROOT}/core-engine/target/release/borno-daemon"
if [[ ! -x "${DAEMON_BIN}" ]]; then
    if ! command -v cargo >/dev/null 2>&1; then
        echo "[error] borno-daemon binary not found and 'cargo' is not installed."
        echo "        Install Rust (https://rustup.rs) and re-run this script."
        exit 1
    fi
    echo "[build] Building core-engine borno-daemon (--release)..."
    (cd "${REPO_ROOT}/core-engine" && cargo build --release --bin borno-daemon)
fi

BASE_DB="${REPO_ROOT}/assets/dict/borno_base.db"
if [[ ! -f "${BASE_DB}" ]]; then
    echo "[error] Base dictionary not found at ${BASE_DB}."
    echo "        Run the Step 2 data pipeline first (data-pipeline/fetch_sources.py && build_db.py)."
    exit 1
fi

echo "[install] Installing BornoFlow files to ${INSTALL_DIR} (requires sudo)..."
sudo mkdir -p "${INSTALL_DIR}" /usr/local/libexec /usr/share/ibus/component \
    /usr/share/icons/hicolor/256x256/apps /usr/share/icons/hicolor/64x64/apps
sudo install -m 0755 "${DAEMON_BIN}" "${INSTALL_DIR}/borno-daemon"
sudo install -m 0644 "${BASE_DB}" "${INSTALL_DIR}/borno_base.db"
sudo install -m 0644 "${SCRIPT_DIR}/daemon_client.py" "${INSTALL_DIR}/daemon_client.py"
sudo install -m 0644 "${SCRIPT_DIR}/input_controller.py" "${INSTALL_DIR}/input_controller.py"
sudo install -m 0755 "${SCRIPT_DIR}/ibus_engine.py" "${INSTALL_DIR}/ibus_engine.py"
sudo install -m 0755 "${SCRIPT_DIR}/bornoflow_settings.py" "${INSTALL_DIR}/bornoflow_settings.py"

if [[ -f "${REPO_ROOT}/assets/icons/bornoflow_256.png" ]]; then
    sudo install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_256.png" "${INSTALL_DIR}/bornoflow.png"
    sudo install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_256.png" "${ICON_PATH}"
fi
if [[ -f "${REPO_ROOT}/assets/icons/bornoflow_64.png" ]]; then
    sudo install -m 0644 "${REPO_ROOT}/assets/icons/bornoflow_64.png" "${ICON_PATH_64}"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    sudo gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi

# Create launcher wrappers under /usr/local/libexec.
TMP_LAUNCHER="$(mktemp)"
cat > "${TMP_LAUNCHER}" <<EOF
#!/usr/bin/env bash
exec python3 "${INSTALL_DIR}/ibus_engine.py" "\$@"
EOF
sudo install -m 0755 "${TMP_LAUNCHER}" "${LIBEXEC_PATH}"
rm -f "${TMP_LAUNCHER}"

TMP_SETUP="$(mktemp)"
cat > "${TMP_SETUP}" <<EOF
#!/usr/bin/env bash
exec python3 "${INSTALL_DIR}/bornoflow_settings.py" "\$@"
EOF
sudo install -m 0755 "${TMP_SETUP}" "${SETUP_PATH}"
rm -f "${TMP_SETUP}"

# Generate IBus component manifest.
TMP_XML="$(mktemp)"
sed -e "s|@EXEC_PATH@|${LIBEXEC_PATH}|g" -e "s|@SETUP_PATH@|${SETUP_PATH}|g" \
    -e "s|@ICON_PATH@|${ICON_PATH}|g" -e "s|@VERSION@|${VERSION}|g" \
    "${SCRIPT_DIR}/bornoflow.xml.in" > "${TMP_XML}"
sudo install -m 0644 "${TMP_XML}" "${XML_PATH}"
rm -f "${TMP_XML}"

echo "[ibus] Restarting IBus..."
if command -v ibus >/dev/null 2>&1; then
    ibus restart || true
fi

cat <<'EOF'

=== BornoFlow Installed Successfully ===
To enable it (Ubuntu / Zorin OS / GNOME Wayland & X11):
  1. Log out and log back in (recommended on first install so GNOME refreshes IBus sources).
  2. Open Settings -> Keyboard -> Input Sources -> Add Input Source (+).
  3. Select "Bangla" -> "BornoFlow (Smart Phonetic)".
  4. Switch languages anytime with Super+Space (GNOME default).
  5. Toggle "Bangla Numerals (০-৯)" from the top-bar IBus input menu.

To remove later:
  ./platform-linux/uninstall.sh
EOF
