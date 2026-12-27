#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod caret;
mod hooks;
mod inject;
mod settings;
mod state;
mod theme;
mod ui;

use core_engine::BornoEngine;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW};
use windows::core::{PCWSTR, w};

fn show_message(title: PCWSTR, body: &str, flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) {
    let mut wide: Vec<u16> = body.encode_utf16().collect();
    wide.push(0);
    unsafe {
        MessageBoxW(None, PCWSTR(wide.as_ptr()), title, flags);
    }
}

fn main() {
    // Enable Per-Monitor DPI Awareness v2 before creating any windows or reading coordinates.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Prevent duplicate instances from installing overlapping WH_KEYBOARD_LL hooks.
    let _single_instance = unsafe {
        match CreateMutexW(None, true, w!("Local\\BornoFlowIME_SingleInstance")) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    show_message(
                        w!("BornoFlow"),
                        "BornoFlow is already running in the system tray.\nPress F12 or Ctrl+Space to toggle বাংলা / EN.",
                        MB_OK | MB_ICONINFORMATION,
                    );
                    return;
                }
                handle
            }
            Err(_) => {
                show_message(
                    w!("BornoFlow Error"),
                    "Failed to initialize single-instance lock.",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        }
    };

    let engine = match BornoEngine::discover() {
        Ok(e) => e,
        Err(err) => {
            show_message(
                w!("BornoFlow Startup Error"),
                &format!(
                    "{err}\n\nMake sure assets/dict/borno_base.db exists (run data-pipeline/build_db.py)."
                ),
                MB_OK | MB_ICONERROR,
            );
            return;
        }
    };

    if let Err(err) = ui::run(engine) {
        show_message(
            w!("BornoFlow Runtime Error"),
            &format!("Window loop failed: {err}"),
            MB_OK | MB_ICONERROR,
        );
    }
}
