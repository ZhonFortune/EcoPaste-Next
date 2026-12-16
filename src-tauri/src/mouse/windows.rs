use std::ptr::null_mut;
use std::sync::{LazyLock, Mutex, OnceLock};

use tauri::{AppHandle, Manager};
use winapi::shared::minwindef::{LPARAM, LRESULT, UINT, WORD, WPARAM};
use winapi::shared::windef::{HWND, POINT, RECT};
use winapi::um::processthreadsapi::GetCurrentThreadId;
use winapi::um::winuser::{
    CallNextHookEx, GetMessageW, GetWindowRect, IsWindowVisible, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_MOUSE_LL, WM_APP,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_XBUTTONDOWN, WM_XBUTTONUP,
    XBUTTON1, XBUTTON2,
};

use super::schedule_open_clipboard;
use crate::settings::ClipboardMouseButton;
use crate::window::{self, CLIPBOARD_WINDOW_LABEL};

const CHECK_HOOK_IDLE: UINT = WM_APP;

static HOOK_STATE: LazyLock<Mutex<HookState>> = LazyLock::new(|| Mutex::new(HookState::default()));
static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

#[derive(Default)]
struct HookState {
    thread: Option<u32>,
    starting: bool,
    outside_hide: bool,
    clipboard_hwnd: Option<isize>,
    open_button: ClipboardMouseButton,
    consumed_buttons: u8,
}

impl HookState {
    fn needs_hook(&self) -> bool {
        self.outside_hide
            || self.open_button != ClipboardMouseButton::Disabled
            || self.consumed_buttons != 0
    }

    /// 保留线程 ID 直到实际卸钩，让快速显隐或设置切换继续复用同一条消息泵。
    fn refresh(&mut self) {
        match (self.needs_hook(), self.thread) {
            (true, None) if !self.starting => {
                self.starting = true;
                std::thread::spawn(run_hook);
            }
            (false, Some(thread)) => unsafe {
                if PostThreadMessageW(thread, CHECK_HOOK_IDLE, 0, 0) == 0 {
                    log::warn!("notify idle mouse hook failed");
                }
            },
            _ => {}
        }
    }
}

pub fn set_open_button(app: &AppHandle, button: ClipboardMouseButton) {
    let _ = APP_HANDLE.set(app.clone());

    let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
    state.open_button = button;
    state.refresh();
}

pub fn enable_outside_click_hide(app: &AppHandle) {
    let _ = APP_HANDLE.set(app.clone());
    let hwnd = app
        .get_webview_window(CLIPBOARD_WINDOW_LABEL)
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize);

    let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
    state.clipboard_hwnd = hwnd;
    state.outside_hide = true;
    state.refresh();
}

pub fn disable_outside_click_hide() {
    let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
    state.clipboard_hwnd = None;
    state.outside_hide = false;
    state.refresh();
}

/// 创建消息队列后才公布线程 ID，确保其它线程可立即投递停用检查。
fn run_hook() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        let hook = {
            let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
            state.starting = false;
            if !state.needs_hook() {
                return;
            }

            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), null_mut(), 0);
            if hook.is_null() {
                log::error!("SetWindowsHookExW(WH_MOUSE_LL) failed");
                return;
            }

            state.thread = Some(GetCurrentThreadId());
            hook
        };

        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == CHECK_HOOK_IDLE {
                let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
                if !state.needs_hook() {
                    UnhookWindowsHookEx(hook);
                    state.thread = None;
                    return;
                }
            }
        }

        let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
        UnhookWindowsHookEx(hook);
        state.thread = None;
        state.consumed_buttons = 0;
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(null_mut(), code, wparam, lparam);
    }

    let msg = wparam as UINT;
    if !matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_XBUTTONDOWN
            | WM_XBUTTONUP
    ) {
        return CallNextHookEx(null_mut(), code, wparam, lparam);
    }

    let data = &*(lparam as *const MSLLHOOKSTRUCT);
    let cursor = data.pt;

    if let Some(app) = APP_HANDLE.get() {
        let outside_hide = {
            let mut state = HOOK_STATE.lock().expect("mouse hook state poisoned");
            if handle_open_button(app, &mut state, msg, data) {
                return 1;
            }
            state.outside_hide
        };

        if outside_hide && matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
            handle_outside_hide(app, cursor);
        }
    }

    CallNextHookEx(null_mut(), code, wparam, lparam)
}

/// 窗外命中快捷键时拦截整次点击，避免把松开事件发送给前台应用或刚显示的面板。
fn handle_open_button(
    app: &AppHandle,
    state: &mut HookState,
    msg: UINT,
    data: &MSLLHOOKSTRUCT,
) -> bool {
    let button = match msg {
        WM_MBUTTONDOWN | WM_MBUTTONUP => ClipboardMouseButton::Middle,
        WM_XBUTTONDOWN | WM_XBUTTONUP => match (data.mouseData >> 16) as WORD {
            XBUTTON1 => ClipboardMouseButton::Back,
            XBUTTON2 => ClipboardMouseButton::Forward,
            _ => return false,
        },
        _ => return false,
    };
    let mask = button as u8;
    let consumed = state.consumed_buttons & mask != 0;

    if matches!(msg, WM_MBUTTONUP | WM_XBUTTONUP) {
        if consumed {
            state.consumed_buttons &= !mask;
            state.refresh();
        }

        return consumed;
    }

    if consumed {
        return true;
    }

    if state.open_button != button || clipboard_contains_point(state.clipboard_hwnd, data.pt) {
        return false;
    }

    if schedule_open_clipboard(app) {
        state.consumed_buttons |= mask;
        return true;
    }
    false
}

/// 低级钩子线程直接读取原生窗口矩形，避免等待 WebView 主线程。
fn clipboard_contains_point(hwnd: Option<isize>, cursor: POINT) -> bool {
    let Some(hwnd) = hwnd else {
        return false;
    };
    let hwnd = hwnd as HWND;
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    if unsafe { IsWindowVisible(hwnd) == 0 || GetWindowRect(hwnd, &mut rect) == 0 } {
        return false;
    }

    cursor.x >= rect.left && cursor.x < rect.right && cursor.y >= rect.top && cursor.y < rect.bottom
}

/// 保持右键菜单优先处理窗外点击，随后再检查主窗口和可交互预览。
fn handle_outside_hide(app: &AppHandle, cursor: POINT) {
    // 菜单可见时，外部点击只关闭菜单，让用户能继续操作列表。
    if crate::menu::context_window::is_visible(app) {
        if cursor_outside_context_menu(app, cursor) {
            schedule_hide_context_menu(app);
        }
        return;
    }

    if window::should_auto_hide_clipboard_window()
        && cursor_outside_clipboard_window(app, cursor)
        && !window::preview::interactive_preview_contains_physical_point(app, cursor.x, cursor.y)
    {
        schedule_hide(app);
    }
}

fn cursor_outside_clipboard_window(app: &AppHandle, cursor: POINT) -> bool {
    let Some(window) = app.get_webview_window(CLIPBOARD_WINDOW_LABEL) else {
        return false;
    };
    if !window.is_visible().unwrap_or(false) {
        return false;
    }

    let Ok(position) = window.outer_position() else {
        return false;
    };
    let Ok(size) = window.outer_size() else {
        return false;
    };

    cursor.x < position.x
        || cursor.x >= position.x + size.width as i32
        || cursor.y < position.y
        || cursor.y >= position.y + size.height as i32
}

/// 钩子收到的 `cursor` 是 physical 坐标，菜单矩形也用 physical 比对，
/// 不走 logical 换算（避免边缘 1px 舍入误判）。
fn cursor_outside_context_menu(app: &AppHandle, cursor: POINT) -> bool {
    !crate::menu::context_window::contains_physical_point(app, cursor.x, cursor.y)
}

fn schedule_hide(app: &AppHandle) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        if let Err(err) = window::hide_window(&handle, CLIPBOARD_WINDOW_LABEL) {
            log::warn!("auto-hide clipboard window failed: {err}");
        }
    }) {
        log::warn!("schedule auto-hide failed: {err}");
    }
}

fn schedule_hide_context_menu(app: &AppHandle) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        crate::menu::context_window::hide(&handle);
    }) {
        log::warn!("schedule auto-hide context menu failed: {err}");
    }
}
