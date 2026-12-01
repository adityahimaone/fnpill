use std::fs;
use std::path::PathBuf;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_VALUE_NAME: &str = "FnPill";

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub hide_in_fullscreen: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            hide_in_fullscreen: true,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let mut path = PathBuf::from(appdata);
    path.push("fnpill");
    let _ = fs::create_dir_all(&path);
    path.push("config.json");
    Some(path)
}

impl AppConfig {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        let Some(path) = config_path() else {
            return cfg;
        };
        let Ok(text) = fs::read_to_string(path) else {
            return cfg;
        };

        for line in text.lines() {
            let trimmed = line.trim().trim_end_matches(',');
            let Some((raw_k, raw_v)) = trimmed.split_once(':') else {
                continue;
            };
            let k = raw_k.trim().trim_matches('"');
            let v = raw_v.trim().trim_matches('"');
            match k {
                "x" => {
                    if let Ok(val) = v.parse::<i32>() {
                        cfg.x = Some(val);
                    }
                }
                "y" => {
                    if let Ok(val) = v.parse::<i32>() {
                        cfg.y = Some(val);
                    }
                }
                "hide_in_fullscreen" => {
                    if let Ok(val) = v.parse::<bool>() {
                        cfg.hide_in_fullscreen = val;
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        let x_str = match self.x {
            Some(v) => v.to_string(),
            None => "null".to_string(),
        };
        let y_str = match self.y {
            Some(v) => v.to_string(),
            None => "null".to_string(),
        };
        let content = format!(
            "{{\n  \"x\": {},\n  \"y\": {},\n  \"hide_in_fullscreen\": {}\n}}\n",
            x_str, y_str, self.hide_in_fullscreen
        );
        let _ = fs::write(path, content);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let subkey = to_wide(RUN_SUBKEY);
        let val_name = to_wide(APP_VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut size: u32 = 0;
        let exists = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_enabled(enable: bool) -> bool {
    unsafe {
        let subkey = to_wide(RUN_SUBKEY);
        let val_name = to_wide(APP_VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let ok = if enable {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let wide = to_wide(&cmd);
                let byte_slice = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(
                    hkey,
                    PCWSTR(val_name.as_ptr()),
                    0,
                    REG_SZ,
                    Some(byte_slice),
                )
                .is_ok()
            } else {
                false
            }
        } else {
            RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr())).is_ok()
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

#[allow(dead_code)]
fn _unused_pwstr_guard(_: PWSTR) {}
