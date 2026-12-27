//! Multi-strategy screen caret position resolver.
//!
//! Resolution order:
//! 1. Windows UI Automation (`IUIAutomation`): `TextPattern2::GetCaretRange` ->
//!    `TextPattern::GetSelection` -> focused element bounding rect. Works in Chrome,
//!    Edge, VS Code, WhatsApp, Electron, and modern XAML apps.
//! 2. `GetGUIThreadInfo` (`rcCaret` + `ClientToScreen`) for Notepad & classic Win32 apps.
//! 3. Fallback near focused window bottom-center or mouse cursor, clamped to monitor work area.

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect,
    GetWindowThreadProcessId,
};
use windows::core::{BOOL, Interface};

#[derive(Debug, Clone, Copy)]
pub struct CaretAnchor {
    pub x: i32,
    pub y: i32,
    pub line_h: i32,
}

pub struct CaretResolver {
    uia: Option<IUIAutomation>,
}

impl CaretResolver {
    pub fn new() -> Self {
        let uia: Option<IUIAutomation> = unsafe {
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
        };
        Self { uia }
    }

    /// Resolve the best screen-space caret anchor for the currently focused control.
    pub fn resolve(&self) -> CaretAnchor {
        // Strategy 1: UI Automation (Chrome, Edge, VS Code, Electron, modern apps).
        if let Some(anchor) = self.resolve_uia() {
            return anchor;
        }

        // Strategy 2: Classic Win32 GetGUIThreadInfo (Notepad, editors, dialogs).
        if let Some(anchor) = self.resolve_gui_thread_info() {
            return anchor;
        }

        // Strategy 3: Focused window bottom-center, then mouse cursor fallback.
        if let Some(anchor) = self.resolve_foreground_fallback() {
            return anchor;
        }

        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            CaretAnchor {
                x: pt.x,
                y: pt.y,
                line_h: 22,
            }
        }
    }

    fn resolve_uia(&self) -> Option<CaretAnchor> {
        let uia = self.uia.as_ref()?;
        unsafe {
            let elem = uia.GetFocusedElement().ok()?;

            // 1a. TextPattern2::GetCaretRange
            if let Ok(unk) = elem.GetCurrentPattern(UIA_TextPattern2Id)
                && let Ok(tp2) = unk.cast::<IUIAutomationTextPattern2>()
            {
                let mut is_active = BOOL(0);
                if let Ok(range) = tp2.GetCaretRange(&mut is_active)
                    && let Ok(sa) = range.GetBoundingRectangles()
                    && let Some(rect) = first_rect_from_safearray(sa)
                {
                    return Some(rect);
                }
            }

            // 1b. TextPattern::GetSelection -> first range bounding rect
            if let Ok(unk) = elem.GetCurrentPattern(UIA_TextPatternId)
                && let Ok(tp) = unk.cast::<IUIAutomationTextPattern>()
                && let Ok(sel) = tp.GetSelection()
                && sel.Length().unwrap_or(0) > 0
                && let Ok(range) = sel.GetElement(0)
                && let Ok(sa) = range.GetBoundingRectangles()
                && let Some(rect) = first_rect_from_safearray(sa)
            {
                return Some(rect);
            }

            // 1c. Focused element bounding rect (useful when input box is empty)
            if let Ok(r) = elem.CurrentBoundingRectangle() {
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                // Ignore full-screen/root rects (e.g., whole browser window).
                if w > 10 && w < 1400 && h > 10 && h < 600 {
                    return Some(CaretAnchor {
                        x: r.left + 8,
                        y: r.top + (h.min(40) - 22).max(0) / 2,
                        line_h: h.clamp(18, 36),
                    });
                }
            }
        }
        None
    }

    fn resolve_gui_thread_info(&self) -> Option<CaretAnchor> {
        unsafe {
            let fg = GetForegroundWindow();
            let tid = GetWindowThreadProcessId(fg, None);
            if tid == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(tid, &mut info).ok()?;
            if info.hwndCaret.0.is_null() {
                return None;
            }
            let rc = info.rcCaret;
            if rc.right == 0 && rc.bottom == 0 {
                return None;
            }
            let mut top_left = POINT {
                x: rc.left,
                y: rc.top,
            };
            let mut bottom_right = POINT {
                x: rc.right,
                y: rc.bottom,
            };
            if !ClientToScreen(info.hwndCaret, &mut top_left).as_bool()
                || !ClientToScreen(info.hwndCaret, &mut bottom_right).as_bool()
            {
                return None;
            }
            let h = (bottom_right.y - top_left.y).clamp(16, 48);
            Some(CaretAnchor {
                x: top_left.x,
                y: top_left.y,
                line_h: h,
            })
        }
    }

    fn resolve_foreground_fallback(&self) -> Option<CaretAnchor> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return None;
            }
            let mut rc = RECT::default();
            GetWindowRect(fg, &mut rc).ok()?;
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w <= 0 || h <= 0 {
                return None;
            }
            Some(CaretAnchor {
                x: rc.left + (w / 2) - 130,
                y: rc.bottom - 120,
                line_h: 22,
            })
        }
    }
}

/// Read the first `[left, top, width, height]` f64 tuple from a UIA SAFEARRAY and free it.
unsafe fn first_rect_from_safearray(sa: *mut windows::Win32::System::Com::SAFEARRAY) -> Option<CaretAnchor> {
    if sa.is_null() {
        return None;
    }
    let result = unsafe {
        let lb = SafeArrayGetLBound(sa, 1).ok()?;
        let ub = SafeArrayGetUBound(sa, 1).ok()?;
        if ub - lb + 1 < 4 {
            None
        } else {
            let mut vals = [0.0f64; 4];
            let mut ok = true;
            for (offset, slot) in vals.iter_mut().enumerate() {
                let idx = lb + offset as i32;
                if SafeArrayGetElement(sa, &idx, slot as *mut f64 as *mut _).is_err() {
                    ok = false;
                    break;
                }
            }
            if ok && (vals[0].is_finite() && vals[1].is_finite() && vals[3] > 0.0) {
                Some(CaretAnchor {
                    x: vals[0].round() as i32,
                    y: vals[1].round() as i32,
                    line_h: (vals[3].round() as i32).clamp(16, 48),
                })
            } else {
                None
            }
        }
    };
    unsafe {
        let _ = SafeArrayDestroy(sa);
    }
    result
}

/// Get the work area (`rcWork`, excluding taskbar) of the monitor nearest to `(x, y)`.
pub fn monitor_work_area(x: i32, y: i32) -> RECT {
    unsafe {
        let pt = POINT { x, y };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            let fg = GetForegroundWindow();
            let mon2 = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(mon2, &mut mi).as_bool() {
                mi.rcWork
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                }
            }
        }
    }
}

/// Compute a clamped popup position below (or flipped above) the caret within the monitor work area.
pub fn place_popup(anchor: CaretAnchor, popup_w: i32, popup_h: i32, gap: i32) -> (i32, i32) {
    let work = monitor_work_area(anchor.x, anchor.y);
    let mut x = anchor.x;
    let mut y = anchor.y + anchor.line_h + gap;

    // Flip above the caret line if the popup would clip off the bottom edge.
    if y + popup_h > work.bottom {
        y = anchor.y - popup_h - gap;
    }
    // Clamp horizontally and vertically inside the monitor work area.
    if x + popup_w > work.right {
        x = work.right - popup_w - 8;
    }
    if x < work.left + 4 {
        x = work.left + 4;
    }
    if y < work.top + 4 {
        y = work.top + 4;
    }
    if y + popup_h > work.bottom {
        y = work.bottom - popup_h - 4;
    }
    (x, y)
}
