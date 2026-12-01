#![windows_subsystem = "windows"]

mod config;
mod detector;
mod renderer;
mod spring;
mod tray;

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    IsWindowVisible, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetTimer, SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
    CS_DBLCLKS, GWL_STYLE, HHOOK, HWND_TOPMOST, IDC_HAND, IDC_SIZEALL, KBDLLHOOKSTRUCT, MSG,
    SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WH_KEYBOARD_LL,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN,
    WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use config::AppConfig;
use detector::{FnState, WM_APP_FN_CHANGED};
use renderer::{physical_size, Renderer};
use spring::PillAnimator;
use tray::{
    show_context_menu, TrayManager, CMD_AUTOSTART, CMD_HIDE_FULLSCREEN, CMD_QUIT, CMD_RESET_POS,
    CMD_TOGGLE_FN, WM_APP_TRAY,
};

const TIMER_ANIM: usize = 1;
const TIMER_FULLSCREEN: usize = 2;

static HOOK_STATE: OnceLock<(Arc<FnState>, isize)> = OnceLock::new();

struct AppRuntime {
    hwnd: HWND,
    dpi: f32,
    renderer: Renderer,
    anim: PillAnimator,
    last_frame: Instant,
    anim_running: bool,
    fn_state: Arc<FnState>,
    cfg: AppConfig,
    tray: TrayManager,
    // Pointer / drag state
    pointer_down: bool,
    dragging: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    tracking_leave: bool,
    // Fullscreen hiding state
    hidden_by_fullscreen: bool,
}

thread_local! {
    static APP: RefCell<Option<AppRuntime>> = const { RefCell::new(None) };
}

fn main() {
    unsafe {
        // Single-instance guard so running twice never spawns duplicate pills
        let _mutex = CreateMutexW(None, false, w!("Local\\FnPillSingleInstanceMutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("FnPillWindow");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let cfg = AppConfig::load();
        let (init_w, init_h) = physical_size(96.0);
        let (init_x, init_y) = resolve_initial_position(&cfg, init_w as i32, init_h as i32);

        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let style = WS_POPUP | WS_VISIBLE;

        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            class_name,
            w!("FnPill"),
            style,
            init_x,
            init_y,
            init_w as i32,
            init_h as i32,
            None,
            None,
            hinstance,
            None,
        ) else {
            return;
        };

        // Adjust immediately for actual monitor DPI
        let dpi = (GetDpiForWindow(hwnd) as f32).max(96.0);
        let (pw, ph) = physical_size(dpi);
        let (x, y) = resolve_initial_position(&cfg, pw as i32, ph as i32);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            pw as i32,
            ph as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );

        let Ok(renderer) = Renderer::new(hwnd, dpi) else {
            return;
        };

        let fn_state = Arc::new(FnState::new());
        let anim = PillAnimator::new(fn_state.is_active());
        let tray = TrayManager::new(hwnd, fn_state.is_active());

        // Render initial frame immediately (0% idle CPU after this!)
        renderer.render(&anim);

        APP.with(|cell| {
            *cell.borrow_mut() = Some(AppRuntime {
                hwnd,
                dpi,
                renderer,
                anim,
                last_frame: Instant::now(),
                anim_running: false,
                fn_state: fn_state.clone(),
                cfg,
                tray,
                pointer_down: false,
                dragging: false,
                drag_start_cursor: POINT::default(),
                drag_start_win: POINT::default(),
                tracking_leave: false,
                hidden_by_fullscreen: false,
            });
        });

        // Install Layer 2: Global WH_KEYBOARD_LL auto-calibration hook
        let _ = HOOK_STATE.set((fn_state.clone(), hwnd.0 as isize));
        let hook: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0)
            .unwrap_or_default();

        // Spawn Layer 1: QMK/VIA Raw HID switch matrix poller
        let stop_flag = Arc::new(AtomicBool::new(false));
        detector::spawn_via_poller(fn_state, hwnd.0 as isize, stop_flag.clone());

        // Periodic fullscreen check (every 500ms, negligible CPU)
        let _ = SetTimer(hwnd, TIMER_FULLSCREEN, 500, None);

        // Win32 message loop
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Clean shutdown
        stop_flag.store(true, Ordering::Relaxed);
        if !hook.is_invalid() {
            let _ = UnhookWindowsHookEx(hook);
        }
        APP.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        if let Some((state, hwnd_raw)) = HOOK_STATE.get() {
            detector::handle_low_level_key(state, HWND(*hwnd_raw as *mut _), kb.vkCode, kb.flags.0);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_FN_CHANGED => {
            let active = wparam.0 != 0;
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.anim.set_active(active);
                    app.tray.update(active);
                    start_anim_timer(app);
                }
            });
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == TIMER_ANIM {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        let now = Instant::now();
                        let dt = now.duration_since(app.last_frame).as_secs_f32();
                        app.last_frame = now;
                        app.anim.step(dt);
                        app.renderer.render(&app.anim);
                        if app.anim.is_settled() {
                            let _ = KillTimer(app.hwnd, TIMER_ANIM);
                            app.anim_running = false;
                        }
                    }
                });
            } else if wparam.0 == TIMER_FULLSCREEN {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        update_fullscreen_visibility(app);
                    }
                });
            }
            LRESULT(0)
        }

        WM_SETCURSOR => {
            let dragging = APP.with(|cell| cell.borrow().as_ref().map(|a| a.dragging).unwrap_or(false));
            let cursor_id = if dragging { IDC_SIZEALL } else { IDC_HAND };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }

        WM_MOUSEMOVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: app.hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        app.tracking_leave = true;
                        app.anim.set_hover(true);
                        start_anim_timer(app);
                    }

                    if app.pointer_down {
                        let mut cur = POINT::default();
                        let _ = GetCursorPos(&mut cur);
                        let dx = cur.x - app.drag_start_cursor.x;
                        let dy = cur.y - app.drag_start_cursor.y;
                        if !app.dragging && (dx.abs() > 3 || dy.abs() > 3) {
                            app.dragging = true;
                            if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                                SetCursor(c);
                            }
                        }
                        if app.dragging {
                            let nx = app.drag_start_win.x + dx;
                            let ny = app.drag_start_win.y + dy;
                            let _ = SetWindowPos(
                                app.hwnd,
                                HWND_TOPMOST,
                                nx,
                                ny,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            });
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.tracking_leave = false;
                    if !app.pointer_down {
                        app.anim.set_hover(false);
                        start_anim_timer(app);
                    }
                }
            });
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let mut cur = POINT::default();
                    let _ = GetCursorPos(&mut cur);
                    let mut rect = RECT::default();
                    let _ = GetWindowRect(app.hwnd, &mut rect);
                    app.pointer_down = true;
                    app.dragging = false;
                    app.drag_start_cursor = cur;
                    app.drag_start_win = POINT {
                        x: rect.left,
                        y: rect.top,
                    };
                    SetCapture(app.hwnd);
                    app.anim.set_press(true);
                    start_anim_timer(app);
                }
            });
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if app.pointer_down {
                        let _ = ReleaseCapture();
                        if app.dragging {
                            let mut rect = RECT::default();
                            if GetWindowRect(app.hwnd, &mut rect).is_ok() {
                                app.cfg.x = Some(rect.left);
                                app.cfg.y = Some(rect.top);
                                app.cfg.save();
                            }
                        }
                        app.pointer_down = false;
                        app.dragging = false;
                        app.anim.set_press(false);
                        start_anim_timer(app);
                    }
                }
            });
            LRESULT(0)
        }

        WM_LBUTTONDBLCLK => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.dragging {
                        app.fn_state.toggle(app.hwnd);
                    }
                }
            });
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            open_menu_from_app();
            LRESULT(0)
        }

        WM_APP_TRAY => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP {
                open_menu_from_app();
            } else if mouse_msg == WM_LBUTTONDBLCLK {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.fn_state.toggle(app.hwnd);
                    }
                });
            }
            LRESULT(0)
        }

        WM_COMMAND => {
            let cmd = (wparam.0 & 0xFFFF) as usize;
            match cmd {
                CMD_TOGGLE_FN => {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.fn_state.toggle(app.hwnd);
                        }
                    });
                }
                CMD_HIDE_FULLSCREEN => {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            app.cfg.hide_in_fullscreen = !app.cfg.hide_in_fullscreen;
                            app.cfg.save();
                            if !app.cfg.hide_in_fullscreen && app.hidden_by_fullscreen {
                                app.hidden_by_fullscreen = false;
                                let _ = ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
                            }
                        }
                    });
                }
                CMD_AUTOSTART => {
                    let current = config::is_autostart_enabled();
                    config::set_autostart_enabled(!current);
                }
                CMD_RESET_POS => {
                    APP.with(|cell| {
                        if let Some(app) = cell.borrow_mut().as_mut() {
                            let (pw, ph) = physical_size(app.dpi);
                            let (x, y) = default_top_center(pw as i32);
                            app.cfg.x = Some(x);
                            app.cfg.y = Some(y);
                            app.cfg.save();
                            let _ = SetWindowPos(
                                app.hwnd,
                                HWND_TOPMOST,
                                x,
                                y,
                                pw as i32,
                                ph as i32,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                    });
                }
                CMD_QUIT => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 & 0xFFFF) as f32).max(96.0);
            let suggested = &*(lparam.0 as *const RECT);
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.dpi = new_dpi;
                    let (pw, ph) = physical_size(new_dpi);
                    let _ = SetWindowPos(
                        app.hwnd,
                        HWND_TOPMOST,
                        suggested.left,
                        suggested.top,
                        pw as i32,
                        ph as i32,
                        SWP_NOACTIVATE,
                    );
                    if app.renderer.resize_for_dpi(new_dpi).is_ok() {
                        app.renderer.render(&app.anim);
                    }
                }
            });
            LRESULT(0)
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn start_anim_timer(app: &mut AppRuntime) {
    app.last_frame = Instant::now();
    if !app.anim_running {
        app.anim_running = true;
        unsafe {
            let _ = SetTimer(app.hwnd, TIMER_ANIM, 8, None);
        }
    }
}

fn open_menu_from_app() {
    let info = APP.with(|cell| {
        cell.borrow().as_ref().map(|app| {
            (
                app.hwnd,
                app.fn_state.is_active(),
                app.cfg.hide_in_fullscreen,
            )
        })
    });
    if let Some((hwnd, active, hide_fs)) = info {
        let autostart = config::is_autostart_enabled();
        show_context_menu(hwnd, active, hide_fs, autostart);
    }
}

unsafe fn default_top_center(win_w: i32) -> (i32, i32) {
    let screen_w = GetSystemMetrics(SM_CXSCREEN);
    ((screen_w - win_w) / 2, 10)
}

unsafe fn resolve_initial_position(cfg: &AppConfig, win_w: i32, win_h: i32) -> (i32, i32) {
    if let (Some(x), Some(y)) = (cfg.x, cfg.y) {
        // Clamp to virtual desktop bounds so the pill can never get lost if a monitor disconnects
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let cx = x.clamp(vx, (vx + vw - win_w).max(vx));
        let cy = y.clamp(vy, (vy + vh - win_h).max(vy));
        // Verify point is on a valid monitor
        let _mon = MonitorFromPoint(POINT { x: cx + win_w / 2, y: cy + win_h / 2 }, MONITOR_DEFAULTTONEAREST);
        return (cx, cy);
    }
    default_top_center(win_w)
}

unsafe fn update_fullscreen_visibility(app: &mut AppRuntime) {
    if !app.cfg.hide_in_fullscreen {
        if app.hidden_by_fullscreen {
            app.hidden_by_fullscreen = false;
            let _ = ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
        }
        return;
    }

    let is_fs = is_foreground_fullscreen(app.hwnd);
    if is_fs && !app.hidden_by_fullscreen {
        app.hidden_by_fullscreen = true;
        let _ = ShowWindow(app.hwnd, SW_HIDE);
    } else if !is_fs && app.hidden_by_fullscreen {
        app.hidden_by_fullscreen = false;
        let _ = ShowWindow(app.hwnd, SW_SHOWNOACTIVATE);
    }
}

unsafe fn is_foreground_fullscreen(self_hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.is_invalid() || fg == self_hwnd || !IsWindowVisible(fg).as_bool() {
        return false;
    }
    // Ignore desktop/shell child windows
    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    if (style & WS_CHILD.0) != 0 {
        return false;
    }
    // Ignore Explorer desktop (Progman / WorkerW) by checking window class
    let mut cls_buf = [0u16; 64];
    let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(fg, &mut cls_buf);
    if len > 0 {
        let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
        if cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" {
            return false;
        }
    }

    let mut fg_rect = RECT::default();
    if GetWindowRect(fg, &mut fg_rect).is_err() {
        return false;
    }

    let pill_mon = MonitorFromWindow(self_hwnd, MONITOR_DEFAULTTONEAREST);
    let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    if pill_mon != fg_mon {
        return false;
    }

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(fg_mon, &mut mi).as_bool() {
        return false;
    }

    let mr = mi.rcMonitor;
    fg_rect.left <= mr.left
        && fg_rect.top <= mr.top
        && fg_rect.right >= mr.right
        && fg_rect.bottom >= mr.bottom
}

#[allow(dead_code)]
fn _unused_pcwstr(_: PCWSTR) {}
