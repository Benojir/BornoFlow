#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="/usr/local/share/bornoflow"
LIBEXEC_PATH="/usr/local/libexec/ibus-engine-bornoflow"
XML_PATH="/usr/share/ibus/component/bornoflow.xml"

echo "=== Uninstalling BornoFlow Linux IBus Engine ==="
sudo rm -f "${XML_PATH}" "${LIBEXEC_PATH}" "/usr/local/libexec/bornoflow-settings"
sudo rm -rf "${INSTALL_DIR}"

if command -v ibus >/dev/null 2>&1; then
    echo "[ibus] Restarting IBus..."
    ibus restart || true
fi

echo "Done. Personal learning data in ~/.local/share/BornoFlow/ was preserved."
echo "You may also remove 'BornoFlow (Smart Phonetic)' from Settings -> Keyboard -> Input Sources."
