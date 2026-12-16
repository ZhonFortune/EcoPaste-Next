use std::cell::{Cell, RefCell};

use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopSource};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
    CallbackResult, EventField,
};
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowBounds, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionOnScreenOnly, kCGWindowOwnerPID,
};
use objc2_app_kit::{NSWindow, NSWorkspace};
use tauri::{AppHandle, Manager};

use super::schedule_open_clipboard;
use crate::window::CLIPBOARD_WINDOW_LABEL;

const MIDDLE_MOUSE_BUTTON_NUMBER: i64 = 2;

struct MouseTap {
    tap: CGEventTap<'static>,
    source: CFRunLoopSource,
}

thread_local! {
    static MOUSE_TAP: RefCell<Option<MouseTap>> = const { RefCell::new(None) };
    static MIDDLE_CLICK_OPEN: Cell<bool> = const { Cell::new(false) };
    static PAUSE_IN_FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    static CONSUMED_MIDDLE_CLICK: Cell<bool> = const { Cell::new(false) };
}

pub fn set_middle_click_open(app: &AppHandle, enabled: bool, pause_in_fullscreen: bool) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        MIDDLE_CLICK_OPEN.set(enabled);
        PAUSE_IN_FULLSCREEN.set(pause_in_fullscreen);

        if !enabled {
            remove_idle_tap();
        } else if MOUSE_TAP.with_borrow(Option::is_none) {
            install_tap(&handle);
        }
    }) {
        log::warn!("apply clipboard mouse shortcut failed: {err}");
    }
}

/// 事件在主运行循环上处理，因此可以直接读取 NSWindow 的原生坐标。
fn install_tap(app: &AppHandle) {
    let handle = app.clone();
    let Ok(tap) = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        vec![
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGEventType::OtherMouseDragged,
        ],
        move |_, kind, event| handle_mouse_event(&handle, kind, event),
    ) else {
        log::warn!("create clipboard mouse event tap failed; check Accessibility permission");
        return;
    };
    let Ok(source) = tap.mach_port().create_runloop_source(0) else {
        log::warn!("create clipboard mouse event tap run loop source failed");
        return;
    };

    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    tap.enable();
    MOUSE_TAP.set(Some(MouseTap { tap, source }));
}

/// 停用时先等已拦截的点击结束，再移除事件源。
fn remove_idle_tap() {
    if MIDDLE_CLICK_OPEN.get() || CONSUMED_MIDDLE_CLICK.get() {
        return;
    }

    if let Some(tap) = MOUSE_TAP.take() {
        CFRunLoop::get_current().remove_source(&tap.source, unsafe { kCFRunLoopCommonModes });
    }
}

/// 仅拦截窗外的中键快捷操作，以及同一次点击的拖动和松开事件。
fn handle_mouse_event(app: &AppHandle, kind: CGEventType, event: &CGEvent) -> CallbackResult {
    match kind {
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
            CONSUMED_MIDDLE_CLICK.set(false);
            MOUSE_TAP.with_borrow(|state| {
                if let Some(tap) = state {
                    tap.tap.enable();
                }
            });
            schedule_remove_idle_tap(app);
            return CallbackResult::Keep;
        }
        CGEventType::OtherMouseDown
        | CGEventType::OtherMouseUp
        | CGEventType::OtherMouseDragged => {}
        _ => return CallbackResult::Keep,
    }

    if event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER)
        != MIDDLE_MOUSE_BUTTON_NUMBER
    {
        return CallbackResult::Keep;
    }

    if CONSUMED_MIDDLE_CLICK.get() {
        if matches!(kind, CGEventType::OtherMouseUp) {
            CONSUMED_MIDDLE_CLICK.set(false);
            if !MIDDLE_CLICK_OPEN.get() {
                schedule_remove_idle_tap(app);
            }
        }
        return CallbackResult::Drop;
    }

    if matches!(kind, CGEventType::OtherMouseDown)
        && MIDDLE_CLICK_OPEN.get()
        && !clipboard_contains_point(app, event)
        && !(PAUSE_IN_FULLSCREEN.get() && foreground_app_is_fullscreen())
    {
        CONSUMED_MIDDLE_CLICK.set(true);
        schedule_open_clipboard(app);
        return CallbackResult::Drop;
    }

    CallbackResult::Keep
}

/// 在 Quartz 的统一桌面坐标系中对比前台应用可见窗口与各显示器边界。
fn foreground_app_is_fullscreen() -> bool {
    let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return false;
    };
    let pid = app.processIdentifier();
    let Ok(displays) = CGDisplay::active_displays() else {
        return false;
    };
    let Some(windows) = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return false;
    };
    let display_bounds: Vec<_> = displays
        .iter()
        .map(|&id| CGDisplay::new(id).bounds())
        .collect();

    windows.iter().any(|window| {
        // Quartz 保证窗口列表元素为字典，OwnerPID 为 CFNumber，Bounds 为 CFDictionary。
        let info: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule((*window).cast()) };
        let Some(owner) = info.find(unsafe { kCGWindowOwnerPID.cast() }) else {
            return false;
        };
        let owner = unsafe { CFNumber::wrap_under_get_rule((*owner).cast()) };
        if owner.to_i32() != Some(pid) {
            return false;
        }

        let Some(bounds) = info.find(unsafe { kCGWindowBounds.cast() }) else {
            return false;
        };
        let bounds = unsafe { CFDictionary::wrap_under_get_rule((*bounds).cast()) };
        let Some(rect) = CGRect::from_dict_representation(&bounds) else {
            return false;
        };

        display_bounds.iter().any(|display| {
            (rect.origin.x - display.origin.x).abs() <= 1.0
                && (rect.origin.y - display.origin.y).abs() <= 1.0
                && (rect.size.width - display.size.width).abs() <= 1.0
                && (rect.size.height - display.size.height).abs() <= 1.0
        })
    })
}

/// 通过异步任务派发清理，确保事件回调返回后才释放回调自身。
fn schedule_remove_idle_tap(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = handle.run_on_main_thread(remove_idle_tap) {
            log::warn!("remove clipboard mouse event tap failed: {err}");
        }
    });
}

/// Quartz 的桌面坐标从主屏左上计起，AppKit 的坐标从主屏左下计起，单位都是点。
fn clipboard_contains_point(app: &AppHandle, event: &CGEvent) -> bool {
    let Some(window) = app.get_webview_window(CLIPBOARD_WINDOW_LABEL) else {
        return false;
    };
    let Ok(raw_window) = window.ns_window() else {
        return false;
    };
    let Some(window) = (unsafe { raw_window.cast::<NSWindow>().as_ref() }) else {
        return false;
    };
    if !window.isVisible() || !window.isOnActiveSpace() {
        return false;
    }

    let rect = window.frame();
    let point = event.location();
    let y = CGDisplay::main().bounds().size.height - point.y;

    point.x >= rect.origin.x
        && point.x < rect.origin.x + rect.size.width
        && y > rect.origin.y
        && y <= rect.origin.y + rect.size.height
}
