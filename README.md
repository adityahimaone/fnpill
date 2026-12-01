# FnPill

A lightweight, native Windows floating **FN-Lock indicator** built in Rust with **Direct2D, Direct3D 11, DirectWrite, and DirectComposition**.

Designed for compact 60% / 65% keyboards without a dedicated function row (where `Fn + Ctrl` toggles the number row between `1–0` and `F1–F12`), so you always know at a glance whether FN mode is active.

---

## Features

- **Native Rust + GPU-accelerated UI** — Uses Direct3D 11 + Direct2D 1.1 + DirectComposition flip-model swap chains with per-monitor DPI scaling and embedded [Outfit](https://fonts.google.com/specimen/Outfit) typography. Single standalone `~425 KB` executable with **zero Electron / WebView overhead**.
- **Spring-physics Dynamic Island pill** — Calm dark obsidian capsule when FN is **OFF**, smoothly expanding with a warm amber glow, pulse ring, and `F1–F12` chip badge when FN is **ON**. Stops its animation timer automatically once settled (**0% idle CPU**).
- **3-Layer FN Detection**:
  1. **QMK / VIA Raw HID (`0xFF60 / 0x0061`)** — Automatically discovers VIA-enabled keyboards, detects the matrix width and `Fn` / `LCtrl` coordinates from the keymap, and monitors `id_switch_matrix_state` (supports both VIA Protocol v11 and v12+) for **instant** `Fn + Ctrl` reaction.
  2. **Global `WH_KEYBOARD_LL` Auto-Calibration** — Automatically calibrates FN state on any Windows keyboard when `F1–F12` (`FN ON`) or top-row `1–0 / - / =` (`FN OFF`) is pressed (numpad keys are ignored, and momentary `Fn` holds are filtered when VIA is connected).
  3. **Manual Quick Sync** — Double-click the pill or toggle from the context menu at any time.
- **Draggable Always-on-Top Floating Window** — Hidden from the Taskbar and `Alt+Tab` (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`), never steals focus, freely draggable across monitors, and remembers its last position in `%APPDATA%\fnpill\config.json`.
- **Windows Integration** — Dynamic System Tray icon reflecting FN state, **Start with Windows** toggle (`HKCU\...\Run`), and automatic **Hide in Fullscreen** for games and videos.

---

## Controls

| Action | Behavior |
| --- | --- |
| **Left-click & Drag** | Move the pill anywhere on screen (position saved automatically) |
| **Double-click** (pill or tray icon) | Manual FN state toggle / sync |
| **Right-click** (pill or tray icon) | Open context menu (*Sync FN State*, *Hide in Fullscreen*, *Start with Windows*, *Reset Position*, *Quit*) |

---

## Download

Download the latest pre-built `fnpill.exe` from the [GitHub Releases](https://github.com/adityahimaone/fnpill/releases) page — no installer or runtime dependencies required (Windows 10 / 11 x64).

---

## Build from Source

Requires Rust (`x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu` on Windows):

```powershell
git clone https://github.com/adityahimaone/fnpill.git
cd fnpill
cargo build --release
```

The standalone executable will be generated at:

```text
target\release\fnpill.exe
```

---

## Credits & Acknowledgements

- UI aesthetic and native Rust Direct2D / DirectComposition architecture inspired by [lucacadalora/oyenza-studio](https://github.com/lucacadalora/oyenza-studio).
- Bundles the [Outfit](https://fonts.google.com/specimen/Outfit) typeface under the SIL Open Font License 1.1 (`assets/OFL.txt`).

## License

Licensed under the [MIT License](LICENSE).
