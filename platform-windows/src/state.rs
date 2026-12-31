use core_engine::{Candidate, ToggleHotkey, phonetic};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::SyncSender;

/// Custom window message posted by the hook thread to wake the UI/engine thread.
pub const WM_APP_EVENT: u32 = 0x8000 + 42; // WM_APP + 42
/// Custom window message for the System Tray icon callback.
pub const WM_TRAY_ICON: u32 = 0x8000 + 43; // WM_APP + 43
/// Custom window message posted by Settings window after saving `config.json`.
pub const WM_CONFIG_CHANGED: u32 = 0x8000 + 44; // WM_APP + 44

/// Lock-free state mirrored from the UI thread so `WH_KEYBOARD_LL` can decide
/// swallow vs pass-through in microseconds without ever locking or blocking.
pub struct SharedFlags {
    pub bangla_mode: AtomicBool,
    pub bangla_numerals: AtomicBool,
    pub emoji_suggestions: AtomicBool,
    pub toggle_hotkey: AtomicU8,
    pub has_buffer: AtomicBool,
    pub has_predictions: AtomicBool,
    pub pred_navigated: AtomicBool,
    pub last_was_digit: AtomicBool,
    pub emergency_exit: AtomicBool,
    pub ui_hwnd: AtomicIsize,
    pub hook_thread_id: AtomicU32,
}

impl SharedFlags {
    pub const fn new() -> Self {
        Self {
            bangla_mode: AtomicBool::new(false),
            bangla_numerals: AtomicBool::new(true),
            emoji_suggestions: AtomicBool::new(true),
            toggle_hotkey: AtomicU8::new(0), // ToggleHotkey::Both
            has_buffer: AtomicBool::new(false),
            has_predictions: AtomicBool::new(false),
            pred_navigated: AtomicBool::new(false),
            last_was_digit: AtomicBool::new(false),
            emergency_exit: AtomicBool::new(false),
            ui_hwnd: AtomicIsize::new(0),
            hook_thread_id: AtomicU32::new(0),
        }
    }

    pub fn is_emoji_suggestions(&self) -> bool {
        self.emoji_suggestions.load(Ordering::Relaxed)
    }

    pub fn set_emoji_suggestions(&self, on: bool) {
        self.emoji_suggestions.store(on, Ordering::Relaxed);
    }

    pub fn toggle_hotkey(&self) -> ToggleHotkey {
        ToggleHotkey::from_u8(self.toggle_hotkey.load(Ordering::Relaxed))
    }

    pub fn set_toggle_hotkey(&self, mode: ToggleHotkey) {
        self.toggle_hotkey.store(mode.as_u8(), Ordering::Relaxed);
    }

    pub fn is_bangla(&self) -> bool {
        self.bangla_mode.load(Ordering::Relaxed)
    }

    pub fn set_bangla(&self, on: bool) {
        self.bangla_mode.store(on, Ordering::Relaxed);
    }

    pub fn is_bangla_numerals(&self) -> bool {
        self.bangla_numerals.load(Ordering::Relaxed)
    }

    pub fn set_bangla_numerals(&self, on: bool) {
        self.bangla_numerals.store(on, Ordering::Relaxed);
    }

    pub fn has_buffer(&self) -> bool {
        self.has_buffer.load(Ordering::Relaxed)
    }

    pub fn set_has_buffer(&self, v: bool) {
        self.has_buffer.store(v, Ordering::Relaxed);
    }

    pub fn has_predictions(&self) -> bool {
        self.has_predictions.load(Ordering::Relaxed)
    }

    pub fn set_has_predictions(&self, v: bool) {
        self.has_predictions.store(v, Ordering::Relaxed);
    }

    pub fn pred_navigated(&self) -> bool {
        self.pred_navigated.load(Ordering::Relaxed)
    }

    pub fn set_pred_navigated(&self, v: bool) {
        self.pred_navigated.store(v, Ordering::Relaxed);
    }

    pub fn last_was_digit(&self) -> bool {
        self.last_was_digit.load(Ordering::Relaxed)
    }

    pub fn set_last_was_digit(&self, v: bool) {
        self.last_was_digit.store(v, Ordering::Relaxed);
    }
}

/// Global lock-free flags shared between hook callbacks and the UI thread.
pub static FLAGS: SharedFlags = SharedFlags::new();

/// Events sent non-blocking from the hook thread / WinEvent hook to the UI/engine thread.
#[derive(Debug, Clone)]
pub enum AppEvent {
    Char(char),
    Space,
    Enter,
    Backspace,
    Escape,
    NextCandidate,
    PrevCandidate,
    SelectDigit(u8),
    /// Emit a standalone digit (dismisses any Next-Word prediction popup).
    EmitDigit(u8),
    /// Commit the highlighted composing candidate (no trailing space), then emit the digit.
    CommitAndDigit(u8),
    /// Commit any composing candidate (if present), then emit a literal period `.`.
    LiteralDecimal,
    Punct(char),
    BanglaPeriod,
    ToggleMode,
    /// Sent when the user clicks elsewhere, switches foreground window, or presses a nav key.
    FocusLostOrNav,
    /// Non-swallowed Backspace / key while only predictions were visible.
    DismissPredictions,
    EmergencyExit,
}

/// Format an ASCII digit `0..=9` as Bengali (`০..=৯`) or English (`0..=9`),
/// reusing `core_engine::phonetic::to_bengali_numerals`.
pub fn format_digit(digit: u8, bangla_numerals: bool) -> String {
    let ascii = (b'0' + digit.min(9)) as char;
    let s = ascii.to_string();
    if bangla_numerals {
        phonetic::to_bengali_numerals(&s)
    } else {
        s
    }
}

/// Decision produced by the pure key-routing helper for digits (`0-9` top-row or Numpad).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigitDecision {
    /// Pass the key straight through to Windows untouched (e.g. Ctrl+1, Shift+1, or EN numerals).
    PassThrough { dismiss_predictions: bool },
    /// Swallow and commit candidate `1..=5` while actively composing.
    SelectCandidate(u8),
    /// Swallow, dismiss predictions if open, and inject the digit.
    EmitDigit(u8),
    /// Swallow, commit highlighted composing candidate (no space), then inject the digit.
    CommitAndDigit(u8),
}

/// Pure, unit-testable routing rule for top-row digits and Numpad digits in Bangla mode.
pub fn decide_digit_action(
    digit: u8,
    is_numpad: bool,
    has_buf: bool,
    has_pred: bool,
    shift: bool,
    ctrl: bool,
    alt: bool,
    win: bool,
    bangla_numerals: bool,
) -> DigitDecision {
    if ctrl || alt || win || shift {
        return DigitDecision::PassThrough {
            dismiss_predictions: false,
        };
    }
    if has_buf {
        if !is_numpad && (1..=5).contains(&digit) {
            DigitDecision::SelectCandidate(digit)
        } else {
            DigitDecision::CommitAndDigit(digit)
        }
    } else if bangla_numerals {
        DigitDecision::EmitDigit(digit)
    } else {
        DigitDecision::PassThrough {
            dismiss_predictions: has_pred,
        }
    }
}

/// Map shifted top-row digit virtual keys (`Shift+1..0`, excluding `^` on `6`) to symbols.
pub fn shifted_digit_symbol(vk: u16) -> Option<char> {
    match vk {
        v if v == b'1' as u16 => Some('!'),
        v if v == b'2' as u16 => Some('@'),
        v if v == b'3' as u16 => Some('#'),
        v if v == b'4' as u16 => Some('$'),
        v if v == b'5' as u16 => Some('%'),
        // Shift+6 (`^`) is handled separately as Avro chandrabindu.
        v if v == b'7' as u16 => Some('&'),
        v if v == b'8' as u16 => Some('*'),
        v if v == b'9' as u16 => Some('('),
        v if v == b'0' as u16 => Some(')'),
        _ => None,
    }
}

/// Resolve `.` / Numpad decimal output: emit literal `.` after a digit (or from Numpad decimal),
/// otherwise emit Bengali dari `।`.
pub fn resolve_period_output(is_numpad_decimal: bool, last_was_digit: bool) -> &'static str {
    if is_numpad_decimal || last_was_digit {
        "."
    } else {
        "\u{0964}" // ।
    }
}

/// Non-blocking enqueue helper safe to call inside `WH_KEYBOARD_LL` / `WH_MOUSE_LL`.
pub fn post_event(tx: &SyncSender<AppEvent>, event: AppEvent) {
    let _ = tx.try_send(event);
    let hwnd = FLAGS.ui_hwnd.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(windows::Win32::Foundation::HWND(hwnd as *mut _)),
                WM_APP_EVENT,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
}

/// Active popup visual mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupMode {
    Hidden,
    Composing,
    NextPredictions,
}

/// Complete composing and candidate state owned exclusively by the UI/engine thread.
pub struct TypingState {
    pub mode: PopupMode,
    pub buffer: String,
    pub candidates: Vec<Candidate>,
    pub selected: usize,
    pub prev_word: Option<String>,
    pub bangla_mode: bool,
    pub bangla_numerals: bool,
    pub emoji_suggestions: bool,
    pub toggle_hotkey: ToggleHotkey,
    pub pred_navigated: bool,
    pub last_was_digit: bool,
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_line_h: i32,
    pub anchor_valid: bool,
}

impl TypingState {
    pub fn new() -> Self {
        Self {
            mode: PopupMode::Hidden,
            buffer: String::new(),
            candidates: Vec::new(),
            selected: 0,
            prev_word: None,
            bangla_mode: false,
            bangla_numerals: true,
            emoji_suggestions: true,
            toggle_hotkey: ToggleHotkey::Both,
            pred_navigated: false,
            last_was_digit: false,
            anchor_x: 0,
            anchor_y: 0,
            anchor_line_h: 24,
            anchor_valid: false,
        }
    }

    /// Synchronize lock-free hook flags after any state mutation.
    pub fn sync_flags(&self) {
        FLAGS.set_bangla(self.bangla_mode);
        FLAGS.set_bangla_numerals(self.bangla_numerals);
        FLAGS.set_emoji_suggestions(self.emoji_suggestions);
        FLAGS.set_toggle_hotkey(self.toggle_hotkey);
        FLAGS.set_has_buffer(!self.buffer.is_empty());
        FLAGS.set_has_predictions(self.mode == PopupMode::NextPredictions && !self.candidates.is_empty());
        FLAGS.set_pred_navigated(self.pred_navigated);
        FLAGS.set_last_was_digit(self.last_was_digit);
    }

    pub fn clear_popup(&mut self, clear_prev: bool) {
        self.mode = PopupMode::Hidden;
        self.buffer.clear();
        self.candidates.clear();
        self.selected = 0;
        self.pred_navigated = false;
        self.anchor_valid = false;
        if clear_prev {
            self.prev_word = None;
        }
        self.sync_flags();
    }

    pub fn cycle_next(&mut self) {
        if !self.candidates.is_empty() {
            self.selected = (self.selected + 1) % self.candidates.len();
            if self.mode == PopupMode::NextPredictions {
                self.pred_navigated = true;
                self.sync_flags();
            }
        }
    }

    pub fn cycle_prev(&mut self) {
        if !self.candidates.is_empty() {
            self.selected = if self.selected == 0 {
                self.candidates.len() - 1
            } else {
                self.selected - 1
            };
            if self.mode == PopupMode::NextPredictions {
                self.pred_navigated = true;
                self.sync_flags();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_english_mode() {
        assert!(!SharedFlags::new().is_bangla());
        assert!(!TypingState::new().bangla_mode);
    }

    #[test]
    fn empty_buffer_and_next_word_popup_emit_bengali_digits() {
        // Empty buffer, no popup -> বাংলা digit
        assert_eq!(
            decide_digit_action(5, false, false, false, false, false, false, false, true),
            DigitDecision::EmitDigit(5)
        );
        // Empty buffer WITH Next-Word popup visible -> dismiss popup & output digit (e.g. আমি ১০০)
        for d in 0..=9 {
            assert_eq!(
                decide_digit_action(d, false, false, true, false, false, false, false, true),
                DigitDecision::EmitDigit(d)
            );
        }
        assert_eq!(format_digit(1, true), "১");
        assert_eq!(format_digit(0, true), "০");
        assert_eq!(format_digit(9, true), "৯");
        // When Bangla Numerals toggled OFF -> pass through English digits & dismiss predictions.
        assert_eq!(
            decide_digit_action(1, false, false, true, false, false, false, false, false),
            DigitDecision::PassThrough {
                dismiss_predictions: true
            }
        );
        assert_eq!(format_digit(7, false), "7");
    }

    #[test]
    fn composing_top_row_vs_numpad_digits() {
        // Top-row 1..5 select candidates while composing.
        for d in 1..=5 {
            assert_eq!(
                decide_digit_action(d, false, true, false, false, false, false, false, true),
                DigitDecision::SelectCandidate(d)
            );
        }
        // Top-row 6..9 and 0 commit highlighted candidate + emit digit.
        for d in [0, 6, 7, 8, 9] {
            assert_eq!(
                decide_digit_action(d, false, true, false, false, false, false, false, true),
                DigitDecision::CommitAndDigit(d)
            );
        }
        // Numpad 0..9 ALWAYS emit digit (never select candidate 1..5).
        for d in 0..=9 {
            assert_eq!(
                decide_digit_action(d, true, true, false, false, false, false, false, true),
                DigitDecision::CommitAndDigit(d)
            );
            assert_eq!(
                decide_digit_action(d, true, false, true, false, false, false, false, true),
                DigitDecision::EmitDigit(d)
            );
        }
    }

    #[test]
    fn shifted_symbols_and_shortcuts_passthrough() {
        // Shift+1 (!) passes through cleanly when not composing.
        assert_eq!(
            decide_digit_action(1, false, false, false, true, false, false, false, true),
            DigitDecision::PassThrough {
                dismiss_predictions: false
            }
        );
        assert_eq!(shifted_digit_symbol(b'1' as u16), Some('!'));
        assert_eq!(shifted_digit_symbol(b'2' as u16), Some('@'));
        assert_eq!(shifted_digit_symbol(b'3' as u16), Some('#'));
        assert_eq!(shifted_digit_symbol(b'6' as u16), None); // ^ handled as chandrabindu
        // Ctrl+1..9 (browser tab switching), Alt+1, Win+1 always pass through.
        assert_eq!(
            decide_digit_action(1, false, true, false, false, true, false, false, true),
            DigitDecision::PassThrough {
                dismiss_predictions: false
            }
        );
        assert_eq!(
            decide_digit_action(2, false, false, true, false, false, true, false, true),
            DigitDecision::PassThrough {
                dismiss_predictions: false
            }
        );
        assert_eq!(
            decide_digit_action(3, false, false, false, false, false, false, true, true),
            DigitDecision::PassThrough {
                dismiss_predictions: false
            }
        );
    }

    #[test]
    fn smart_decimal_point_logic() {
        // After a digit (`10.50` -> `১০.৫০`), `.` stays literal `.`.
        assert_eq!(resolve_period_output(false, true), ".");
        // Numpad decimal always emits literal `.`.
        assert_eq!(resolve_period_output(true, false), ".");
        assert_eq!(resolve_period_output(true, true), ".");
        // Normal prose text emits Bengali dari `।`.
        assert_eq!(resolve_period_output(false, false), "\u{0964}");
    }
}
