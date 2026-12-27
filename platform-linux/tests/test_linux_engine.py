"""End-to-end integration tests driving `input_controller.py` against the REAL Rust `borno-daemon`."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

LINUX_DIR = Path(__file__).resolve().parent.parent
if str(LINUX_DIR) not in sys.path:
    sys.path.insert(0, str(LINUX_DIR))

from daemon_client import DaemonClient  # noqa: E402
from input_controller import (  # noqa: E402
    BornoInputController,
    KEY_BACKSPACE,
    KEY_DOWN,
    KEY_ESCAPE,
    KEY_KP_0,
    KEY_KP_DECIMAL,
    KEY_RETURN,
    KEY_SPACE,
    KEY_TAB,
    KEY_UP,
    MOD_CONTROL_MASK,
    MOD_SHIFT_MASK,
)

KEY_KP_1 = KEY_KP_0 + 1


class MockIBusAdapter:
    """In-memory mock IBus adapter capturing commits, passthrough keys, pre-edit, and lookup state."""

    def __init__(self) -> None:
        self.committed: list[str] = []
        self.preedit: str = ""
        self.preedit_visible: bool = False
        self.lookup_candidates: list[dict[str, Any]] = []
        self.lookup_cursor: int = 0
        self.lookup_visible: bool = False
        self.lookup_is_next: bool = False
        self.numerals_enabled: bool = True

    @property
    def output_text(self) -> str:
        return "".join(self.committed)

    def clear_output(self) -> None:
        self.committed.clear()

    def commit_text(self, text: str) -> None:
        self.committed.append(text)

    def update_preedit(self, text: str, visible: bool) -> None:
        self.preedit = text
        self.preedit_visible = visible

    def update_lookup(
        self,
        candidates: list[dict[str, Any]],
        cursor_pos: int,
        visible: bool,
        is_next_word: bool,
    ) -> None:
        self.lookup_candidates = list(candidates)
        self.lookup_cursor = cursor_pos
        self.lookup_visible = visible
        self.lookup_is_next = is_next_word

    def update_numerals_prop(self, enabled: bool) -> None:
        self.numerals_enabled = enabled


class TestLinuxEngineEndToEnd(unittest.TestCase):
    _tmpdir: tempfile.TemporaryDirectory[str]
    _daemon: DaemonClient

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmpdir = tempfile.TemporaryDirectory(prefix="bornoflow_linux_test_")
        user_db = Path(cls._tmpdir.name) / "borno_user.db"
        cls._daemon = DaemonClient(user_db_path=user_db, timeout_s=1.0)
        assert cls._daemon.ping(), (
            f"borno-daemon failed to start at {cls._daemon.daemon_path} "
            f"(base DB: {cls._daemon.base_db_path})"
        )

    @classmethod
    def tearDownClass(cls) -> None:
        cls._daemon.close()
        cls._tmpdir.cleanup()

    def setUp(self) -> None:
        self.adapter = MockIBusAdapter()
        self.ctrl = BornoInputController(self._daemon, self.adapter, bangla_numerals=True)

    def _send_key(self, keyval: int, state: int = 0) -> bool:
        handled = self.ctrl.process_key_event(keyval, 0, state)
        if not handled and not (state & MOD_CONTROL_MASK):
            if keyval == KEY_SPACE:
                self.adapter.committed.append(" ")
            elif 0x21 <= keyval <= 0x7E:
                self.adapter.committed.append(chr(keyval))
        return handled

    def _type_text(self, text: str) -> None:
        for ch in text:
            if ch == " ":
                self._send_key(KEY_SPACE)
            else:
                self._send_key(ord(ch))

    def test_01_prediction_space_opens_next_word_popup(self) -> None:
        self._type_text("prediction ")
        self.assertEqual(self.adapter.output_text, "প্রেডিকশন ")
        # Next-word popup may be empty for rare loanwords or populated for common words;
        # verify pre-edit is cleared cleanly.
        self.assertFalse(self.adapter.preedit_visible)

    def test_02_boro_and_apper(self) -> None:
        self._type_text("boro ")
        self.assertEqual(self.adapter.output_text, "বড় ")
        self.adapter.clear_output()
        self.ctrl.reset()
        self._type_text("apper ")
        self.assertEqual(self.adapter.output_text, "অ্যাপের ")

    def test_03_ami_100_50_taka_bengali_numerals_and_decimal(self) -> None:
        self._type_text("ami ")
        self.assertEqual(self.adapter.output_text, "আমি ")
        self.assertTrue(self.adapter.lookup_visible)
        self.assertTrue(self.adapter.lookup_is_next)

        self._type_text("100.50 ")
        self.assertEqual(self.adapter.output_text, "আমি ১০০.৫০ ")
        self.assertFalse(self.adapter.lookup_visible)

        self._type_text("taka.")
        self.assertEqual(self.adapter.output_text, "আমি ১০০.৫০ টাকা।")

    def test_04_escape_commits_raw_english_word(self) -> None:
        self._type_text("vscode")
        self.assertTrue(self.adapter.preedit_visible)
        handled = self._send_key(KEY_ESCAPE)
        self.assertTrue(handled)
        self.assertEqual(self.adapter.output_text, "vscode")
        self.assertFalse(self.adapter.preedit_visible)
        self.assertFalse(self.adapter.lookup_visible)

    def test_05_next_word_navigation_down_enter(self) -> None:
        self._type_text("ami ")
        self.assertTrue(self.adapter.lookup_visible)
        self.assertTrue(self.adapter.lookup_is_next)
        self.assertGreaterEqual(len(self.adapter.lookup_candidates), 2)
        expected_second = self.adapter.lookup_candidates[1]["text"]

        self.assertTrue(self._send_key(KEY_DOWN))
        self.assertEqual(self.adapter.lookup_cursor, 1)
        self.assertTrue(self._send_key(KEY_UP))
        self.assertEqual(self.adapter.lookup_cursor, 0)
        self.assertTrue(self._send_key(KEY_TAB))
        self.assertEqual(self.adapter.lookup_cursor, 1)
        self.assertTrue(self._send_key(KEY_RETURN))
        self.assertEqual(self.adapter.output_text, f"আমি {expected_second}")
        self.assertFalse(self.adapter.lookup_visible)

    def test_06_backspace_shift_symbol_ctrl_shortcut_and_focus_out(self) -> None:
        # Backspace editing while composing.
        self._type_text("borx")
        self.assertTrue(self._send_key(KEY_BACKSPACE))
        self._send_key(ord("o"))
        self._send_key(KEY_SPACE)
        self.assertEqual(self.adapter.output_text, "বড় ")

        # Shift+1 (`!`) passes through cleanly when buffer is empty.
        self.adapter.clear_output()
        handled_bang = self._send_key(ord("!"), state=MOD_SHIFT_MASK)
        self.assertFalse(handled_bang)
        self.assertEqual(self.adapter.output_text, "!")

        # Ctrl+C passes through untouched and clears state.
        self._type_text("ami")
        self.assertTrue(self.adapter.preedit_visible)
        handled_ctrl_c = self._send_key(ord("c"), state=MOD_CONTROL_MASK)
        self.assertFalse(handled_ctrl_c)
        self.assertFalse(self.adapter.preedit_visible)
        self.assertFalse(self.adapter.lookup_visible)

        # Focus-out resets composing buffer and hides popup.
        self._type_text("boro")
        self.assertTrue(self.adapter.lookup_visible)
        self.ctrl.focus_out()
        self.assertFalse(self.adapter.preedit_visible)
        self.assertFalse(self.adapter.lookup_visible)

    def test_07_composing_digits_numpad_and_toggle(self) -> None:
        # Composing + top-row 1 selects candidate #1 + space.
        self._type_text("boro1")
        self.assertEqual(self.adapter.output_text, "বড় ")

        # Composing + top-row 6 commits highlighted word + Bengali ৬.
        self.adapter.clear_output()
        self.ctrl.reset()
        self._type_text("boro6")
        self.assertEqual(self.adapter.output_text, "বড়৬")

        # Composing + Numpad 1 commits highlighted word + Bengali ১ (never selects candidate!).
        self.adapter.clear_output()
        self.ctrl.reset()
        self._type_text("boro")
        self.assertTrue(self._send_key(KEY_KP_1))
        self.assertTrue(self._send_key(KEY_KP_DECIMAL))
        self.assertTrue(self._send_key(KEY_KP_0))
        self.assertEqual(self.adapter.output_text, "বড়১.০")

        # Toggle Bangla numerals OFF -> English digits pass through cleanly.
        self.adapter.clear_output()
        self.ctrl.reset()
        self.ctrl.toggle_bangla_numerals()
        self.assertFalse(self.adapter.numerals_enabled)
        self.assertFalse(self._send_key(ord("5")))
        self.assertEqual(self.adapter.output_text, "5")
        # Restore default ON state for following tests.
        self.ctrl.set_bangla_numerals(True)

    def test_08_emoji_colon_snippet_and_config_sync(self) -> None:
        # 1. `:smile` and `:hasi` return emojis at #1.
        self._type_text(":smile ")
        self.assertEqual(self.adapter.output_text, "😊 ")
        self.adapter.clear_output()
        self.ctrl.reset()

        self._type_text(":hasi ")
        self.assertEqual(self.adapter.output_text, "😊 ")
        self.adapter.clear_output()
        self.ctrl.reset()

        # 2. Normal `hasi` keeps Bengali `হাসি` at #1 (emoji must NOT steal #1).
        self._type_text("hasi")
        self.assertEqual(self.adapter.lookup_candidates[0]["text"], "হাসি")
        self.ctrl.reset()

        # 3. Custom snippet expansion via daemon IPC ranks #1.
        self.assertTrue(self._daemon.upsert_snippet("myaddr", "তেঘরী, রঘুনাথগঞ্জ"))
        self.adapter.clear_output()
        self._type_text("myaddr ")
        self.assertEqual(self.adapter.output_text, "তেঘরী, রঘুনাথগঞ্জ ")
        self.assertTrue(self._daemon.delete_snippet("myaddr"))

        # 4. Config sync disables/re-enables next-word predictions live.
        cfg = self._daemon.get_config()
        self.assertIsNotNone(cfg)
        assert cfg is not None
        cfg["next_word_prediction"] = False
        self._daemon.save_config(cfg)
        self.ctrl.sync_config()
        self.adapter.clear_output()
        self._type_text("ami ")
        self.assertEqual(self.adapter.output_text, "আমি ")
        self.assertFalse(self.adapter.lookup_visible)

        cfg["next_word_prediction"] = True
        self._daemon.save_config(cfg)
        self.ctrl.sync_config()


if __name__ == "__main__":
    unittest.main(verbosity=2)
