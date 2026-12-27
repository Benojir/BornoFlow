"""Pure, OS-independent IBus key-handling state machine for BornoFlow.

Decoupled from `gi.repository.IBus` so every typing flow, Bengali numeral rule,
decimal rule, and daemon interaction can be unit-tested on both Windows and Linux.
Keysym and modifier constants match X11 / IBus values identically.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Protocol

# --- Standard X11 / IBus Modifier Masks ---
MOD_SHIFT_MASK = 1 << 0
MOD_LOCK_MASK = 1 << 1
MOD_CONTROL_MASK = 1 << 2
MOD_ALT_MASK = 1 << 3       # Mod1 / Alt
MOD_MOD2_MASK = 1 << 4      # NumLock
MOD_SUPER_MASK = 1 << 26    # Super (IBus.ModifierType.SUPER_MASK)
MOD_META_MASK = 1 << 28     # Meta (IBus.ModifierType.META_MASK)
MOD_RELEASE_MASK = 1 << 30  # Key release event

NON_TEXT_MODS = MOD_CONTROL_MASK | MOD_ALT_MASK | MOD_SUPER_MASK | MOD_META_MASK

# --- Standard X11 / IBus Keysyms ---
KEY_BACKSPACE = 0xFF08
KEY_TAB = 0xFF09
KEY_RETURN = 0xFF0D
KEY_ESCAPE = 0xFF1B
KEY_ISO_LEFT_TAB = 0xFE20
KEY_UP = 0xFF52
KEY_DOWN = 0xFF54
KEY_KP_ENTER = 0xFF8D
KEY_KP_DECIMAL = 0xFFAE
KEY_KP_0 = 0xFFB0
KEY_KP_9 = 0xFFB9
KEY_SPACE = 0x0020
KEY_PERIOD = 0x002E
KEY_APOSTROPHE = 0x0027
KEY_COLON = 0x003A  # :
KEY_ASCIICIRCUM = 0x005E  # ^

BENGALI_DIGITS = str.maketrans("0123456789", "০১২৩৪৫৬৭৮৯")
BENGALI_DARI = "\u0964"  # ।
SHIFTED_DIGIT_SYMBOLS = frozenset("!@#$%&*()")
SMART_PUNCTUATION = frozenset(",?!;:")


class EngineAdapter(Protocol):
    """UI callbacks implemented by `ibus_engine.py` (or a mock in unit tests)."""

    def commit_text(self, text: str) -> None: ...

    def update_preedit(self, text: str, visible: bool) -> None: ...

    def update_lookup(
        self,
        candidates: list[dict[str, Any]],
        cursor_pos: int,
        visible: bool,
        is_next_word: bool,
    ) -> None: ...

    def update_numerals_prop(self, enabled: bool) -> None: ...


class DaemonLike(Protocol):
    def suggest(
        self, text: str, prev_word: str | None = None, limit: int = 5
    ) -> list[dict[str, Any]]: ...

    def predict_next(
        self, prev_word: str, limit: int = 5
    ) -> list[dict[str, Any]]: ...

    def commit(
        self, roman: str, bangla: str, prev_word: str | None = None
    ) -> bool: ...

    def get_config(self) -> dict[str, Any] | None: ...

    def save_config(self, config: dict[str, Any]) -> dict[str, Any] | None: ...


@dataclass
class ControllerState:
    mode: str = "hidden"  # "hidden" | "composing" | "next"
    buffer: str = ""
    candidates: list[dict[str, Any]] = None  # type: ignore[assignment]
    selected: int = 0
    prev_word: str | None = None
    pred_navigated: bool = False
    last_was_digit: bool = False
    bangla_numerals: bool = True
    next_word_prediction: bool = True
    emoji_suggestions: bool = True

    def __post_init__(self) -> None:
        if self.candidates is None:
            self.candidates = []


def format_digit(digit: str, bangla_numerals: bool) -> str:
    return digit.translate(BENGALI_DIGITS) if bangla_numerals else digit


def _is_ascii_letter(keyval: int) -> bool:
    return (0x41 <= keyval <= 0x5A) or (0x61 <= keyval <= 0x7A)


def _digit_from_keyval(keyval: int) -> tuple[str, bool] | None:
    if 0x30 <= keyval <= 0x39:
        return chr(keyval), False
    if KEY_KP_0 <= keyval <= KEY_KP_9:
        return chr(ord("0") + (keyval - KEY_KP_0)), True
    return None


class BornoInputController:
    """Complete Gboard-style Bengali phonetic & prediction state machine."""

    def __init__(
        self,
        daemon: DaemonLike,
        adapter: EngineAdapter,
        *,
        bangla_numerals: bool = True,
        limit: int = 5,
    ) -> None:
        self.daemon = daemon
        self.adapter = adapter
        self.limit = limit
        self.state = ControllerState(bangla_numerals=bangla_numerals)

    # --- Properties & Lifecycle ---

    def sync_config(self) -> None:
        cfg = self.daemon.get_config()
        if isinstance(cfg, dict):
            self.state.bangla_numerals = bool(cfg.get("bangla_numerals", True))
            self.state.next_word_prediction = bool(cfg.get("next_word_prediction", True))
            self.state.emoji_suggestions = bool(cfg.get("emoji_suggestions", True))
            self.adapter.update_numerals_prop(self.state.bangla_numerals)

    def set_bangla_numerals(self, enabled: bool) -> None:
        self.state.bangla_numerals = bool(enabled)
        self.adapter.update_numerals_prop(self.state.bangla_numerals)
        cfg = self.daemon.get_config()
        if isinstance(cfg, dict):
            cfg["bangla_numerals"] = self.state.bangla_numerals
            self.daemon.save_config(cfg)

    def toggle_bangla_numerals(self) -> None:
        self.set_bangla_numerals(not self.state.bangla_numerals)

    def reset(self) -> None:
        self._clear_popup(clear_prev=True)
        self.state.last_was_digit = False

    def focus_out(self) -> None:
        self.reset()

    def candidate_clicked(self, index: int) -> None:
        if self.state.mode not in ("composing", "next"):
            return
        if 0 <= index < len(self.state.candidates):
            self.state.last_was_digit = False
            self._commit_candidate(index, trailing=" ", show_next=True, clear_prev_on_punct=False)

    # --- Main Key Entry Point ---

    def process_key_event(self, keyval: int, _keycode: int, state: int) -> bool:
        """Process one key event. Return True if consumed, False to pass through."""
        # Never intercept key-release events.
        if state & MOD_RELEASE_MASK:
            return False

        ctrl = bool(state & MOD_CONTROL_MASK)
        alt = bool(state & MOD_ALT_MASK)
        super_or_meta = bool(state & (MOD_SUPER_MASK | MOD_META_MASK))
        shift = bool(state & MOD_SHIFT_MASK)

        # Pass Ctrl / Alt / Super / Meta shortcuts straight through untouched.
        if ctrl or alt or super_or_meta:
            self.state.last_was_digit = False
            if self.state.mode != "hidden":
                self._clear_popup(clear_prev=True)
            return False

        has_buf = self.state.mode == "composing" and bool(self.state.buffer)
        has_pred = self.state.mode == "next" and bool(self.state.candidates)

        # Colon `:` starts `:keyword` emoji search when buffer is empty & emoji suggestions ON.
        if keyval == KEY_COLON and not has_buf and self.state.emoji_suggestions:
            self.state.last_was_digit = False
            self.state.buffer = ":"
            self._refresh_suggestions()
            return True

        # Composing alphabet keys (`a-z`, `A-Z`), apostrophe `'`, and caret `^`.
        if _is_ascii_letter(keyval) or keyval in (KEY_APOSTROPHE, KEY_ASCIICIRCUM):
            self.state.last_was_digit = False
            self.state.buffer += chr(keyval)
            self._refresh_suggestions()
            return True

        # Shifted top-row symbols (`!`, `@`, `#`, `$`, `%`, `&`, `*`, `(`, `)`).
        if 0x21 <= keyval <= 0x7E and chr(keyval) in SHIFTED_DIGIT_SYMBOLS:
            self.state.last_was_digit = False
            sym = chr(keyval)
            if has_buf:
                ends = sym == "!"
                self._commit_candidate(
                    self.state.selected, trailing=sym, show_next=False, clear_prev_on_punct=ends
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=False)
            return False

        # Digits: top-row 0-9 (unshifted) and Numpad KP_0-KP_9.
        digit_info = _digit_from_keyval(keyval)
        if digit_info is not None and not shift:
            digit, is_numpad = digit_info
            if has_buf:
                if not is_numpad and digit in "12345":
                    idx = int(digit) - 1
                    self.state.last_was_digit = False
                    if idx < len(self.state.candidates):
                        self._commit_candidate(
                            idx, trailing=" ", show_next=True, clear_prev_on_punct=False
                        )
                    else:
                        out = format_digit(digit, self.state.bangla_numerals)
                        self._commit_candidate(
                            self.state.selected, trailing=out, show_next=False, clear_prev_on_punct=True
                        )
                        self.state.last_was_digit = True
                    return True
                # Top-row 6-9, 0, or any Numpad digit: commit active word then emit digit.
                out = format_digit(digit, self.state.bangla_numerals)
                self._commit_candidate(
                    self.state.selected, trailing=out, show_next=False, clear_prev_on_punct=True
                )
                self.state.last_was_digit = True
                return True

            # Empty composing buffer (even when Next-Word popup is open!):
            # dismiss Next-Word popup and emit Bengali digit (or pass through if toggled OFF).
            if has_pred:
                self._clear_popup(clear_prev=True)
            self.state.last_was_digit = True
            if self.state.bangla_numerals:
                self.adapter.commit_text(format_digit(digit, True))
                return True
            return False

        # Numpad decimal point: always literal `.`.
        if keyval == KEY_KP_DECIMAL:
            self.state.last_was_digit = False
            if has_buf:
                self._commit_candidate(
                    self.state.selected, trailing=".", show_next=False, clear_prev_on_punct=True
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=True)
            self.adapter.commit_text(".")
            return True

        # Backspace.
        if keyval == KEY_BACKSPACE:
            self.state.last_was_digit = False
            if has_buf:
                self.state.buffer = self.state.buffer[:-1]
                self._refresh_suggestions()
                return True
            if has_pred:
                self._clear_popup(clear_prev=False)
            return False

        # Space: commits composing candidate, or navigated Next-Word prediction.
        if keyval == KEY_SPACE:
            self.state.last_was_digit = False
            if has_buf or (has_pred and self.state.pred_navigated):
                self._commit_candidate(
                    self.state.selected, trailing=" ", show_next=True, clear_prev_on_punct=False
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=False)
            return False

        # Enter / Numpad Enter: commits without trailing space.
        if keyval in (KEY_RETURN, KEY_KP_ENTER):
            self.state.last_was_digit = False
            if has_buf or (has_pred and self.state.pred_navigated):
                self._commit_candidate(
                    self.state.selected, trailing="", show_next=False, clear_prev_on_punct=True
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=True)
            return False

        # Escape: commits raw English buffer when composing, or dismisses Next-Word popup.
        if keyval == KEY_ESCAPE:
            self.state.last_was_digit = False
            if has_buf:
                raw = self.state.buffer
                self._clear_popup(clear_prev=True)
                self.adapter.commit_text(raw)
                return True
            if has_pred:
                self._clear_popup(clear_prev=False)
                return True
            return False

        # Candidate cycling: Up / Down / Tab / Shift+Tab.
        if keyval in (KEY_UP, KEY_DOWN, KEY_TAB, KEY_ISO_LEFT_TAB) and (has_buf or has_pred):
            self.state.last_was_digit = False
            go_prev = keyval == KEY_UP or keyval == KEY_ISO_LEFT_TAB or (
                keyval == KEY_TAB and shift
            )
            if go_prev:
                self._cycle_prev()
            else:
                self._cycle_next()
            return True

        # Period `.`: smart decimal after digits, Bengali dari `।` in prose.
        if keyval == KEY_PERIOD and not shift:
            prev_was_digit = self.state.last_was_digit
            self.state.last_was_digit = False
            if has_buf:
                self._commit_candidate(
                    self.state.selected,
                    trailing=BENGALI_DARI,
                    show_next=False,
                    clear_prev_on_punct=True,
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=True)
            self.adapter.commit_text("." if prev_was_digit else BENGALI_DARI)
            return True

        # Smart punctuation (`,`, `?`, `!`, `;`, `:`).
        if 0x21 <= keyval <= 0x7E and chr(keyval) in SMART_PUNCTUATION:
            ch = chr(keyval)
            self.state.last_was_digit = False
            ends = ch in "?!."
            if has_buf:
                self._commit_candidate(
                    self.state.selected, trailing=ch, show_next=False, clear_prev_on_punct=ends
                )
                return True
            if has_pred:
                self._clear_popup(clear_prev=ends)
            return False

        # Any other key dismisses stale Next-Word predictions without blocking input.
        self.state.last_was_digit = False
        if has_pred and not has_buf:
            self._clear_popup(clear_prev=False)
        return False

    # --- Internal Helpers ---

    def _refresh_suggestions(self) -> None:
        if not self.state.buffer:
            self._clear_popup(clear_prev=False)
            return

        cands = self.daemon.suggest(
            self.state.buffer,
            prev_word=self.state.prev_word,
            limit=self.limit,
        )
        self.state.candidates = cands
        self.state.selected = 0
        self.state.pred_navigated = False
        self.state.mode = "composing"

        # Inline pre-edit shows top candidate live (falls back to raw buffer if daemon stalled).
        preview = cands[0]["text"] if cands else self.state.buffer
        self.adapter.update_preedit(preview, True)
        self.adapter.update_lookup(cands, 0, bool(cands), is_next_word=False)

    def _show_next_predictions(self, prev_bangla: str) -> None:
        if not self.state.next_word_prediction:
            self._clear_popup(clear_prev=False)
            return
        preds = self.daemon.predict_next(prev_bangla, limit=self.limit)
        if not preds:
            self._clear_popup(clear_prev=False)
            return
        self.state.buffer = ""
        self.state.candidates = preds
        self.state.selected = 0
        self.state.pred_navigated = False
        self.state.mode = "next"
        self.adapter.update_preedit("", False)
        self.adapter.update_lookup(preds, 0, True, is_next_word=True)

    def _commit_candidate(
        self,
        index: int,
        *,
        trailing: str,
        show_next: bool,
        clear_prev_on_punct: bool,
    ) -> None:
        if not self.state.candidates:
            # Daemon fallback: commit raw typed buffer so keystrokes are never lost.
            raw = self.state.buffer
            self._clear_popup(clear_prev=clear_prev_on_punct)
            if raw or trailing:
                self.adapter.commit_text(raw + trailing)
            return

        chosen = self.state.candidates[index]
        text = str(chosen.get("text", ""))
        was_composing = self.state.mode == "composing"
        roman = self.state.buffer if was_composing else ""
        prev_ctx = self.state.prev_word

        # Hide pre-edit before committing so apps (Chrome/VS Code/Terminal) stay clean.
        self.adapter.update_preedit("", False)
        self.adapter.commit_text(text + trailing)

        if was_composing and roman:
            self.daemon.commit(roman, text, prev_ctx)
        elif not was_composing and text:
            self.daemon.commit(text, text, prev_ctx)

        if clear_prev_on_punct:
            self._clear_popup(clear_prev=True)
        else:
            self.state.prev_word = text
            if show_next:
                self._show_next_predictions(text)
            else:
                self._clear_popup(clear_prev=False)

    def _cycle_next(self) -> None:
        if not self.state.candidates:
            return
        self.state.selected = (self.state.selected + 1) % len(self.state.candidates)
        if self.state.mode == "next":
            self.state.pred_navigated = True
        else:
            preview = self.state.candidates[self.state.selected]["text"]
            self.adapter.update_preedit(preview, True)
        self.adapter.update_lookup(
            self.state.candidates,
            self.state.selected,
            True,
            is_next_word=(self.state.mode == "next"),
        )

    def _cycle_prev(self) -> None:
        if not self.state.candidates:
            return
        if self.state.selected == 0:
            self.state.selected = len(self.state.candidates) - 1
        else:
            self.state.selected -= 1
        if self.state.mode == "next":
            self.state.pred_navigated = True
        else:
            preview = self.state.candidates[self.state.selected]["text"]
            self.adapter.update_preedit(preview, True)
        self.adapter.update_lookup(
            self.state.candidates,
            self.state.selected,
            True,
            is_next_word=(self.state.mode == "next"),
        )

    def _clear_popup(self, *, clear_prev: bool) -> None:
        self.state.mode = "hidden"
        self.state.buffer = ""
        self.state.candidates = []
        self.state.selected = 0
        self.state.pred_navigated = False
        if clear_prev:
            self.state.prev_word = None
        self.adapter.update_preedit("", False)
        self.adapter.update_lookup([], 0, False, is_next_word=False)
