use std::cell::{Cell, RefCell};

use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopSource};
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
    CallbackResult, EventField,
};
use objc2_app_kit::NSWindow;
use tauri::{AppHandle, Manager};

use super::schedule_open_clipboard;
use crate::settings::ClipboardMouseButton;
use crate::window::CLIPBOARD_WINDOW_LABEL;

struct MouseTap {
    tap: CGEventTap<'static>,
    source: CFRunLoopSource,
}

thread_local! {
    static MOUSE_TAP: RefCell<Option<MouseTap>> = const { RefCell::new(None) };
    static OPEN_BUTTON: Cell<ClipboardMouseButton> = const { Cell::new(ClipboardMouseButton::Disabled) };
    static CONSUMED_BUTTONS: Cell<u8> = const { Cell::new(0) };
}

pub fn set_open_button(app: &AppHandle, button: ClipboardMouseButton) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        OPEN_BUTTON.set(button);

        if button == ClipboardMouseButton::Disabled {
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
    if OPEN_BUTTON.get() != ClipboardMouseButton::Disabled || CONSUMED_BUTTONS.get() != 0 {
        return;
    }

    if let Some(tap) = MOUSE_TAP.take() {
        CFRunLoop::get_current().remove_source(&tap.source, unsafe { kCFRunLoopCommonModes });
    }
}

/// 仅拦截窗外的绑定按键，并拦截同一次点击的拖动和松开事件。
fn handle_mouse_event(app: &AppHandle, kind: CGEventType, event: &CGEvent) -> CallbackResult {
    match kind {
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
            CONSUMED_BUTTONS.set(0);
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

    let button = match event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER) {
        2 => ClipboardMouseButton::Middle,
        3 => ClipboardMouseButton::Back,
        4 => ClipboardMouseButton::Forward,
        _ => return CallbackResult::Keep,
    };
    let mask = button as u8;
    let consumed = CONSUMED_BUTTONS.get();

    if consumed & mask != 0 {
        if matches!(kind, CGEventType::OtherMouseUp) {
            CONSUMED_BUTTONS.set(consumed & !mask);
            if OPEN_BUTTON.get() == ClipboardMouseButton::Disabled {
                schedule_remove_idle_tap(app);
            }
        }
        return CallbackResult::Drop;
    }

    if matches!(kind, CGEventType::OtherMouseDown)
        && OPEN_BUTTON.get() == button
        && !clipboard_contains_point(app, event)
    {
        CONSUMED_BUTTONS.set(consumed | mask);
        schedule_open_clipboard(app);
        return CallbackResult::Drop;
    }

    CallbackResult::Keep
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
