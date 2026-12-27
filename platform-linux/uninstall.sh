#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="/usr/local/share/bornoflow"
LIBEXEC_PATH="/usr/local/libexec/ibus-engine-bornoflow"
XML_PATH="/usr/share/ibus/component/bornoflow.xml"

echo "=== Uninstalling BornoFlow Linux IBus Engine ==="
sudo rm -f "${XML_PATH}" "${LIBEXEC_PATH}" "/usr/local/libexec/bornoflow-settings" \
    "/usr/share/icons/hicolor/256x256/apps/bornoflow.png" \
    "/usr/share/icons/hicolor/64x64/apps/bornoflow.png"
sudo rm -rf "${INSTALL_DIR}"
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    sudo gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi

if command -v ibus >/dev/null 2>&1; then
    echo "[ibus] Restarting IBus..."
    ibus restart || true
fi

echo "Done. Personal learning data in ~/.local/share/BornoFlow/ was preserved."
echo "You may also remove 'BornoFlow (Smart Phonetic)' from Settings -> Keyboard -> Input Sources."
