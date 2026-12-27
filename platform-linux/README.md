# BornoFlow for Linux (IBus — Wayland & X11)

Native IBus engine for Ubuntu, Zorin OS, Debian, Fedora, and Arch Linux, powered by the compiled Rust `borno-daemon` over persistent NDJSON stdio (~1 ms latency).

## Prerequisites
- **Ubuntu / Zorin OS / Debian:**
  ```bash
  sudo apt update && sudo apt install -y ibus python3-gi gir1.2-ibus-1.0
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y ibus python3-gobject ibus-libs
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S --needed ibus python-gobject
  ```

Ensure `assets/dict/borno_base.db` exists (built via `data-pipeline/`). If `core-engine/target/release/borno-daemon` has not been built yet, `install.sh` compiles it automatically with `cargo`.

## Install
```bash
chmod +x platform-linux/install.sh platform-linux/uninstall.sh
./platform-linux/install.sh
```

After installing for the first time:
1. Log out and log back in so GNOME refreshes the IBus engine list.
2. Open **Settings → Keyboard → Input Sources → Add (+)**.
3. Choose **Bangla → BornoFlow (Smart Phonetic)**.
4. Switch input sources with **`Super+Space`**.

## Controls (Parity with Windows)
| Action | Key |
| --- | --- |
| Type phonetic/loanword buffer | `a-z`, `A-Z`, `'`, `^` |
| Commit selected + space + Next-Word popup | `Space` |
| Commit selected (no trailing space) | `Enter` |
| Cycle candidates / Next-Word predictions | `Up` / `Down` / `Tab` / `Shift+Tab` |
| Pick candidate 1–5 (while composing) | Top-row `1`–`5` or mouse click |
| Type Bengali digits `০–৯` | `0`–`9` (top-row or Numpad) when buffer is empty (dismisses Next-Word popup) |
| Commit active word + digit | Top-row `6`–`0` or any Numpad digit while composing |
| Smart decimal point | `.` right after a digit or Numpad `.` → `.` (`10.50` → `১০.৫০`); prose `.` → `।` |
| Commit raw English word / dismiss popup | `Esc` |
| Toggle Bengali numerals | Top-bar IBus menu → **Bangla Numerals (০-৯)** |

## Troubleshooting (Wayland / GNOME / Zorin OS)
- **BornoFlow doesn't appear in Input Sources:** Verify `/usr/share/ibus/component/bornoflow.xml` exists, run `ibus restart`, then log out and back in.
- **No Bengali candidates appear:** Check `/usr/local/share/bornoflow/borno-daemon` is executable and `borno_base.db` exists:
  ```bash
  echo '{"cmd":"ping"}' | /usr/local/share/bornoflow/borno-daemon
  ```
- **Verify IBus engine registration:**
  ```bash
  ibus list-engine | grep -i bornoflow
  ```
- **Uninstall:**
  ```bash
  ./platform-linux/uninstall.sh
  ```
  Personal learning data under `~/.local/share/BornoFlow/` is kept safe.
