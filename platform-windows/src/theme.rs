//! Windows Dark/Light theme detection, color palettes, and programmatic tray icons.

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CreateBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, FONT_CHARSET, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FW_BOLD,
    FW_NORMAL, GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, HICON, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
};
use windows::core::{PCWSTR, w};

/// Embedded PE resource IDs compiled via `build.rs`.
pub const ICON_ID_APP: u16 = 1;
pub const ICON_ID_TRAY_BN: u16 = 2;
pub const ICON_ID_TRAY_EN: u16 = 3;

/// Load an icon resource embedded in the executable by integer resource ID.
pub fn load_embedded_icon(res_id: u16, cx: i32, cy: i32) -> Option<HICON> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let handle = LoadImageW(
            Some(hinst.into()),
            PCWSTR(res_id as usize as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        if handle.0.is_null() {
            None
        } else {
            Some(HICON(handle.0))
        }
    }
}

/// Helper to pack an RGB color into Win32 `COLORREF` (`0x00BBGGRR`).
#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub border: u32,
    pub header_bg: u32,
    pub header_text: u32,
    pub text: u32,
    pub muted: u32,
    pub accent_bg: u32,
    pub accent_text: u32,
    pub accent_pill: u32,
    pub accent_pill_text: u32,
    pub badge_bn_bg: u32,
    pub badge_en_bg: u32,
    pub badge_fg: u32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg: rgb(28, 30, 36),
            border: rgb(56, 62, 74),
            header_bg: rgb(35, 39, 48),
            header_text: rgb(235, 240, 248),
            text: rgb(242, 245, 250),
            muted: rgb(148, 158, 176),
            accent_bg: rgb(22, 101, 107),
            accent_text: rgb(255, 255, 255),
            accent_pill: rgb(26, 140, 148),
            accent_pill_text: rgb(255, 255, 255),
            badge_bn_bg: rgb(20, 128, 134),
            badge_en_bg: rgb(55, 62, 74),
            badge_fg: rgb(255, 255, 255),
        }
    }

    pub fn light() -> Self {
        Self {
            bg: rgb(252, 253, 255),
            border: rgb(212, 219, 230),
            header_bg: rgb(241, 245, 249),
            header_text: rgb(24, 30, 42),
            text: rgb(20, 24, 32),
            muted: rgb(100, 112, 132),
            accent_bg: rgb(219, 242, 244),
            accent_text: rgb(12, 78, 84),
            accent_pill: rgb(15, 118, 126),
            accent_pill_text: rgb(255, 255, 255),
            badge_bn_bg: rgb(15, 118, 126),
            badge_en_bg: rgb(71, 85, 105),
            badge_fg: rgb(255, 255, 255),
        }
    }

    pub fn for_system() -> Self {
        if is_light_theme() {
            Self::light()
        } else {
            Self::dark()
        }
    }

    pub fn for_mode(mode: core_engine::ThemeMode) -> Self {
        match mode {
            core_engine::ThemeMode::Auto => Self::for_system(),
            core_engine::ThemeMode::Dark => Self::dark(),
            core_engine::ThemeMode::Light => Self::light(),
        }
    }
}

/// Detect Windows Light vs Dark app theme via `AppsUseLightTheme` registry value.
pub fn is_light_theme() -> bool {
    let mut value: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if status.is_ok() {
        value != 0
    } else {
        false
    }
}

/// Create a crisp programmatic 32x32 ARGB system tray icon (`অ` for Bangla, `EN` for English).
pub fn create_tray_icon(bangla: bool) -> HICON {
    let size = 32i32;
    let bg_rgb = if bangla {
        (15u8, 138u8, 146u8)
    } else {
        (78u8, 88u8, 104u8)
    };

    unsafe {
        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("CreateDIBSection for tray icon");
        let old_bmp = SelectObject(mem_dc, color_bmp.into());

        // Fill rounded square background pixels directly (BGRA).
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        let radius = 7.0f32;
        for y in 0..size {
            for x in 0..size {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let dx = (fx - size as f32 / 2.0).abs() - (size as f32 / 2.0 - radius);
                let dy = (fy - size as f32 / 2.0).abs() - (size as f32 / 2.0 - radius);
                let dist = dx.max(0.0).hypot(dy.max(0.0));
                let inside = dist <= radius;
                let pixel = if inside {
                    (0xFFu32 << 24)
                        | ((bg_rgb.0 as u32) << 16)
                        | ((bg_rgb.1 as u32) << 8)
                        | (bg_rgb.2 as u32)
                } else {
                    0x0000_0000
                };
                pixels[(y * size + x) as usize] = pixel;
            }
        }

        // Render centered label using Nirmala UI (বাংলা) or Segoe UI (EN).
        let font_name = if bangla {
            w!("Nirmala UI")
        } else {
            w!("Segoe UI")
        };
        let font_h = if bangla { -23 } else { -17 };
        let font = CreateFontW(
            font_h,
            0,
            0,
            0,
            if bangla { FW_NORMAL.0 as i32 } else { FW_BOLD.0 as i32 },
            0,
            0,
            0,
            FONT_CHARSET(0),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            CLEARTYPE_QUALITY,
            0,
            font_name,
        );
        let old_font = SelectObject(mem_dc, font.into());
        SetBkMode(mem_dc, TRANSPARENT);
        SetTextColor(mem_dc, COLORREF(rgb(255, 255, 255)));

        let label: Vec<u16> = if bangla { "অ" } else { "EN" }.encode_utf16().collect();
        let mut rect = RECT {
            left: 0,
            top: if bangla { -1 } else { 0 },
            right: size,
            bottom: size,
        };
        let mut label_buf = label;
        DrawTextW(
            mem_dc,
            &mut label_buf,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // Fix alpha channel for text pixels drawn by GDI (GDI zeroes alpha byte on DIB text).
        for px in pixels.iter_mut() {
            let r = (*px >> 16) & 0xFF;
            let g = (*px >> 8) & 0xFF;
            let b = *px & 0xFF;
            if r != 0 || g != 0 || b != 0 {
                *px |= 0xFF00_0000;
            }
        }

        // Create empty 1-bit mask bitmap.
        let mask_bytes = vec![0u8; ((size * size) / 8) as usize];
        let mask_bmp = CreateBitmap(size, size, 1, 1, Some(mask_bytes.as_ptr() as *const _));

        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&icon_info).unwrap_or_default();

        // Cleanup GDI handles cleanly.
        SelectObject(mem_dc, old_font);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(mask_bmp.into());
        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        icon
    }
}
