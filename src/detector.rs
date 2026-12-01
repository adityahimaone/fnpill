use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICEINFO,
    RIDI_DEVICENAME, RID_DEVICE_INFO, RIM_TYPEHID,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_APP_FN_CHANGED: u32 = WM_APP + 10;

/// Shared FN state accessed across VIA HID thread, WH_KEYBOARD_LL hook, and UI thread.
pub struct FnState {
    pub active: AtomicBool,
    pub fn_physically_held: AtomicBool,
    pub via_connected: AtomicBool,
    pub via_matrix_seen: AtomicBool,
}

impl FnState {
    pub fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            fn_physically_held: AtomicBool::new(false),
            via_connected: AtomicBool::new(false),
            via_matrix_seen: AtomicBool::new(false),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub fn set_active(&self, val: bool, hwnd: HWND) {
        let prev = self.active.swap(val, Ordering::SeqCst);
        if prev != val {
            unsafe {
                let _ = PostMessageW(
                    hwnd,
                    WM_APP_FN_CHANGED,
                    WPARAM(if val { 1 } else { 0 }),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn toggle(&self, hwnd: HWND) -> bool {
        let prev = self.active.fetch_xor(true, Ordering::SeqCst);
        let next = !prev;
        unsafe {
            let _ = PostMessageW(
                hwnd,
                WM_APP_FN_CHANGED,
                WPARAM(if next { 1 } else { 0 }),
                LPARAM(0),
            );
        }
        next
    }
}

/// Auto-calibrate FN state from WH_KEYBOARD_LL virtual keycodes (ignoring numpad & injected keys).
pub fn handle_low_level_key(state: &FnState, hwnd: HWND, vk_code: u32, flags: u32) {
    const LLKHF_INJECTED: u32 = 0x10;
    if (flags & LLKHF_INJECTED) != 0 {
        return;
    }
    // If the user is momentarily holding the physical Fn key (detected via VIA matrix),
    // don't treat that single keypress as a persistent FN-Lock state change.
    if state.fn_physically_held.load(Ordering::Relaxed) {
        return;
    }

    // VK_F1 (0x70) ..= VK_F12 (0x7B)
    if (0x70..=0x7B).contains(&vk_code) {
        state.set_active(true, hwnd);
    }
    // Top-row digits '0'..'9' (0x30..=0x39), '-' (0xBD), '=' (0xBB).
    // Numpad uses VK_NUMPAD0..9 (0x60..=0x69), so numpad typing never triggers false OFF!
    else if (0x30..=0x39).contains(&vk_code) || vk_code == 0xBD || vk_code == 0xBB {
        state.set_active(false, hwnd);
    }
}

struct ViaGeometry {
    header_offset: usize,
    row_bytes: usize,
    fn_pos: (usize, usize),
    ctrl_pos: (usize, usize),
}

/// Spawns a lightweight background thread that discovers any QMK/VIA Raw HID keyboard
/// (`UsagePage 0xFF60`, `Usage 0x0061`), auto-discovers Fn & LCtrl matrix coordinates,
/// and watches `id_switch_matrix_state` (`0x02 0x03`) for instant hardware Fn+Ctrl detection.
pub fn spawn_via_poller(state: Arc<FnState>, hwnd_raw: isize, stop_flag: Arc<AtomicBool>) {
    thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut _);
        while !stop_flag.load(Ordering::Relaxed) {
            if let Some(path) = find_via_hid_path() {
                if let Some(handle) = open_hid(&path) {
                    if let Some(geom) = probe_via_geometry(handle) {
                        state.via_connected.store(true, Ordering::Relaxed);
                        poll_matrix_loop(handle, &geom, &state, hwnd, &stop_flag);
                        state.via_connected.store(false, Ordering::Relaxed);
                        state.fn_physically_held.store(false, Ordering::Relaxed);
                    }
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                }
            }
            // Wait before attempting reconnection (check stop_flag smoothly)
            for _ in 0..20 {
                if stop_flag.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

fn find_via_hid_path() -> Option<Vec<u16>> {
    unsafe {
        let mut count: u32 = 0;
        let elem_size = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
        GetRawInputDeviceList(None, &mut count, elem_size);
        if count == 0 {
            return None;
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, elem_size);
        if got == u32::MAX {
            return None;
        }

        for dev in &list[..got as usize] {
            if dev.dwType != RIM_TYPEHID {
                continue;
            }
            let mut info = RID_DEVICE_INFO {
                cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32,
                ..Default::default()
            };
            let mut info_size = info.cbSize;
            let res = GetRawInputDeviceInfoW(
                dev.hDevice,
                RIDI_DEVICEINFO,
                Some(&mut info as *mut _ as *mut _),
                &mut info_size,
            );
            if res == u32::MAX {
                continue;
            }
            let hid = info.Anonymous.hid;
            if hid.usUsagePage == 0xFF60 && hid.usUsage == 0x0061 {
                let mut name_len: u32 = 0;
                GetRawInputDeviceInfoW(dev.hDevice, RIDI_DEVICENAME, None, &mut name_len);
                if name_len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; name_len as usize + 1];
                let res = GetRawInputDeviceInfoW(
                    dev.hDevice,
                    RIDI_DEVICENAME,
                    Some(buf.as_mut_ptr() as *mut _),
                    &mut name_len,
                );
                if res != u32::MAX {
                    return Some(buf);
                }
            }
        }
        None
    }
}

fn open_hid(path_wide: &[u16]) -> Option<HANDLE> {
    unsafe {
        let handle = CreateFileW(
            PCWSTR(path_wide.as_ptr()),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        if handle.is_invalid() {
            None
        } else {
            Some(handle)
        }
    }
}

fn via_query(handle: HANDLE, cmd: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 33];
    out[0] = 0x00; // HID report ID
    for (i, &b) in cmd.iter().take(32).enumerate() {
        out[i + 1] = b;
    }
    let mut written: u32 = 0;
    unsafe {
        if WriteFile(handle, Some(&out), Some(&mut written), None).is_err() || written == 0 {
            return None;
        }
        let mut inp = [0u8; 33];
        let mut read: u32 = 0;
        if ReadFile(handle, Some(&mut inp), Some(&mut read), None).is_err() || read < 3 {
            return None;
        }
        let mut payload = [0u8; 32];
        let n = (read as usize - 1).min(32);
        payload[..n].copy_from_slice(&inp[1..1 + n]);
        Some(payload)
    }
}

fn probe_via_geometry(handle: HANDLE) -> Option<ViaGeometry> {
    // 1. Verify VIA protocol version (0x01)
    let ver = via_query(handle, &[0x01])?;
    if ver[0] != 0x01 {
        return None;
    }
    let protocol_version = ((ver[1] as u16) << 8) | (ver[2] as u16);
    // VIA protocol v12+ echoes the row offset byte at index 2, so switch matrix rows start at byte 3.
    let header_offset = if protocol_version >= 12 { 3 } else { 2 };

    // 2. Verify id_switch_matrix_state (0x02 0x03) is handled (not 0xFF)
    let mat = via_query(handle, &[0x02, 0x03, 0x00])?;
    if mat[0] == 0xFF {
        return None;
    }

    // 3. Probe Layer 0 & Layer 1 keymap to discover exact matrix width, Fn pos, and LCtrl pos
    let mut max_col = 14usize;
    let mut fn_pos: Option<(usize, usize)> = None;
    let mut ctrl_pos: Option<(usize, usize)> = None;
    let mut fallback_ctrl: Option<(usize, usize)> = None;

    for row in 0..6usize {
        for col in 0..20usize {
            let Some(resp) = via_query(handle, &[0x04, 0, row as u8, col as u8]) else {
                continue;
            };
            if resp[0] != 0x04 {
                continue;
            }
            let kc = ((resp[4] as u16) << 8) | (resp[5] as u16);
            if kc != 0x0000 && kc != 0xFFFF {
                if col > max_col {
                    max_col = col;
                }
                // MO(layer) in QMK is 0x5220..=0x523F (MO(1)=0x5221, MO(3)=0x5223)
                if (0x5220..=0x523F).contains(&kc) && fn_pos.is_none() {
                    fn_pos = Some((row, col));
                }
                // KC_LCTL = 0x00E0
                if kc == 0x00E0 {
                    fallback_ctrl = Some((row, col));
                    // Check if Layer 1 on this key has a custom FN-lock keycode (0x7E00..=0x7EFF)
                    if let Some(l1) = via_query(handle, &[0x04, 1, row as u8, col as u8]) {
                        let kc1 = ((l1[4] as u16) << 8) | (l1[5] as u16);
                        if (0x7E00..=0x7EFF).contains(&kc1) {
                            ctrl_pos = Some((row, col));
                        }
                    }
                }
            }
        }
    }

    let matrix_cols = max_col + 1;
    let row_bytes = (matrix_cols + 7) / 8;

    Some(ViaGeometry {
        header_offset,
        row_bytes: row_bytes.clamp(1, 4),
        fn_pos: fn_pos.unwrap_or((4, 10)),
        ctrl_pos: ctrl_pos.or(fallback_ctrl).unwrap_or((4, 0)),
    })
}

fn is_matrix_key_down(
    payload: &[u8; 32],
    header_offset: usize,
    row_bytes: usize,
    row: usize,
    col: usize,
) -> bool {
    let base = header_offset + row * row_bytes;
    if base + row_bytes > payload.len() {
        return false;
    }
    // QMK quantum/via.c packs each row big-endian (most significant byte first)
    let mut row_mask: u32 = 0;
    for i in 0..row_bytes {
        row_mask = (row_mask << 8) | (payload[base + i] as u32);
    }
    (row_mask & (1u32 << col)) != 0
}

fn poll_matrix_loop(
    handle: HANDLE,
    geom: &ViaGeometry,
    state: &FnState,
    hwnd: HWND,
    stop_flag: &AtomicBool,
) {
    let mut combo_was_down = false;
    while !stop_flag.load(Ordering::Relaxed) {
        let Some(payload) = via_query(handle, &[0x02, 0x03, 0x00]) else {
            break;
        };
        if payload[0] == 0xFF {
            break;
        }

        // Check if any bit is set (records that hardware matrix reporting is active)
        if payload[geom.header_offset..].iter().any(|&b| b != 0) {
            state.via_matrix_seen.store(true, Ordering::Relaxed);
        }

        let fn_down = is_matrix_key_down(
            &payload,
            geom.header_offset,
            geom.row_bytes,
            geom.fn_pos.0,
            geom.fn_pos.1,
        );
        let ctrl_down = is_matrix_key_down(
            &payload,
            geom.header_offset,
            geom.row_bytes,
            geom.ctrl_pos.0,
            geom.ctrl_pos.1,
        );

        state.fn_physically_held.store(fn_down, Ordering::Relaxed);

        let combo_down = fn_down && ctrl_down;
        if combo_down && !combo_was_down {
            state.toggle(hwnd);
        }
        combo_was_down = combo_down;

        thread::sleep(Duration::from_millis(10));
    }
}
