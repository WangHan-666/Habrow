//! Hover text for the icon buttons, from the native tooltip control.
//!
//! The text is the button's accessible name, asked for when it is about to show, so it
//! never has to be kept up to date.

use std::cell::{Cell, RefCell};

use windows::{
    Win32::{Foundation::*, UI::Controls::*, UI::WindowsAndMessaging::*},
    core::{PCWSTR, PWSTR},
};

thread_local! {
    static TIP: Cell<isize> = const { Cell::new(0) };
    // Must outlive the notification that asked for it.
    static TEXT: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

pub fn create(window: HWND, instance: HINSTANCE) {
    let style = WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX);
    let tip = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            style,
            0,
            0,
            0,
            0,
            Some(window),
            None,
            Some(instance),
            None,
        )
    };
    if let Ok(tip) = tip {
        TIP.set(tip.0 as isize);
        // A long page title wraps instead of running across the screen.
        unsafe { SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(420))) };
    }
}

fn send(message: u32, control: HWND) {
    let tip = HWND(TIP.get() as *mut _);
    let Ok(window) = (unsafe { GetParent(control) }) else { return };
    if tip.0.is_null() {
        return;
    }
    let info = TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: window,
        uId: control.0 as usize,
        // LPSTR_TEXTCALLBACKW: ask through TTN_GETDISPINFOW.
        lpszText: PWSTR(-1isize as *mut u16),
        ..Default::default()
    };
    unsafe { SendMessageW(tip, message, None, Some(LPARAM(&info as *const _ as isize))) };
}

pub fn add(control: HWND) {
    send(TTM_ADDTOOLW, control);
}

/// Call before destroying a control that was added.
pub fn remove(control: HWND) {
    send(TTM_DELTOOLW, control);
}

/// Asks for the text of the tip on screen again.
pub fn update() {
    let tip = HWND(TIP.get() as *mut _);
    if !tip.0.is_null() {
        unsafe { SendMessageW(tip, TTM_UPDATE, None, None) };
    }
}

/// Answers TTN_GETDISPINFOW with the control's name, then its shortcut key if any.
pub fn describe(info: &mut NMTTDISPINFOW, keys: impl Fn(u16) -> &'static str, more: Option<String>) {
    let control = HWND(info.hdr.idFrom as *mut _);
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(control, &mut buffer) }.max(0) as usize;
    let mut text = buffer[..length].to_vec();
    let keys = keys(unsafe { GetDlgCtrlID(control) } as u16);
    if !keys.is_empty() {
        text.extend(format!("  ({keys})").encode_utf16());
    }
    if let Some(more) = more {
        text.extend(format!("\n{more}").encode_utf16());
    }
    text.push(0);
    TEXT.with_borrow_mut(|kept| {
        *kept = text;
        info.lpszText = PWSTR(kept.as_mut_ptr());
    });
}
