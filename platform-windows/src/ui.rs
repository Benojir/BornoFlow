//! Main UI/engine thread: System Tray icon, non-focus-stealing floating candidate
//! popup (`WS_EX_NOACTIVATE`), transient mode badge, and `SetWinEventHook`.

use crate::caret::{CaretAnchor, CaretResolver, monitor_work_area, place_popup};
use crate::hooks;
use crate::inject::send_unicode_text;
use crate::settings;
use crate::state::{
    AppEvent, FLAGS, PopupMode, TypingState, WM_APP_EVENT, WM_CONFIG_CHANGED, WM_TRAY_ICON,
    format_digit, post_event, resolve_period_output,
};
use crate::theme::{ICON_ID_TRAY_BN, ICON_ID_TRAY_EN, Palette, create_tray_icon, load_embedded_icon};
use core_engine::{BornoEngine, CandidateSource, ThemeMode};
use std::cell::RefCell;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, SyncSender};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, DT_LEFT, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION,
    FW_BOLD, FW_NORMAL, FW_SEMIBOLD, FillRect, GetTextExtentPoint32W, InvalidateRect, PAINTSTRUCT,
    PS_SOLID, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetClientRect, GetCursorPos,
    GetMessageW, GetSystemMetrics, HICON, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PostQuitMessage,
    RegisterClassW, SM_CXSMICON, SM_CYSMICON, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WM_COMMAND, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_PAINT, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const TRAY_ID: u32 = 1;
const IDM_TOGGLE: usize = 1001;
const IDM_RELOAD: usize = 1002;
const IDM_EXIT: usize = 1003;
const IDM_BANGLA_NUMERALS: usize = 1004;
const IDM_SETTINGS: usize = 1005;
const TIMER_BADGE_HIDE: usize = 2001;
const BADGE_DURATION_MS: u32 = 800;

static EVENT_TX: OnceLock<SyncSender<AppEvent>> = OnceLock::new();

thread_local! {
    static APP: RefCell<Option<AppContext>> = const { RefCell::new(None) };
}

struct ComGuard;
impl ComGuard {
    fn init() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Self
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct WinEventGuard(HWINEVENTHOOK);
impl Drop for WinEventGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct RowHitRect {
    top: i32,
    bottom: i32,
    index: usize,
}

struct AppContext {
    engine: BornoEngine,
    state: TypingState,
    caret: CaretResolver,
    palette: Palette,
    theme_mode: ThemeMode,
    popup_font_size: u16,
    msg_hwnd: HWND,
    popup_hwnd: HWND,
    badge_hwnd: HWND,
    icon_bn: HICON,
    icon_en: HICON,
    rx: Receiver<AppEvent>,
    row_rects: Vec<RowHitRect>,
    badge_bangla: bool,
}

impl AppContext {
    fn dpi_scale(hwnd: HWND) -> f32 {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    fn apply_rounded_corners(hwnd: HWND) {
        let pref = DWMWCP_ROUND;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const _,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }

    fn current_icon(&self) -> HICON {
        if self.state.bangla_mode {
            self.icon_bn
        } else {
            self.icon_en
        }
    }

    fn tray_tooltip(&self) -> [u16; 128] {
        let text = if self.state.bangla_mode {
            "BornoFlow: বাংলা (F12 / Ctrl+Space)"
        } else {
            "BornoFlow: EN (F12 / Ctrl+Space)"
        };
        let mut buf = [0u16; 128];
        for (i, u) in text.encode_utf16().take(127).enumerate() {
            buf[i] = u;
        }
        buf
    }

    fn add_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.msg_hwnd,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: self.current_icon(),
            szTip: self.tray_tooltip(),
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn update_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.msg_hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: self.current_icon(),
            szTip: self.tray_tooltip(),
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.msg_hwnd,
            uID: TRAY_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn show_tray_menu(&self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let toggle_label = if self.state.bangla_mode {
                w!("Switch to English (F12 / Ctrl+Space)")
            } else {
                w!("Switch to বাংলা (F12 / Ctrl+Space)")
            };
            let _ = AppendMenuW(menu, MF_STRING, IDM_TOGGLE, toggle_label);
            let num_flags = MF_STRING
                | if self.state.bangla_numerals {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            let _ = AppendMenuW(menu, num_flags, IDM_BANGLA_NUMERALS, w!("Bangla Numerals (০-৯)"));
            let _ = AppendMenuW(menu, MF_STRING, IDM_SETTINGS, w!("Settings..."));
            let _ = AppendMenuW(menu, MF_STRING, IDM_RELOAD, w!("Reload Engine"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, IDM_EXIT, w!("Exit BornoFlow"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.msg_hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.msg_hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }

    fn show_mode_badge(&mut self) {
        self.badge_bangla = self.state.bangla_mode;
        let scale = Self::dpi_scale(self.badge_hwnd);
        let w = (104.0 * scale).round() as i32;
        let h = (42.0 * scale).round() as i32;
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let work = monitor_work_area(pt.x, pt.y);
        let x = work.right - w - (24.0 * scale).round() as i32;
        let y = work.bottom - h - (24.0 * scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(
                self.badge_hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(self.badge_hwnd), None, false);
            let _ = ShowWindow(self.badge_hwnd, SW_SHOWNOACTIVATE);
            let _ = KillTimer(Some(self.msg_hwnd), TIMER_BADGE_HIDE);
            let _ = SetTimer(Some(self.msg_hwnd), TIMER_BADGE_HIDE, BADGE_DURATION_MS, None);
        }
    }

    fn hide_mode_badge(&self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), TIMER_BADGE_HIDE);
            let _ = ShowWindow(self.badge_hwnd, SW_HIDE);
        }
    }

    fn hide_popup(&mut self) {
        hooks::clear_popup_rect();
        self.row_rects.clear();
        unsafe {
            let _ = ShowWindow(self.popup_hwnd, SW_HIDE);
        }
    }

    fn refresh_anchor(&mut self) {
        let a = self.caret.resolve();
        self.state.anchor_x = a.x;
        self.state.anchor_y = a.y;
        self.state.anchor_line_h = a.line_h;
        self.state.anchor_valid = true;
    }

    fn apply_config(&mut self) {
        if let Ok(cfg) = self.engine.get_config() {
            self.state.bangla_numerals = cfg.bangla_numerals;
            self.state.emoji_suggestions = cfg.emoji_suggestions;
            self.state.toggle_hotkey = cfg.toggle_hotkey;
            self.theme_mode = cfg.theme;
            self.popup_font_size = cfg.popup_font_size;
            self.palette = Palette::for_mode(cfg.theme);
            if !cfg.next_word_prediction && self.state.mode == PopupMode::NextPredictions {
                self.state.clear_popup(false);
                self.hide_popup();
            }
            self.state.sync_flags();
            if self.state.mode != PopupMode::Hidden {
                self.show_or_update_popup();
            }
        }
    }

    fn measure_popup_size(&self) -> (i32, i32) {
        let scale = Self::dpi_scale(self.popup_hwnd);
        let bn_px = (self.popup_font_size as f32 + 3.0) * scale;
        let header_h = (30.0 * scale).round() as i32;
        let row_h = ((self.popup_font_size as f32 + 18.0) * scale).round() as i32;
        let pad_v = (6.0 * scale).round() as i32;
        let min_w = (220.0 * scale).round() as i32;
        let max_w = (480.0 * scale).round() as i32;

        let mut max_text_w = 0i32;
        unsafe {
            let hdc = windows::Win32::Graphics::Gdi::GetDC(Some(self.popup_hwnd));
            let bn_font = CreateFontW(
                -bn_px.round() as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Nirmala UI"),
            );
            let old = SelectObject(hdc, bn_font.into());
            for c in &self.state.candidates {
                let u16s: Vec<u16> = c.text.encode_utf16().collect();
                let mut sz = SIZE::default();
                let _ = GetTextExtentPoint32W(hdc, &u16s, &mut sz);
                if sz.cx > max_text_w {
                    max_text_w = sz.cx;
                }
            }
            let buf_u16: Vec<u16> = self.state.buffer.encode_utf16().collect();
            let mut bsz = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &buf_u16, &mut bsz);
            max_text_w = max_text_w.max(bsz.cx);

            SelectObject(hdc, old);
            let _ = DeleteObject(bn_font.into());
            let _ = windows::Win32::Graphics::Gdi::ReleaseDC(Some(self.popup_hwnd), hdc);
        }

        let extra_chrome = (118.0 * scale).round() as i32;
        let w = (max_text_w + extra_chrome).clamp(min_w, max_w);
        let rows = self.state.candidates.len().max(1) as i32;
        let h = header_h + rows * row_h + pad_v * 2;
        (w, h)
    }

    fn show_or_update_popup(&mut self) {
        if self.state.mode == PopupMode::Hidden || self.state.candidates.is_empty() {
            self.hide_popup();
            return;
        }
        if !self.state.anchor_valid {
            self.refresh_anchor();
        }
        let scale = Self::dpi_scale(self.popup_hwnd);
        let (w, h) = self.measure_popup_size();
        let gap = (6.0 * scale).round() as i32;
        let anchor = CaretAnchor {
            x: self.state.anchor_x,
            y: self.state.anchor_y,
            line_h: self.state.anchor_line_h,
        };
        let (x, y) = place_popup(anchor, w, h, gap);
        hooks::set_popup_rect(x, y, x + w, y + h);

        unsafe {
            let _ = SetWindowPos(
                self.popup_hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(self.popup_hwnd), None, false);
            let _ = ShowWindow(self.popup_hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn refresh_suggestions(&mut self) {
        if self.state.buffer.is_empty() {
            self.state.clear_popup(false);
            self.hide_popup();
            return;
        }
        let prev = self.state.prev_word.as_deref();
        match self.engine.suggest(&self.state.buffer, prev, 5) {
            Ok(resp) => {
                self.state.candidates = resp.candidates;
                self.state.selected = 0;
                self.state.mode = if self.state.candidates.is_empty() {
                    PopupMode::Hidden
                } else {
                    PopupMode::Composing
                };
                self.state.sync_flags();
                self.show_or_update_popup();
            }
            Err(_) => {
                self.state.clear_popup(false);
                self.hide_popup();
            }
        }
    }

    fn show_next_predictions(&mut self, prev_bangla: &str) {
        match self.engine.predict_next(prev_bangla, 5) {
            Ok(preds) if !preds.is_empty() => {
                self.state.buffer.clear();
                self.state.candidates = preds;
                self.state.selected = 0;
                self.state.mode = PopupMode::NextPredictions;
                self.state.anchor_valid = false; // re-anchor after committed word
                self.state.sync_flags();
                self.show_or_update_popup();
            }
            _ => {
                self.state.clear_popup(false);
                self.hide_popup();
            }
        }
    }

    fn commit_candidate(&mut self, index: usize, trailing: &str, show_next: bool, clear_prev_on_punct: bool) {
        let Some(cand) = self.state.candidates.get(index).cloned() else {
            self.state.clear_popup(false);
            self.hide_popup();
            return;
        };

        let was_composing = self.state.mode == PopupMode::Composing;
        let roman = if was_composing {
            self.state.buffer.clone()
        } else {
            String::new()
        };
        let prev_ctx = self.state.prev_word.clone();

        // Output text atomically before SQLite learning so typing feels instantaneous.
        let mut out = cand.text.clone();
        out.push_str(trailing);
        send_unicode_text(&out);

        if was_composing && !roman.is_empty() {
            let _ = self.engine.commit(&roman, &cand.text, prev_ctx.as_deref());
        } else if !was_composing && !cand.text.is_empty() {
            // Boost bigram learning when user actively picks a predicted next word.
            let _ = self.engine.commit(&cand.text, &cand.text, prev_ctx.as_deref());
        }

        if clear_prev_on_punct {
            self.state.clear_popup(true);
            self.hide_popup();
        } else {
            self.state.prev_word = Some(cand.text.clone());
            if show_next {
                self.show_next_predictions(&cand.text);
            } else {
                self.state.clear_popup(false);
                self.hide_popup();
            }
        }
    }

    fn drain_events(&mut self) {
        let mut events = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            events.push(ev);
        }
        for ev in events {
            self.handle_event(ev);
        }
    }

    fn handle_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::EmergencyExit => {
                self.state.clear_popup(true);
                self.hide_popup();
                self.hide_mode_badge();
                unsafe {
                    PostQuitMessage(0);
                }
            }
            AppEvent::ToggleMode => {
                if !self.state.buffer.is_empty() {
                    let raw = self.state.buffer.clone();
                    send_unicode_text(&raw);
                }
                self.state.bangla_mode = !self.state.bangla_mode;
                self.state.last_was_digit = false;
                self.state.clear_popup(true);
                self.hide_popup();
                self.update_tray_icon();
                self.show_mode_badge();
            }
            AppEvent::Char(ch) => {
                if !self.state.bangla_mode {
                    return;
                }
                self.state.last_was_digit = false;
                if self.state.buffer.is_empty() {
                    self.state.anchor_valid = false;
                }
                self.state.buffer.push(ch);
                self.refresh_suggestions();
            }
            AppEvent::Backspace => {
                self.state.last_was_digit = false;
                if self.state.buffer.is_empty() {
                    self.state.clear_popup(false);
                    self.hide_popup();
                    return;
                }
                self.state.buffer.pop();
                self.refresh_suggestions();
            }
            AppEvent::Space => {
                self.state.last_was_digit = false;
                if matches!(self.state.mode, PopupMode::Composing | PopupMode::NextPredictions)
                    && !self.state.candidates.is_empty()
                {
                    self.commit_candidate(self.state.selected, " ", true, false);
                } else {
                    self.state.clear_popup(false);
                    self.hide_popup();
                }
            }
            AppEvent::Enter => {
                self.state.last_was_digit = false;
                if matches!(self.state.mode, PopupMode::Composing | PopupMode::NextPredictions)
                    && !self.state.candidates.is_empty()
                {
                    self.commit_candidate(self.state.selected, "", false, true);
                } else {
                    self.state.clear_popup(true);
                    self.hide_popup();
                }
            }
            AppEvent::SelectDigit(d) => {
                self.state.last_was_digit = false;
                let idx = (d - 1) as usize;
                if self.state.mode == PopupMode::Composing && idx < self.state.candidates.len() {
                    self.commit_candidate(idx, " ", true, false);
                } else {
                    let text = format_digit(d, self.state.bangla_numerals);
                    send_unicode_text(&text);
                    self.state.last_was_digit = true;
                    self.state.clear_popup(false);
                    self.hide_popup();
                }
            }
            AppEvent::EmitDigit(d) => {
                let text = format_digit(d, self.state.bangla_numerals);
                send_unicode_text(&text);
                self.state.last_was_digit = true;
                self.state.clear_popup(true);
                self.hide_popup();
            }
            AppEvent::CommitAndDigit(d) => {
                let text = format_digit(d, self.state.bangla_numerals);
                if self.state.mode == PopupMode::Composing && !self.state.candidates.is_empty() {
                    self.commit_candidate(self.state.selected, &text, false, true);
                } else {
                    send_unicode_text(&text);
                    self.state.clear_popup(true);
                    self.hide_popup();
                }
                self.state.last_was_digit = true;
                self.state.sync_flags();
            }
            AppEvent::LiteralDecimal => {
                let dot = resolve_period_output(true, self.state.last_was_digit);
                self.state.last_was_digit = false;
                if self.state.mode == PopupMode::Composing && !self.state.candidates.is_empty() {
                    self.commit_candidate(self.state.selected, dot, false, true);
                } else {
                    send_unicode_text(dot);
                    self.state.clear_popup(true);
                    self.hide_popup();
                }
            }
            AppEvent::NextCandidate => {
                if !self.state.candidates.is_empty() {
                    self.state.cycle_next();
                    unsafe {
                        let _ = InvalidateRect(Some(self.popup_hwnd), None, false);
                    }
                }
            }
            AppEvent::PrevCandidate => {
                if !self.state.candidates.is_empty() {
                    self.state.cycle_prev();
                    unsafe {
                        let _ = InvalidateRect(Some(self.popup_hwnd), None, false);
                    }
                }
            }
            AppEvent::Escape => {
                self.state.last_was_digit = false;
                if self.state.mode == PopupMode::Composing && !self.state.buffer.is_empty() {
                    // Mixed English-Bangla convenience: Esc commits raw English buffer as-is.
                    let raw = self.state.buffer.clone();
                    send_unicode_text(&raw);
                    self.state.clear_popup(true);
                } else {
                    self.state.clear_popup(false);
                }
                self.hide_popup();
            }
            AppEvent::Punct(ch) => {
                let single = ch.to_string();
                let mapped = if ch == '.' {
                    resolve_period_output(false, false)
                } else {
                    &single
                };
                self.state.last_was_digit = false;
                let ends_sentence = matches!(ch, '.' | '?' | '!');
                if self.state.mode == PopupMode::Composing && !self.state.candidates.is_empty() {
                    self.commit_candidate(self.state.selected, mapped, false, ends_sentence);
                } else {
                    send_unicode_text(mapped);
                    self.state.clear_popup(ends_sentence);
                    self.hide_popup();
                }
            }
            AppEvent::BanglaPeriod => {
                let text = resolve_period_output(false, self.state.last_was_digit);
                self.state.last_was_digit = false;
                send_unicode_text(text);
                self.state.clear_popup(true);
                self.hide_popup();
            }
            AppEvent::DismissPredictions => {
                if self.state.mode == PopupMode::NextPredictions {
                    self.state.clear_popup(false);
                    self.hide_popup();
                }
            }
            AppEvent::FocusLostOrNav => {
                self.state.last_was_digit = false;
                self.state.clear_popup(true);
                self.hide_popup();
            }
        }
    }

    fn reload_engine(&mut self) {
        if let Ok(new_engine) = BornoEngine::discover() {
            self.engine = new_engine;
            self.state.clear_popup(true);
            self.hide_popup();
            self.show_mode_badge();
        }
    }

    fn paint_popup(&mut self, hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w <= 0 || h <= 0 {
                let _ = EndPaint(hwnd, &ps);
                return;
            }

            let mem_dc = CreateCompatibleDC(Some(hdc));
            let bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem_dc, bmp.into());

            let scale = Self::dpi_scale(hwnd);
            let p = self.palette;

            // Fill background.
            let bg_brush = CreateSolidBrush(COLORREF(p.bg));
            FillRect(mem_dc, &rc, bg_brush);
            let _ = DeleteObject(bg_brush.into());

            // Top header bar.
            let header_h = (30.0 * scale).round() as i32;
            let header_rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: header_h,
            };
            let hdr_brush = CreateSolidBrush(COLORREF(p.header_bg));
            FillRect(mem_dc, &header_rc, hdr_brush);
            let _ = DeleteObject(hdr_brush.into());

            // Subtle 1px divider under header.
            let div_rc = RECT {
                left: 0,
                top: header_h - 1,
                right: w,
                bottom: header_h,
            };
            let div_brush = CreateSolidBrush(COLORREF(p.border));
            FillRect(mem_dc, &div_rc, div_brush);
            let _ = DeleteObject(div_brush.into());

            // Fonts.
            let ui_font = CreateFontW(
                -(13.0 * scale).round() as i32,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let small_font = CreateFontW(
                -(11.0 * scale).round() as i32,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let bn_font = CreateFontW(
                -((self.popup_font_size as f32 + 3.0) * scale).round() as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Nirmala UI"),
            );
            let emoji_font = CreateFontW(
                -((self.popup_font_size as f32 + 2.0) * scale).round() as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI Emoji"),
            );

            SetBkMode(mem_dc, TRANSPARENT);
            let pad_x = (12.0 * scale).round() as i32;

            // Header left text: typed Roman buffer or "Next word".
            let old_font = SelectObject(mem_dc, ui_font.into());
            SetTextColor(mem_dc, COLORREF(p.header_text));
            let header_text = if self.state.mode == PopupMode::Composing {
                self.state.buffer.clone()
            } else {
                "Next word".into()
            };
            let mut hdr_u16: Vec<u16> = header_text.encode_utf16().collect();
            let mut hdr_txt_rc = RECT {
                left: pad_x,
                top: 0,
                right: w - (54.0 * scale).round() as i32,
                bottom: header_h,
            };
            DrawTextW(mem_dc, &mut hdr_u16, &mut hdr_txt_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

            // Header right pill badge (`BN` or `NEXT`).
            let pill_w = if self.state.mode == PopupMode::Composing {
                (30.0 * scale).round() as i32
            } else {
                (42.0 * scale).round() as i32
            };
            let pill_h = (18.0 * scale).round() as i32;
            let pill_x = w - pill_w - (10.0 * scale).round() as i32;
            let pill_y = (header_h - pill_h) / 2;
            let pill_brush = CreateSolidBrush(COLORREF(p.accent_pill));
            let pill_pen = CreatePen(PS_SOLID, 1, COLORREF(p.accent_pill));
            let old_b = SelectObject(mem_dc, pill_brush.into());
            let old_p = SelectObject(mem_dc, pill_pen.into());
            let _ = RoundRect(
                mem_dc,
                pill_x,
                pill_y,
                pill_x + pill_w,
                pill_y + pill_h,
                (6.0 * scale).round() as i32,
                (6.0 * scale).round() as i32,
            );
            SelectObject(mem_dc, old_b);
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(pill_brush.into());
            let _ = DeleteObject(pill_pen.into());

            SelectObject(mem_dc, small_font.into());
            SetTextColor(mem_dc, COLORREF(p.accent_pill_text));
            let badge_label = if self.state.mode == PopupMode::Composing {
                "BN"
            } else {
                "NEXT"
            };
            let mut b_u16: Vec<u16> = badge_label.encode_utf16().collect();
            let mut b_rc = RECT {
                left: pill_x,
                top: pill_y,
                right: pill_x + pill_w,
                bottom: pill_y + pill_h,
            };
            DrawTextW(
                mem_dc,
                &mut b_u16,
                &mut b_rc,
                windows::Win32::Graphics::Gdi::DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            // Candidate rows.
            let pad_v = (6.0 * scale).round() as i32;
            let row_h = ((self.popup_font_size as f32 + 18.0) * scale).round() as i32;
            let margin_x = (6.0 * scale).round() as i32;
            self.row_rects.clear();

            for (idx, cand) in self.state.candidates.iter().enumerate() {
                let top = header_h + pad_v + idx as i32 * row_h;
                let bottom = top + row_h;
                self.row_rects.push(RowHitRect { top, bottom, index: idx });

                let is_sel = idx == self.state.selected;
                if is_sel {
                    let sel_brush = CreateSolidBrush(COLORREF(p.accent_bg));
                    let sel_pen = CreatePen(PS_SOLID, 1, COLORREF(p.accent_bg));
                    let ob = SelectObject(mem_dc, sel_brush.into());
                    let op = SelectObject(mem_dc, sel_pen.into());
                    let _ = RoundRect(
                        mem_dc,
                        margin_x,
                        top + 1,
                        w - margin_x,
                        bottom - 1,
                        (8.0 * scale).round() as i32,
                        (8.0 * scale).round() as i32,
                    );
                    SelectObject(mem_dc, ob);
                    SelectObject(mem_dc, op);
                    let _ = DeleteObject(sel_brush.into());
                    let _ = DeleteObject(sel_pen.into());
                }

                // Index number (`1.` .. `5.`).
                SelectObject(mem_dc, ui_font.into());
                SetTextColor(mem_dc, COLORREF(if is_sel { p.accent_text } else { p.muted }));
                let num = format!("{}.", idx + 1);
                let mut num_u16: Vec<u16> = num.encode_utf16().collect();
                let mut num_rc = RECT {
                    left: pad_x,
                    top,
                    right: pad_x + (22.0 * scale).round() as i32,
                    bottom,
                };
                DrawTextW(mem_dc, &mut num_u16, &mut num_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                // Bengali / Snippet / Emoji candidate text.
                if cand.source == CandidateSource::Emoji {
                    SelectObject(mem_dc, emoji_font.into());
                } else {
                    SelectObject(mem_dc, bn_font.into());
                }
                SetTextColor(mem_dc, COLORREF(if is_sel { p.accent_text } else { p.text }));
                let mut txt_u16: Vec<u16> = cand.text.encode_utf16().collect();
                let mut txt_rc = RECT {
                    left: pad_x + (22.0 * scale).round() as i32,
                    top,
                    right: w - (56.0 * scale).round() as i32,
                    bottom,
                };
                DrawTextW(mem_dc, &mut txt_u16, &mut txt_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                // Subtle right-aligned source tag.
                let src_tag = match cand.source {
                    CandidateSource::User => "user",
                    CandidateSource::Snippet => "snip",
                    CandidateSource::Morphology => "morph",
                    CandidateSource::Fuzzy => "fix",
                    CandidateSource::Phonetic => "avro",
                    CandidateSource::Emoji => "emoji",
                    CandidateSource::Neural => "ai",
                    CandidateSource::Bigram => "",
                    CandidateSource::Dict => "",
                };
                if !src_tag.is_empty() {
                    SelectObject(mem_dc, small_font.into());
                    SetTextColor(mem_dc, COLORREF(if is_sel { p.accent_text } else { p.muted }));
                    let mut s_u16: Vec<u16> = src_tag.encode_utf16().collect();
                    let mut s_rc = RECT {
                        left: w - (54.0 * scale).round() as i32,
                        top,
                        right: w - pad_x,
                        bottom,
                    };
                    DrawTextW(mem_dc, &mut s_u16, &mut s_rc, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                }
            }

            // Outer 1px subtle border (looks crisp even on Windows 10).
            let border_pen = CreatePen(PS_SOLID, 1, COLORREF(p.border));
            let old_pen = SelectObject(mem_dc, border_pen.into());
            let hollow = windows::Win32::Graphics::Gdi::GetStockObject(
                windows::Win32::Graphics::Gdi::NULL_BRUSH,
            );
            let old_br = SelectObject(mem_dc, hollow);
            let _ = windows::Win32::Graphics::Gdi::Rectangle(mem_dc, 0, 0, w, h);
            SelectObject(mem_dc, old_br);
            SelectObject(mem_dc, old_pen);
            let _ = DeleteObject(border_pen.into());

            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(ui_font.into());
            let _ = DeleteObject(small_font.into());
            let _ = DeleteObject(bn_font.into());
            let _ = DeleteObject(emoji_font.into());

            let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem_dc);
            let _ = EndPaint(hwnd, &ps);
        }
    }

    fn paint_badge(&self, hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let scale = Self::dpi_scale(hwnd);
            let bg = if self.badge_bangla {
                self.palette.badge_bn_bg
            } else {
                self.palette.badge_en_bg
            };
            let brush = CreateSolidBrush(COLORREF(bg));
            FillRect(hdc, &rc, brush);
            let _ = DeleteObject(brush.into());

            let font = CreateFontW(
                -(19.0 * scale).round() as i32,
                0,
                0,
                0,
                if self.badge_bangla {
                    FW_NORMAL.0 as i32
                } else {
                    FW_BOLD.0 as i32
                },
                0,
                0,
                0,
                FONT_CHARSET(0),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                if self.badge_bangla {
                    w!("Nirmala UI")
                } else {
                    w!("Segoe UI")
                },
            );
            let old_f = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(self.palette.badge_fg));
            let label = if self.badge_bangla { "বাংলা" } else { "EN" };
            let mut u16s: Vec<u16> = label.encode_utf16().collect();
            DrawTextW(
                hdc,
                &mut u16s,
                &mut rc,
                windows::Win32::Graphics::Gdi::DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(hdc, old_f);
            let _ = DeleteObject(font.into());
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let _ = std::panic::catch_unwind(|| {
        if event == EVENT_SYSTEM_FOREGROUND
            && (FLAGS.has_buffer() || FLAGS.has_predictions())
            && let Some(tx) = EVENT_TX.get()
        {
            post_event(tx, AppEvent::FocusLostOrNav);
        }
    });
}

extern "system" fn msg_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let res = std::panic::catch_unwind(|| unsafe {
        match msg {
            WM_APP_EVENT => {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.drain_events();
                    }
                });
                LRESULT(0)
            }
            WM_TRAY_ICON => {
                let mouse_msg = (lparam.0 & 0xFFFF) as u32;
                if mouse_msg == WM_RBUTTONUP {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow().as_ref() {
                            app.show_tray_menu();
                        }
                    });
                } else if mouse_msg == WM_LBUTTONUP {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.handle_event(AppEvent::ToggleMode);
                        }
                    });
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let cmd = wparam.0 & 0xFFFF;
                match cmd {
                    IDM_TOGGLE => {
                        APP.with(|cell| {
                            if let Some(app) = cell.borrow_mut().as_mut() {
                                app.handle_event(AppEvent::ToggleMode);
                            }
                        });
                    }
                    IDM_BANGLA_NUMERALS => {
                        APP.with(|cell| {
                            if let Some(app) = cell.borrow_mut().as_mut() {
                                app.state.bangla_numerals = !app.state.bangla_numerals;
                                app.state.sync_flags();
                                if let Ok(mut cfg) = app.engine.get_config() {
                                    cfg.bangla_numerals = app.state.bangla_numerals;
                                    let _ = app.engine.save_config(cfg);
                                }
                            }
                        });
                    }
                    IDM_SETTINGS => {
                        let pair = APP.with(|cell| {
                            cell.borrow()
                                .as_ref()
                                .map(|app| (app.msg_hwnd, app.engine.clone()))
                        });
                        if let Some((notify_hwnd, eng)) = pair {
                            settings::open_settings_window(notify_hwnd, eng);
                        }
                    }
                    IDM_RELOAD => {
                        APP.with(|cell| {
                            if let Some(app) = cell.borrow_mut().as_mut() {
                                app.reload_engine();
                            }
                        });
                    }
                    IDM_EXIT => {
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_BADGE_HIDE {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow().as_ref() {
                            app.hide_mode_badge();
                        }
                    });
                }
                LRESULT(0)
            }
            WM_CONFIG_CHANGED => {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.apply_config();
                    }
                });
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.palette = Palette::for_mode(app.theme_mode);
                        if app.state.mode != PopupMode::Hidden {
                            let _ = InvalidateRect(Some(app.popup_hwnd), None, false);
                        }
                    }
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    hooks::stop_hook_thread();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    });
    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

extern "system" fn popup_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let res = std::panic::catch_unwind(|| unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        if let Some(hit) = app
                            .row_rects
                            .iter()
                            .find(|r| y >= r.top && y < r.bottom)
                            .copied()
                        {
                            app.commit_candidate(hit.index, " ", true, false);
                        }
                    }
                });
                LRESULT(0)
            }
            WM_PAINT => {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.paint_popup(hwnd);
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    });
    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

extern "system" fn badge_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let res = std::panic::catch_unwind(|| unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_PAINT => {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow().as_ref() {
                        app.paint_badge(hwnd);
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    });
    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

/// Launch the Windows tray app, floating popup, WinEvent hook, and dedicated hook thread.
pub fn run(engine: BornoEngine) -> windows::core::Result<()> {
    let _com = ComGuard::init();
    let hinst = unsafe { GetModuleHandleW(None)? };
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };

    let msg_cls = WNDCLASSW {
        lpfnWndProc: Some(msg_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: w!("BornoFlowMsgClass"),
        ..Default::default()
    };
    let popup_cls = WNDCLASSW {
        lpfnWndProc: Some(popup_wnd_proc),
        hInstance: hinst.into(),
        hCursor: cursor,
        lpszClassName: w!("BornoFlowPopupClass"),
        ..Default::default()
    };
    let badge_cls = WNDCLASSW {
        lpfnWndProc: Some(badge_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: w!("BornoFlowBadgeClass"),
        ..Default::default()
    };

    unsafe {
        RegisterClassW(&msg_cls);
        RegisterClassW(&popup_cls);
        RegisterClassW(&badge_cls);
    }

    let msg_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("BornoFlowMsgClass"),
            w!("BornoFlow"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )?
    };

    let popup_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("BornoFlowPopupClass"),
            w!("BornoFlow Candidates"),
            WS_POPUP,
            0,
            0,
            260,
            180,
            None,
            None,
            Some(hinst.into()),
            None,
        )?
    };

    let badge_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
            w!("BornoFlowBadgeClass"),
            w!("BornoFlow Mode"),
            WS_POPUP,
            0,
            0,
            104,
            42,
            None,
            None,
            Some(hinst.into()),
            None,
        )?
    };

    AppContext::apply_rounded_corners(popup_hwnd);
    AppContext::apply_rounded_corners(badge_hwnd);

    let (tx, rx) = mpsc::sync_channel::<AppEvent>(256);
    let _ = EVENT_TX.set(tx.clone());
    FLAGS.ui_hwnd.store(msg_hwnd.0 as isize, Ordering::Relaxed);

    let sm_cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let sm_cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.max(16);
    let icon_bn =
        load_embedded_icon(ICON_ID_TRAY_BN, sm_cx, sm_cy).unwrap_or_else(|| create_tray_icon(true));
    let icon_en =
        load_embedded_icon(ICON_ID_TRAY_EN, sm_cx, sm_cy).unwrap_or_else(|| create_tray_icon(false));
    let caret = CaretResolver::new();
    let cfg = engine.get_config().unwrap_or_default();
    let palette = Palette::for_mode(cfg.theme);
    let mut state = TypingState::new();
    state.bangla_numerals = cfg.bangla_numerals;
    state.emoji_suggestions = cfg.emoji_suggestions;
    state.toggle_hotkey = cfg.toggle_hotkey;

    let ctx = AppContext {
        engine,
        state,
        caret,
        palette,
        theme_mode: cfg.theme,
        popup_font_size: cfg.popup_font_size,
        msg_hwnd,
        popup_hwnd,
        badge_hwnd,
        icon_bn,
        icon_en,
        rx,
        row_rects: Vec::new(),
        badge_bangla: false,
    };
    ctx.state.sync_flags();
    ctx.add_tray_icon();

    APP.with(|cell| {
        *cell.borrow_mut() = Some(ctx);
    });

    // Foreground window switch hook (clears composing buffer & hides popup cleanly).
    let win_event_guard = unsafe {
        let h = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        WinEventGuard(h)
    };

    // Launch dedicated low-level keyboard & mouse hook thread.
    let hook_handle = hooks::spawn_hook_thread(tx);

    // Show brief startup mode pill so the user knows BornoFlow is active.
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.show_mode_badge();
        }
    });

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Deterministic teardown: stop hooks, remove tray icon, destroy windows & icons.
    hooks::stop_hook_thread();
    let _ = hook_handle.join();
    drop(win_event_guard);
    FLAGS.ui_hwnd.store(0, Ordering::Relaxed);

    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().take() {
            app.remove_tray_icon();
            unsafe {
                let _ = DestroyWindow(app.popup_hwnd);
                let _ = DestroyWindow(app.badge_hwnd);
                let _ = DestroyWindow(app.msg_hwnd);
                if !app.icon_bn.is_invalid() {
                    let _ = DestroyIcon(app.icon_bn);
                }
                if !app.icon_en.is_invalid() {
                    let _ = DestroyIcon(app.icon_en);
                }
            }
        }
    });

    Ok(())
}
