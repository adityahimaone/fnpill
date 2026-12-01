use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenuEx, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_APP_TRAY: u32 = WM_APP + 20;

pub const CMD_TOGGLE_FN: usize = 1001;
pub const CMD_HIDE_FULLSCREEN: usize = 1002;
pub const CMD_AUTOSTART: usize = 1003;
pub const CMD_RESET_POS: usize = 1004;
pub const CMD_QUIT: usize = 1005;

pub struct TrayManager {
    hwnd: HWND,
    icon_off: HICON,
    icon_on: HICON,
    added: bool,
}

impl TrayManager {
    pub fn new(hwnd: HWND, initial_active: bool) -> Self {
        let icon_off = create_pill_tray_icon(false);
        let icon_on = create_pill_tray_icon(true);
        let mut mgr = Self {
            hwnd,
            icon_off,
            icon_on,
            added: false,
        };
        mgr.add(initial_active);
        mgr
    }

    fn build_nid(&self, active: bool) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: if active { self.icon_on } else { self.icon_off },
            ..Default::default()
        };
        let tip = if active {
            "FnPill — FN ON (F1–F12)"
        } else {
            "FnPill — FN OFF (1–0)"
        };
        for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        nid
    }

    fn add(&mut self, active: bool) {
        let nid = self.build_nid(active);
        unsafe {
            self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
    }

    pub fn update(&self, active: bool) {
        if !self.added {
            return;
        }
        let nid = self.build_nid(active);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayManager {
    fn drop(&mut self) {
        unsafe {
            if self.added {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            if !self.icon_off.is_invalid() {
                let _ = DestroyIcon(self.icon_off);
            }
            if !self.icon_on.is_invalid() {
                let _ = DestroyIcon(self.icon_on);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Shows the shared native context menu for both right-clicking the floating pill and the tray icon.
pub fn show_context_menu(
    hwnd: HWND,
    fn_active: bool,
    hide_in_fullscreen: bool,
    autostart: bool,
) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let toggle_label = if fn_active {
            wide("Sync FN State (Currently: ON · F1–F12)")
        } else {
            wide("Sync FN State (Currently: OFF · 1–0)")
        };
        let fs_label = wide("Hide in Fullscreen");
        let auto_label = wide("Start with Windows");
        let reset_label = wide("Reset Position");
        let quit_label = wide("Quit FnPill");

        let _ = AppendMenuW(
            menu,
            MF_STRING | if fn_active { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_FN,
            PCWSTR(toggle_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING | if hide_in_fullscreen { MF_CHECKED } else { MF_UNCHECKED },
            CMD_HIDE_FULLSCREEN,
            PCWSTR(fs_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
            CMD_AUTOSTART,
            PCWSTR(auto_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_RESET_POS, PCWSTR(reset_label.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_label.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

/// Renders a crisp 32x32 RGBA tray icon (dark rounded pill with muted slate or glowing Oyen amber dot).
fn create_pill_tray_icon(active: bool) -> HICON {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u32; (SIZE * SIZE) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = (x as f32 + 0.5) - (SIZE as f32 / 2.0);
            let fy = (y as f32 + 0.5) - (SIZE as f32 / 2.0);

            // Outer rounded-square pill SDF (half-extents 13x10, radius 8)
            let qx = fx.abs() - 5.5;
            let qy = fy.abs() - 2.5;
            let dist_pill = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 8.5;

            let coverage = (0.7 - dist_pill).clamp(0.0, 1.0);
            if coverage <= 0.001 {
                continue;
            }

            // Base obsidian dark pill
            let mut r = 14.0f32;
            let mut g = 14.0f32;
            let mut b = 18.0f32;
            let a = coverage;

            // Crisp rim border
            let border = (1.0 - (dist_pill + 0.9).abs() / 1.1).clamp(0.0, 1.0);
            if active {
                r = r * (1.0 - border * 0.85) + 255.0 * (border * 0.85);
                g = g * (1.0 - border * 0.85) + 159.0 * (border * 0.85);
                b = b * (1.0 - border * 0.85) + 28.0 * (border * 0.85);
            } else {
                r = r * (1.0 - border * 0.35) + 180.0 * (border * 0.35);
                g = g * (1.0 - border * 0.35) + 190.0 * (border * 0.35);
                b = b * (1.0 - border * 0.35) + 210.0 * (border * 0.35);
            }

            // Center glowing status dot
            let d_dot = fx.hypot(fy);
            if active {
                // Warm glow halo
                let glow = (1.0 - d_dot / 10.0).clamp(0.0, 1.0).powf(2.0) * 0.45;
                r = (r + 255.0 * glow).min(255.0);
                g = (g + 150.0 * glow).min(255.0);
                b = (b + 24.0 * glow).min(255.0);

                let dot = (4.8 - d_dot).clamp(0.0, 1.0);
                r = r * (1.0 - dot) + 255.0 * dot;
                g = g * (1.0 - dot) + 168.0 * dot;
                b = b * (1.0 - dot) + 38.0 * dot;
            } else {
                let dot = (4.2 - d_dot).clamp(0.0, 1.0);
                r = r * (1.0 - dot) + 115.0 * dot;
                g = g * (1.0 - dot) + 122.0 * dot;
                b = b * (1.0 - dot) + 140.0 * dot;
            }

            // Premultiplied BGRA (DIB bottom-up)
            let alpha = (a * 255.0).round() as u32;
            let pr = ((r * a).round() as u32).min(255);
            let pg = ((g * a).round() as u32).min(255);
            let pb = ((b * a).round() as u32).min(255);
            let row = (SIZE - 1 - y) as usize;
            pixels[row * SIZE as usize + x as usize] = (alpha << 24) | (pr << 16) | (pg << 8) | pb;
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        }
        let hbm_mask: HBITMAP = CreateBitmap(SIZE, SIZE, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        icon
    }
}
