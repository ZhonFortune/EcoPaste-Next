//! 全局鼠标快捷键。Windows 共用鼠标钩子处理剪贴板窗口的窗外点击隐藏。

use tauri::AppHandle;

use crate::window::{self, CLIPBOARD_WINDOW_LABEL};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::set_middle_click_open;
#[cfg(target_os = "windows")]
pub use windows::{disable_outside_click_hide, enable_outside_click_hide, set_middle_click_open};

/// 把窗口定位和显示交给主线程。
#[cfg(target_os = "macos")]
fn schedule_open_clipboard(app: &AppHandle) {
    let handle = app.clone();
    // Tauri 在主线程会同步执行闭包，先离开事件回调以免窗口布局拖慢事件分发。
    tauri::async_runtime::spawn(async move {
        dispatch_open_clipboard(&handle);
    });
}

#[cfg(target_os = "windows")]
fn schedule_open_clipboard(app: &AppHandle) -> bool {
    dispatch_open_clipboard(app)
}

fn dispatch_open_clipboard(app: &AppHandle) -> bool {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        if let Err(err) = window::show_window(&handle, CLIPBOARD_WINDOW_LABEL) {
            log::warn!("open clipboard window via mouse shortcut failed: {err}");
        }
    }) {
        log::warn!("schedule clipboard mouse shortcut failed: {err}");
        return false;
    }

    true
}
