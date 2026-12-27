//! Dedicated low-level hook thread (`WH_KEYBOARD_LL` + `WH_MOUSE_LL`).
//!
//! Safety guarantees:
//! - Runs on its own thread with NO database, COM, or UI work inside callbacks.
//! - Immediately passes through all `LLKHF_INJECTED` events so `SendInput` never loops.
//! - Never swallows modifier-up events (`Shift`, `Ctrl`, `Alt`, `Win`) or system shortcuts.
//! - All C ABI callbacks are wrapped in `std::panic::catch_unwind`.
//! - Hooks are stored inside RAII guards so `UnhookWindowsHookEx` always runs on exit.
//! - `Ctrl+Alt+Shift+Esc` triggers immediate fail-safe shutdown.

use crate::state::{
    AppEvent, DigitDecision, FLAGS, decide_digit_action, post_event, shifted_digit_symbol,
};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::SyncSender;
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL, VK_DOWN,
    VK_ESCAPE, VK_F12, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1, VK_OEM_2,
    VK_OEM_7, VK_OEM_COMMA, VK_OEM_PERIOD, VK_RETURN, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN,
};

static HOOK_TX: OnceLock<SyncSender<AppEvent>> = OnceLock::new();

// Lock-free popup screen rectangle so left-clicks on candidates are NOT treated as focus loss.
static POPUP_LEFT: AtomicI32 = AtomicI32::new(0);
static POPUP_TOP: AtomicI32 = AtomicI32::new(0);
static POPUP_RIGHT: AtomicI32 = AtomicI32::new(0);
static POPUP_BOTTOM: AtomicI32 = AtomicI32::new(0);

pub fn set_popup_rect(left: i32, top: i32, right: i32, bottom: i32) {
    POPUP_LEFT.store(left, Ordering::Relaxed);
    POPUP_TOP.store(top, Ordering::Relaxed);
    POPUP_RIGHT.store(right, Ordering::Relaxed);
    POPUP_BOTTOM.store(bottom, Ordering::Relaxed);
}

pub fn clear_popup_rect() {
    POPUP_RIGHT.store(0, Ordering::Relaxed);
    POPUP_LEFT.store(0, Ordering::Relaxed);
}

/// RAII guard guaranteeing `UnhookWindowsHookEx` runs on normal exit or panic unwind.
struct HookGuard(HHOOK);

impl Drop for HookGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWindowsHookEx(self.0);
            }
        }
    }
}

/// Spawn the dedicated hook thread and return its join handle.
pub fn spawn_hook_thread(tx: SyncSender<AppEvent>) -> JoinHandle<()> {
    let _ = HOOK_TX.set(tx);
    thread::Builder::new()
        .name("borno-hook".into())
        .spawn(|| unsafe {
            let tid = GetCurrentThreadId();
            FLAGS.hook_thread_id.store(tid, Ordering::Relaxed);

            let kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0)
                .ok()
                .map(HookGuard);
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0)
                .ok()
                .map(HookGuard);

            if kb_hook.is_none() {
                FLAGS.emergency_exit.store(true, Ordering::Relaxed);
                return;
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).into() {
                if FLAGS.emergency_exit.load(Ordering::Relaxed) {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Explicit drop ensures deterministic unhooking before thread exit.
            drop(mouse_hook);
            drop(kb_hook);
            FLAGS.hook_thread_id.store(0, Ordering::Relaxed);
        })
        .expect("spawn borno-hook thread")
}

/// Signal the hook thread's message loop to exit cleanly.
pub fn stop_hook_thread() {
    FLAGS.set_has_buffer(false);
    FLAGS.set_has_predictions(false);
    FLAGS.set_bangla(false);
    let tid = FLAGS.hook_thread_id.load(Ordering::Relaxed);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

#[inline]
fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

#[inline]
fn caps_on() -> bool {
    unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 }
}

#[inline]
fn numlock_on() -> bool {
    unsafe { (GetKeyState(VK_NUMLOCK.0 as i32) & 1) != 0 }
}

extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let result = std::panic::catch_unwind(|| unsafe {
        if code < 0 || FLAGS.emergency_exit.load(Ordering::Relaxed) {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);

        // NEVER intercept injected events (prevents SendInput feedback loops).
        if (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let msg = wparam.0 as u32;
        // NEVER swallow key-up events (guarantees modifiers never get stuck).
        if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let Some(tx) = HOOK_TX.get() else {
            return CallNextHookEx(None, code, wparam, lparam);
        };

        let vk = kb.vkCode as u16;
        let ctrl = key_down(VK_CONTROL.0 as i32);
        let alt = key_down(VK_MENU.0 as i32);
        let shift = key_down(VK_SHIFT.0 as i32);
        let win = key_down(VK_LWIN.0 as i32) || key_down(VK_RWIN.0 as i32);

        // Fail-safe emergency exit: Ctrl+Alt+Shift+Esc
        if vk == VK_ESCAPE.0 && ctrl && alt && shift {
            FLAGS.emergency_exit.store(true, Ordering::Relaxed);
            FLAGS.set_has_buffer(false);
            FLAGS.set_has_predictions(false);
            post_event(tx, AppEvent::EmergencyExit);
            return LRESULT(1);
        }

        // Primary global mode toggle: F12 (respects ToggleHotkey setting)
        let hotkey_mode = FLAGS.toggle_hotkey();
        if matches!(
            hotkey_mode,
            core_engine::ToggleHotkey::Both | core_engine::ToggleHotkey::F12
        ) && vk == VK_F12.0
            && !ctrl
            && !alt
            && !win
            && !shift
        {
            post_event(tx, AppEvent::ToggleMode);
            return LRESULT(1);
        }

        // Secondary global mode toggle: Ctrl+Space (respects ToggleHotkey setting)
        if matches!(
            hotkey_mode,
            core_engine::ToggleHotkey::Both | core_engine::ToggleHotkey::CtrlSpace
        ) && vk == VK_SPACE.0
            && ctrl
            && !alt
            && !win
            && !shift
        {
            post_event(tx, AppEvent::ToggleMode);
            return LRESULT(1);
        }

        // NEVER interfere with Ctrl/Alt/Win shortcuts (Ctrl+C/V/A/Z, Ctrl+1..9, Alt+Tab, Win+...).
        if ctrl || alt || win {
            FLAGS.set_last_was_digit(false);
            if FLAGS.has_buffer() || FLAGS.has_predictions() {
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::FocusLostOrNav);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // English passthrough mode.
        if !FLAGS.is_bangla() {
            return CallNextHookEx(None, code, wparam, lparam);
        }

        let has_buf = FLAGS.has_buffer();
        let has_pred = FLAGS.has_predictions();
        let pred_nav = FLAGS.pred_navigated();

        // Alphabet keys a-z / A-Z (case-sensitive for Avro phonetic!).
        if (b'A' as u16..=b'Z' as u16).contains(&vk) {
            let uppercase = shift ^ caps_on();
            let base = (vk as u8) as char;
            let ch = if uppercase { base } else { base.to_ascii_lowercase() };
            // Optimistically mark buffer non-empty so an immediate Space/Enter is never raced.
            FLAGS.set_has_buffer(true);
            FLAGS.set_has_predictions(false);
            FLAGS.set_pred_navigated(false);
            FLAGS.set_last_was_digit(false);
            post_event(tx, AppEvent::Char(ch));
            return LRESULT(1);
        }

        // Apostrophe `'` (unshifted VK_OEM_7) -> composing buffer
        if vk == VK_OEM_7.0 && !shift {
            FLAGS.set_has_buffer(true);
            FLAGS.set_has_predictions(false);
            FLAGS.set_pred_navigated(false);
            FLAGS.set_last_was_digit(false);
            post_event(tx, AppEvent::Char('\''));
            return LRESULT(1);
        }

        // Caret `^` (Shift + 6) -> composing buffer (Avro chandrabindu)
        if vk == b'6' as u16 && shift {
            FLAGS.set_has_buffer(true);
            FLAGS.set_has_predictions(false);
            FLAGS.set_pred_navigated(false);
            FLAGS.set_last_was_digit(false);
            post_event(tx, AppEvent::Char('^'));
            return LRESULT(1);
        }

        // Shifted top-row digit symbols (`!`, `@`, `#`, `$`, `%`, `&`, `*`, `(`, `)`)
        if shift && let Some(sym) = shifted_digit_symbol(vk) {
            FLAGS.set_last_was_digit(false);
            if has_buf {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::Punct(sym));
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Top-row digits (0-9) and Numpad digits (VK_NUMPAD0..9 when NumLock is ON)
        let digit_info = if (b'0' as u16..=b'9' as u16).contains(&vk) && !shift {
            Some(((vk - b'0' as u16) as u8, false))
        } else if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&vk) && !shift && numlock_on() {
            Some(((vk - VK_NUMPAD0.0) as u8, true))
        } else {
            None
        };
        if let Some((digit, is_numpad)) = digit_info {
            match decide_digit_action(
                digit,
                is_numpad,
                has_buf,
                has_pred,
                shift,
                ctrl,
                alt,
                win,
                FLAGS.is_bangla_numerals(),
            ) {
                DigitDecision::SelectCandidate(d) => {
                    FLAGS.set_has_buffer(false);
                    FLAGS.set_has_predictions(false);
                    FLAGS.set_pred_navigated(false);
                    FLAGS.set_last_was_digit(false);
                    post_event(tx, AppEvent::SelectDigit(d));
                    return LRESULT(1);
                }
                DigitDecision::EmitDigit(d) => {
                    FLAGS.set_has_predictions(false);
                    FLAGS.set_pred_navigated(false);
                    FLAGS.set_last_was_digit(true);
                    post_event(tx, AppEvent::EmitDigit(d));
                    return LRESULT(1);
                }
                DigitDecision::CommitAndDigit(d) => {
                    FLAGS.set_has_buffer(false);
                    FLAGS.set_has_predictions(false);
                    FLAGS.set_pred_navigated(false);
                    FLAGS.set_last_was_digit(true);
                    post_event(tx, AppEvent::CommitAndDigit(d));
                    return LRESULT(1);
                }
                DigitDecision::PassThrough {
                    dismiss_predictions,
                } => {
                    if dismiss_predictions {
                        FLAGS.set_has_predictions(false);
                        FLAGS.set_pred_navigated(false);
                        post_event(tx, AppEvent::DismissPredictions);
                    }
                    // Track digits even when Bangla numerals are toggled OFF so `10.50` stays decimal.
                    FLAGS.set_last_was_digit(!shift && !ctrl && !alt && !win);
                    return CallNextHookEx(None, code, wparam, lparam);
                }
            }
        }

        // Numpad decimal point (VK_DECIMAL when NumLock is ON) -> always literal `.`
        if vk == VK_DECIMAL.0 && !shift && numlock_on() {
            FLAGS.set_last_was_digit(false);
            if has_buf {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::LiteralDecimal);
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Backspace
        if vk == VK_BACK.0 {
            FLAGS.set_last_was_digit(false);
            if has_buf {
                post_event(tx, AppEvent::Backspace);
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Space (commits composing candidate, or navigated Next-Word prediction)
        if vk == VK_SPACE.0 {
            FLAGS.set_last_was_digit(false);
            if has_buf || (has_pred && pred_nav) {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::Space);
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Enter (commits composing candidate, or navigated Next-Word prediction)
        if vk == VK_RETURN.0 {
            FLAGS.set_last_was_digit(false);
            if has_buf || (has_pred && pred_nav) {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::Enter);
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Escape
        if vk == VK_ESCAPE.0 {
            FLAGS.set_last_was_digit(false);
            if has_buf || has_pred {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::Escape);
                return LRESULT(1);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Candidate cycling: Up / Down / Tab / Shift+Tab (supports composing AND Next-Word popup)
        if vk == VK_UP.0 && (has_buf || has_pred) {
            if has_pred {
                FLAGS.set_pred_navigated(true);
            }
            post_event(tx, AppEvent::PrevCandidate);
            return LRESULT(1);
        }
        if vk == VK_DOWN.0 && (has_buf || has_pred) {
            if has_pred {
                FLAGS.set_pred_navigated(true);
            }
            post_event(tx, AppEvent::NextCandidate);
            return LRESULT(1);
        }
        if vk == VK_TAB.0 && (has_buf || has_pred) {
            if has_pred {
                FLAGS.set_pred_navigated(true);
            }
            post_event(
                tx,
                if shift {
                    AppEvent::PrevCandidate
                } else {
                    AppEvent::NextCandidate
                },
            );
            return LRESULT(1);
        }

        // Colon `:` (Shift + ;) -> starts `:keyword` emoji search when emoji suggestions are enabled.
        if vk == VK_OEM_1.0 && shift && !has_buf && FLAGS.is_emoji_suggestions() {
            FLAGS.set_has_buffer(true);
            FLAGS.set_has_predictions(false);
            FLAGS.set_pred_navigated(false);
            FLAGS.set_last_was_digit(false);
            post_event(tx, AppEvent::Char(':'));
            return LRESULT(1);
        }

        // Smart punctuation (`.` `,` `?` `;` `:`) — note `!` handled above via shifted_digit_symbol
        let punct = match (vk, shift) {
            (v, false) if v == VK_OEM_PERIOD.0 => Some('.'),
            (v, false) if v == VK_OEM_COMMA.0 => Some(','),
            (v, false) if v == VK_OEM_1.0 => Some(';'),
            (v, true) if v == VK_OEM_1.0 => Some(':'),
            (v, true) if v == VK_OEM_2.0 => Some('?'),
            _ => None,
        };
        if let Some(ch) = punct {
            let prev_digit = FLAGS.last_was_digit();
            FLAGS.set_last_was_digit(false);
            if has_buf {
                FLAGS.set_has_buffer(false);
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::Punct(ch));
                return LRESULT(1);
            }
            if ch == '.' {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                if prev_digit {
                    post_event(tx, AppEvent::LiteralDecimal);
                } else {
                    post_event(tx, AppEvent::BanglaPeriod);
                }
                return LRESULT(1);
            }
            if has_pred {
                FLAGS.set_has_predictions(false);
                FLAGS.set_pred_navigated(false);
                post_event(tx, AppEvent::DismissPredictions);
            }
            return CallNextHookEx(None, code, wparam, lparam);
        }

        // Any other navigation/editing key dismisses stale predictions without blocking input.
        FLAGS.set_last_was_digit(false);
        if !has_buf && has_pred {
            FLAGS.set_has_predictions(false);
            FLAGS.set_pred_navigated(false);
            post_event(tx, AppEvent::DismissPredictions);
        }

        CallNextHookEx(None, code, wparam, lparam)
    });

    result.unwrap_or_else(|_| unsafe { CallNextHookEx(None, code, wparam, lparam) })
}

extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let result = std::panic::catch_unwind(|| unsafe {
        if code >= 0 && !FLAGS.emergency_exit.load(Ordering::Relaxed) {
            let msg = wparam.0 as u32;
            if (msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN)
                && (FLAGS.has_buffer() || FLAGS.has_predictions())
                && let Some(tx) = HOOK_TX.get()
            {
                let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                let l = POPUP_LEFT.load(Ordering::Relaxed);
                let t = POPUP_TOP.load(Ordering::Relaxed);
                let r = POPUP_RIGHT.load(Ordering::Relaxed);
                let b = POPUP_BOTTOM.load(Ordering::Relaxed);
                let inside_popup = r > l && ms.pt.x >= l && ms.pt.x <= r && ms.pt.y >= t && ms.pt.y <= b;
                if !inside_popup {
                    post_event(tx, AppEvent::FocusLostOrNav);
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    });

    result.unwrap_or_else(|_| unsafe { CallNextHookEx(None, code, wparam, lparam) })
}
