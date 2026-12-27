//! Lightweight native Win32 Settings window & HKCU auto-start helper.

use crate::state::WM_CONFIG_CHANGED;
use crate::theme::{ICON_ID_APP, load_embedded_icon};
use core_engine::{BornoEngine, LearnedWordEntry, SnippetEntry, ThemeMode, ToggleHotkey, UserConfig};
use std::cell::RefCell;
use std::sync::OnceLock;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DeleteObject, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FW_NORMAL, FW_SEMIBOLD, HFONT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, HICON, HMENU, ICON_BIG, ICON_SMALL, IDC_ARROW,
    LoadCursorW, MB_ICONINFORMATION, MB_OK, MessageBoxW, PostMessageW, RegisterClassW,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_DESTROY,
    WM_SETFONT, WM_SETICON, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

// Standard Win32 control styles & messages.
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BS_GROUPBOX: u32 = 0x0007;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const LBS_NOTIFY: u32 = 0x0001;
const ES_AUTOHSCROLL: u32 = 0x0080;

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const BST_CHECKED: usize = 1;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014E;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_GETCURSEL: u32 = 0x0188;

// Control IDs.
const IDC_CHK_NUMERALS: usize = 3001;
const IDC_CHK_NEXT_WORD: usize = 3002;
const IDC_CHK_AUTO_LEARN: usize = 3003;
const IDC_CHK_EMOJI: usize = 3004;
const IDC_CHK_AUTOSTART: usize = 3005;
const IDC_CMB_THEME: usize = 3010;
const IDC_CMB_FONT_SIZE: usize = 3011;
const IDC_CMB_HOTKEY: usize = 3012;
const IDC_LST_SNIPPETS: usize = 3020;
const IDC_EDT_SNIP_TRIGGER: usize = 3021;
const IDC_EDT_SNIP_EXPANSION: usize = 3022;
const IDC_BTN_SNIP_ADD: usize = 3023;
const IDC_BTN_SNIP_DEL: usize = 3024;
const IDC_LST_LEARNED: usize = 3030;
const IDC_BTN_LEARNED_DEL: usize = 3031;
const IDC_BTN_LEARNED_REFRESH: usize = 3032;
const IDC_BTN_SAVE: usize = 3040;
const IDC_BTN_CLOSE: usize = 3041;

const FONT_CHOICES: [u16; 4] = [14, 16, 18, 20];

static SETTINGS_CLASS_REGISTERED: OnceLock<bool> = OnceLock::new();

thread_local! {
    static SETTINGS_CTX: RefCell<Option<SettingsContext>> = const { RefCell::new(None) };
}

struct SettingsContext {
    hwnd: HWND,
    notify_hwnd: HWND,
    engine: BornoEngine,
    font_ui: HFONT,
    font_bold: HFONT,
    icon_big: Option<HICON>,
    icon_small: Option<HICON>,
    chk_numerals: HWND,
    chk_next_word: HWND,
    chk_auto_learn: HWND,
    chk_emoji: HWND,
    chk_autostart: HWND,
    cmb_theme: HWND,
    cmb_font_size: HWND,
    cmb_hotkey: HWND,
    lst_snippets: HWND,
    edt_snip_trigger: HWND,
    edt_snip_expansion: HWND,
    lst_learned: HWND,
    snippets: Vec<SnippetEntry>,
    learned: Vec<LearnedWordEntry>,
}

/// Enable or disable auto-start under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\BornoFlow`.
pub fn apply_autostart(enabled: bool) {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status.is_err() {
            return;
        }
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let mut wide: Vec<u16> = cmd.encode_utf16().collect();
                wide.push(0);
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                let _ = RegSetValueExW(hkey, w!("BornoFlow"), Some(0), REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, w!("BornoFlow"));
        }
        let _ = RegCloseKey(hkey);
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

unsafe fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let read = GetWindowTextW(hwnd, &mut buf);
        if read <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..read as usize])
    }
}

unsafe fn create_ctrl(
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: HWND,
    id: usize,
    hinst: HINSTANCE,
    font: HFONT,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(ex_style),
            class,
            text,
            WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            if id == 0 {
                None
            } else {
                Some(HMENU(id as *mut _))
            },
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        if !hwnd.0.is_null() {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        hwnd
    }
}

unsafe fn add_combo_item(cmb: HWND, text: &str) {
    let wide = to_wide_null(text);
    unsafe {
        SendMessageW(
            cmb,
            CB_ADDSTRING,
            Some(WPARAM(0)),
            Some(LPARAM(wide.as_ptr() as isize)),
        );
    }
}

unsafe fn set_checked(chk: HWND, checked: bool) {
    unsafe {
        SendMessageW(
            chk,
            BM_SETCHECK,
            Some(WPARAM(if checked { BST_CHECKED } else { 0 })),
            Some(LPARAM(0)),
        );
    }
}

unsafe fn is_checked(chk: HWND) -> bool {
    unsafe { SendMessageW(chk, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 as usize == BST_CHECKED }
}

impl SettingsContext {
    fn refresh_snippets(&mut self) {
        self.snippets = self.engine.list_snippets().unwrap_or_default();
        unsafe {
            SendMessageW(self.lst_snippets, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for s in &self.snippets {
                let line = to_wide_null(&format!("{}  →  {}", s.trigger, s.expansion));
                SendMessageW(
                    self.lst_snippets,
                    LB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(line.as_ptr() as isize)),
                );
            }
        }
    }

    fn refresh_learned(&mut self) {
        self.learned = self.engine.list_learned_words(100).unwrap_or_default();
        unsafe {
            SendMessageW(self.lst_learned, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for w in &self.learned {
                let line = to_wide_null(&format!("{}  →  {}  ({})", w.roman, w.bangla, w.count));
                SendMessageW(
                    self.lst_learned,
                    LB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(line.as_ptr() as isize)),
                );
            }
        }
    }

    fn populate_from_config(&self, cfg: &UserConfig) {
        unsafe {
            set_checked(self.chk_numerals, cfg.bangla_numerals);
            set_checked(self.chk_next_word, cfg.next_word_prediction);
            set_checked(self.chk_auto_learn, cfg.auto_learn);
            set_checked(self.chk_emoji, cfg.emoji_suggestions);
            set_checked(self.chk_autostart, cfg.start_with_windows);

            let theme_idx = match cfg.theme {
                ThemeMode::Auto => 0,
                ThemeMode::Dark => 1,
                ThemeMode::Light => 2,
            };
            SendMessageW(self.cmb_theme, CB_SETCURSEL, Some(WPARAM(theme_idx)), Some(LPARAM(0)));

            let font_idx = FONT_CHOICES
                .iter()
                .position(|&s| s == cfg.popup_font_size)
                .unwrap_or(1);
            SendMessageW(
                self.cmb_font_size,
                CB_SETCURSEL,
                Some(WPARAM(font_idx)),
                Some(LPARAM(0)),
            );

            let hk_idx = match cfg.toggle_hotkey {
                ToggleHotkey::Both => 0,
                ToggleHotkey::F12 => 1,
                ToggleHotkey::CtrlSpace => 2,
            };
            SendMessageW(self.cmb_hotkey, CB_SETCURSEL, Some(WPARAM(hk_idx)), Some(LPARAM(0)));
        }
    }

    fn save_and_apply(&self) {
        let cfg = unsafe {
            let theme = match SendMessageW(self.cmb_theme, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 {
                1 => ThemeMode::Dark,
                2 => ThemeMode::Light,
                _ => ThemeMode::Auto,
            };
            let font_sel = SendMessageW(self.cmb_font_size, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 as usize;
            let popup_font_size = FONT_CHOICES.get(font_sel).copied().unwrap_or(16);
            let toggle_hotkey = match SendMessageW(self.cmb_hotkey, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 {
                1 => ToggleHotkey::F12,
                2 => ToggleHotkey::CtrlSpace,
                _ => ToggleHotkey::Both,
            };
            UserConfig {
                bangla_numerals: is_checked(self.chk_numerals),
                next_word_prediction: is_checked(self.chk_next_word),
                auto_learn: is_checked(self.chk_auto_learn),
                emoji_suggestions: is_checked(self.chk_emoji),
                theme,
                popup_font_size,
                toggle_hotkey,
                start_with_windows: is_checked(self.chk_autostart),
            }
        };

        if self.engine.save_config(cfg.clone()).is_ok() {
            apply_autostart(cfg.start_with_windows);
            unsafe {
                let _ = PostMessageW(
                    Some(self.notify_hwnd),
                    WM_CONFIG_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                );
                let _ = MessageBoxW(
                    Some(self.hwnd),
                    w!("Settings saved and applied immediately."),
                    w!("BornoFlow Settings"),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
    }
}

/// Open the native Settings window (or bring the existing instance to the front).
pub fn open_settings_window(notify_hwnd: HWND, engine: BornoEngine) {
    let existing = SETTINGS_CTX.with(|cell| cell.borrow().as_ref().map(|c| c.hwnd));
    if let Some(hwnd) = existing
        && !hwnd.0.is_null()
    {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap().into() };
    SETTINGS_CLASS_REGISTERED.get_or_init(|| {
        let cls = WNDCLASSW {
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            hbrBackground: unsafe { CreateSolidBrush(COLORREF(0x00F4F4F4)) },
            lpszClassName: w!("BornoFlowSettingsClass"),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&cls);
        }
        true
    });

    let dpi = unsafe { GetDpiForWindow(notify_hwnd) };
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    let sc = |v: i32| (v as f32 * scale).round() as i32;

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BornoFlowSettingsClass"),
            w!("BornoFlow Settings"),
            style,
            sc(180),
            sc(100),
            sc(500),
            sc(650),
            None,
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return;
    }

    let font_ui = unsafe {
        CreateFontW(
            -sc(13),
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
        )
    };
    let font_bold = unsafe {
        CreateFontW(
            -sc(13),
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
        )
    };

    let base_child = WS_CHILD.0 | WS_VISIBLE.0;
    let chk_style = base_child | BS_AUTOCHECKBOX | WS_TABSTOP.0;
    let grp_style = base_child | BS_GROUPBOX;
    let cmb_style = base_child | CBS_DROPDOWNLIST | WS_VSCROLL.0 | WS_TABSTOP.0;
    let edt_style = base_child | WS_BORDER.0 | ES_AUTOHSCROLL | WS_TABSTOP.0;
    let lst_style = base_child | WS_BORDER.0 | WS_VSCROLL.0 | LBS_NOTIFY | WS_TABSTOP.0;
    let btn_style = base_child | WS_TABSTOP.0;

    let (chk_numerals, chk_next_word, chk_auto_learn, chk_emoji, chk_autostart, cmb_theme, cmb_font_size, cmb_hotkey, lst_snippets, edt_snip_trigger, edt_snip_expansion, lst_learned) = unsafe {
        // Section 1: General Toggles
        create_ctrl(w!("BUTTON"), w!("General"), grp_style, 0, sc(16), sc(12), sc(452), sc(142), hwnd, 0, hinst, font_bold);
        let chk_numerals = create_ctrl(w!("BUTTON"), w!("Bangla Numerals (০-৯)"), chk_style, 0, sc(30), sc(34), sc(210), sc(22), hwnd, IDC_CHK_NUMERALS, hinst, font_ui);
        let chk_next_word = create_ctrl(w!("BUTTON"), w!("Next-Word Prediction"), chk_style, 0, sc(250), sc(34), sc(200), sc(22), hwnd, IDC_CHK_NEXT_WORD, hinst, font_ui);
        let chk_auto_learn = create_ctrl(w!("BUTTON"), w!("Auto-Learn My Words"), chk_style, 0, sc(30), sc(64), sc(210), sc(22), hwnd, IDC_CHK_AUTO_LEARN, hinst, font_ui);
        let chk_emoji = create_ctrl(w!("BUTTON"), w!("Emoji Suggestions (:hasi, :smile)"), chk_style, 0, sc(250), sc(64), sc(212), sc(22), hwnd, IDC_CHK_EMOJI, hinst, font_ui);
        let chk_autostart = create_ctrl(w!("BUTTON"), w!("Start BornoFlow with Windows"), chk_style, 0, sc(30), sc(96), sc(280), sc(22), hwnd, IDC_CHK_AUTOSTART, hinst, font_ui);

        // Section 2: Appearance & Hotkey
        create_ctrl(w!("BUTTON"), w!("Appearance && Hotkey"), grp_style, 0, sc(16), sc(162), sc(452), sc(100), hwnd, 0, hinst, font_bold);
        create_ctrl(w!("STATIC"), w!("Theme:"), base_child, 0, sc(30), sc(188), sc(60), sc(20), hwnd, 0, hinst, font_ui);
        let cmb_theme = create_ctrl(w!("COMBOBOX"), w!(""), cmb_style, 0, sc(92), sc(184), sc(120), sc(120), hwnd, IDC_CMB_THEME, hinst, font_ui);
        add_combo_item(cmb_theme, "Auto");
        add_combo_item(cmb_theme, "Dark");
        add_combo_item(cmb_theme, "Light");

        create_ctrl(w!("STATIC"), w!("Font Size:"), base_child, 0, sc(234), sc(188), sc(70), sc(20), hwnd, 0, hinst, font_ui);
        let cmb_font_size = create_ctrl(w!("COMBOBOX"), w!(""), cmb_style, 0, sc(312), sc(184), sc(136), sc(120), hwnd, IDC_CMB_FONT_SIZE, hinst, font_ui);
        for sz in FONT_CHOICES {
            add_combo_item(cmb_font_size, &sz.to_string());
        }

        create_ctrl(w!("STATIC"), w!("Toggle Hotkey:"), base_child, 0, sc(30), sc(224), sc(100), sc(20), hwnd, 0, hinst, font_ui);
        let cmb_hotkey = create_ctrl(w!("COMBOBOX"), w!(""), cmb_style, 0, sc(132), sc(220), sc(316), sc(120), hwnd, IDC_CMB_HOTKEY, hinst, font_ui);
        add_combo_item(cmb_hotkey, "F12 + Ctrl+Space");
        add_combo_item(cmb_hotkey, "F12 Only");
        add_combo_item(cmb_hotkey, "Ctrl+Space Only");

        // Section 3: Custom Snippets Manager
        create_ctrl(w!("BUTTON"), w!("Custom Snippets (Trigger → Expansion)"), grp_style, 0, sc(16), sc(270), sc(452), sc(148), hwnd, 0, hinst, font_bold);
        let lst_snippets = create_ctrl(w!("LISTBOX"), w!(""), lst_style, 0, sc(30), sc(294), sc(424), sc(72), hwnd, IDC_LST_SNIPPETS, hinst, font_ui);
        create_ctrl(w!("STATIC"), w!("Trigger:"), base_child, 0, sc(30), sc(376), sc(52), sc(20), hwnd, 0, hinst, font_ui);
        let edt_snip_trigger = create_ctrl(w!("EDIT"), w!(""), edt_style, 0, sc(82), sc(374), sc(86), sc(24), hwnd, IDC_EDT_SNIP_TRIGGER, hinst, font_ui);
        let edt_snip_expansion = create_ctrl(w!("EDIT"), w!(""), edt_style, 0, sc(174), sc(374), sc(146), sc(24), hwnd, IDC_EDT_SNIP_EXPANSION, hinst, font_ui);
        create_ctrl(w!("BUTTON"), w!("Add"), btn_style, 0, sc(326), sc(374), sc(60), sc(24), hwnd, IDC_BTN_SNIP_ADD, hinst, font_ui);
        create_ctrl(w!("BUTTON"), w!("Delete"), btn_style, 0, sc(392), sc(374), sc(62), sc(24), hwnd, IDC_BTN_SNIP_DEL, hinst, font_ui);

        // Section 4: Learned Words Manager
        create_ctrl(w!("BUTTON"), w!("Learned Words (Top 100)"), grp_style, 0, sc(16), sc(426), sc(452), sc(136), hwnd, 0, hinst, font_bold);
        let lst_learned = create_ctrl(w!("LISTBOX"), w!(""), lst_style, 0, sc(30), sc(450), sc(424), sc(76), hwnd, IDC_LST_LEARNED, hinst, font_ui);
        create_ctrl(w!("BUTTON"), w!("Delete Selected Word"), btn_style, 0, sc(30), sc(530), sc(156), sc(24), hwnd, IDC_BTN_LEARNED_DEL, hinst, font_ui);
        create_ctrl(w!("BUTTON"), w!("Refresh"), btn_style, 0, sc(372), sc(530), sc(82), sc(24), hwnd, IDC_BTN_LEARNED_REFRESH, hinst, font_ui);

        // Bottom actions
        create_ctrl(w!("BUTTON"), w!("Save && Apply"), btn_style, 0, sc(270), sc(572), sc(110), sc(30), hwnd, IDC_BTN_SAVE, hinst, font_bold);
        create_ctrl(w!("BUTTON"), w!("Close"), btn_style, 0, sc(388), sc(572), sc(80), sc(30), hwnd, IDC_BTN_CLOSE, hinst, font_ui);

        (chk_numerals, chk_next_word, chk_auto_learn, chk_emoji, chk_autostart, cmb_theme, cmb_font_size, cmb_hotkey, lst_snippets, edt_snip_trigger, edt_snip_expansion, lst_learned)
    };

    let icon_big = unsafe {
        let cx = GetSystemMetrics(SM_CXICON).max(32);
        let cy = GetSystemMetrics(SM_CYICON).max(32);
        let ic = load_embedded_icon(ICON_ID_APP, cx, cy);
        if let Some(h) = ic {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(h.0 as isize)));
        }
        ic
    };
    let icon_small = unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        let ic = load_embedded_icon(ICON_ID_APP, cx, cy);
        if let Some(h) = ic {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(h.0 as isize)));
        }
        ic
    };

    let cfg = engine.get_config().unwrap_or_default();
    let mut ctx = SettingsContext {
        hwnd,
        notify_hwnd,
        engine,
        font_ui,
        font_bold,
        icon_big,
        icon_small,
        chk_numerals,
        chk_next_word,
        chk_auto_learn,
        chk_emoji,
        chk_autostart,
        cmb_theme,
        cmb_font_size,
        cmb_hotkey,
        lst_snippets,
        edt_snip_trigger,
        edt_snip_expansion,
        lst_learned,
        snippets: Vec::new(),
        learned: Vec::new(),
    };
    ctx.populate_from_config(&cfg);
    ctx.refresh_snippets();
    ctx.refresh_learned();

    SETTINGS_CTX.with(|cell| {
        *cell.borrow_mut() = Some(ctx);
    });

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = std::panic::catch_unwind(|| unsafe {
        match msg {
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                SETTINGS_CTX.with(|cell| {
                    if let Some(ctx) = cell.borrow_mut().as_mut() {
                        match id {
                            IDC_BTN_SAVE => ctx.save_and_apply(),
                            IDC_BTN_CLOSE => {
                                let _ = DestroyWindow(hwnd);
                            }
                            IDC_BTN_SNIP_ADD => {
                                let trig = get_window_text(ctx.edt_snip_trigger);
                                let exp = get_window_text(ctx.edt_snip_expansion);
                                if !trig.trim().is_empty() && !exp.trim().is_empty() {
                                    let _ = ctx.engine.upsert_snippet(&trig, &exp);
                                    let _ = SetWindowTextW(ctx.edt_snip_trigger, w!(""));
                                    let _ = SetWindowTextW(ctx.edt_snip_expansion, w!(""));
                                    ctx.refresh_snippets();
                                }
                            }
                            IDC_BTN_SNIP_DEL => {
                                let sel = SendMessageW(
                                    ctx.lst_snippets,
                                    LB_GETCURSEL,
                                    Some(WPARAM(0)),
                                    Some(LPARAM(0)),
                                )
                                .0;
                                if sel >= 0
                                    && let Some(entry) = ctx.snippets.get(sel as usize)
                                {
                                    let _ = ctx.engine.delete_snippet(&entry.trigger);
                                    ctx.refresh_snippets();
                                }
                            }
                            IDC_BTN_LEARNED_DEL => {
                                let sel = SendMessageW(
                                    ctx.lst_learned,
                                    LB_GETCURSEL,
                                    Some(WPARAM(0)),
                                    Some(LPARAM(0)),
                                )
                                .0;
                                if sel >= 0
                                    && let Some(entry) = ctx.learned.get(sel as usize)
                                {
                                    let _ = ctx
                                        .engine
                                        .delete_learned_word(&entry.roman, &entry.bangla);
                                    ctx.refresh_learned();
                                }
                            }
                            IDC_BTN_LEARNED_REFRESH => ctx.refresh_learned(),
                            _ => {}
                        }
                    }
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                SETTINGS_CTX.with(|cell| {
                    if let Some(ctx) = cell.borrow_mut().take() {
                        if !ctx.font_ui.0.is_null() {
                            let _ = DeleteObject(ctx.font_ui.into());
                        }
                        if !ctx.font_bold.0.is_null() {
                            let _ = DeleteObject(ctx.font_bold.into());
                        }
                        if let Some(ic) = ctx.icon_big
                            && !ic.is_invalid()
                        {
                            let _ = DestroyIcon(ic);
                        }
                        if let Some(ic) = ctx.icon_small
                            && !ic.is_invalid()
                        {
                            let _ = DestroyIcon(ic);
                        }
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    });
    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}
