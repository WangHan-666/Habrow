//! The drop-down menu, drawn like the rest of the browser. Its entries are real
//! buttons, so arrow keys, Tab, Escape and screen readers work.

use std::{
    cell::{Cell, RefCell},
    time::Instant,
};

use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::theme::{self, Look, PAINT, Role};

pub enum Entry {
    Item {
        id: u16,
        icon: &'static str,
        label: String,
        hint: &'static str,
    },
    /// A downloaded file: taller, with a second line under its name.
    File {
        id: u16,
        icon: isize,
        name: String,
        detail: String,
        percent: Option<u8>,
    },
    Line,
}

pub fn item(id: u16, icon: &'static str, label: &str, hint: &'static str) -> Entry {
    Entry::Item { id, icon, label: label.into(), hint }
}

struct Open {
    window: HWND,
    owner: HWND,
    /// The control the menu acts on, passed back with the chosen command.
    target: HWND,
    /// Height of each separator inside the menu.
    lines: Vec<i32>,
    buttons: Vec<HWND>,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    static CLOSED: Cell<Option<(isize, Instant)>> = const { Cell::new(None) };
}

const CLASS: PCWSTR = w!("HabrowMenu");

pub fn register() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(menu_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

pub fn window() -> Option<HWND> {
    OPEN.with_borrow(|o| o.as_ref().map(|o| o.window))
}

/// True if a click on `target` is the one that just closed its menu.
pub fn just_closed(target: HWND) -> bool {
    CLOSED.get().is_some_and(|(t, at)| t == target.0 as isize && at.elapsed().as_millis() < 250)
}

/// Opens at screen position `at`: its top right corner if `right`, else top left.
pub fn show(owner: HWND, at: POINT, right: bool, target: HWND, entries: &[Entry]) {
    close();
    let dpi = unsafe { GetDpiForWindow(owner) } as i32;
    let px = |v: i32| v * dpi / 96;
    let files = entries.iter().any(|e| matches!(e, Entry::File { .. }));
    let width = px(if files { 380 } else { 320 });
    let tall = |entry: &Entry| match entry {
        Entry::Line => px(9),
        Entry::File { .. } => px(56),
        Entry::Item { .. } => px(34),
    };
    let height: i32 = px(12) + entries.iter().map(tall).sum::<i32>();
    let mut x = if right { at.x - width } else { at.x };
    let mut y = at.y;
    let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        if GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool() {
            x = x.min(screen.rcWork.right - width).max(screen.rcWork.left);
            y = y.min(screen.rcWork.bottom - height).max(screen.rcWork.top);
        }
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let instance = HINSTANCE(instance.0);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Menu"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(instance),
            None,
        ) else {
            return;
        };
        let round = DWMWCP_ROUND;
        // Windows 11 only; square corners elsewhere.
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of_val(&round) as u32,
        );
        let mut open = Open { window, owner, target, lines: Vec::new(), buttons: Vec::new() };
        let mut top = px(6);
        for entry in entries {
            // The name read out, what is painted, and how.
            let (id, name, shown, role) = match entry {
                Entry::Line => {
                    open.lines.push(top + px(4));
                    top += tall(entry);
                    continue;
                }
                Entry::Item { id, icon, label, hint } => {
                    (id, label.clone(), label.clone(), Role::MenuItem { icon, hint })
                }
                Entry::File { id, icon, name, detail, percent } => {
                    let role = Role::FileItem { icon: *icon, percent: *percent };
                    (id, format!("{name}  {detail}"), format!("{name}\t{detail}"), role)
                }
            };
            let button = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                &HSTRING::from(name),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                1,
                top,
                width - 2,
                tall(entry),
                Some(window),
                Some(HMENU(*id as usize as *mut _)),
                Some(instance),
                None,
            );
            if let Ok(button) = button {
                let look = Look { role, text: shown };
                PAINT.with_borrow_mut(|p| p.looks.insert(button.0 as isize, look));
                open.buttons.push(button);
            }
            top += tall(entry);
        }
        let first = open.buttons.first().copied();
        OPEN.set(Some(open));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetFocus(first);
    }
}

thread_local! {
    static HIT: std::cell::Cell<theme::FileHit> = std::cell::Cell::default();
}

/// Where on the chosen entry the click was.
pub fn hit() -> theme::FileHit {
    HIT.get()
}

pub fn close() {
    if let Some(window) = window() {
        let _ = unsafe { DestroyWindow(window) };
    }
}

extern "system" fn menu_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
            let id = wparam.0 as u16;
            // Read while the entry is still there: a download has buttons of its own.
            HIT.set(theme::file_hit(HWND(lparam.0 as *mut _)));
            let chosen = OPEN.with_borrow(|o| o.as_ref().map(|o| (o.owner, o.target)));
            close();
            // Escape arrives as IDCANCEL.
            if let Some((owner, target)) = chosen
                && id != IDCANCEL.0 as u16
            {
                super::run_command(owner, id, target);
            }
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points to an NMHDR for the duration of the call.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if header.code == NM_CUSTOMDRAW {
                // SAFETY: NM_CUSTOMDRAW from a button carries an NMCUSTOMDRAW.
                let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
                if draw.dwDrawStage == CDDS_PREPAINT && theme::draw_button(draw) {
                    return LRESULT(CDRF_SKIPDEFAULT as isize);
                }
            }
        }
        WM_PAINT => unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut paint);
            let mut client = RECT::default();
            if GetClientRect(window, &mut client).is_ok() {
                let lines = OPEN.with_borrow(|o| o.as_ref().map(|o| o.lines.clone())).unwrap_or_default();
                theme::paint_menu(dc, client, &lines);
            }
            let _ = EndPaint(window, &paint);
        },
        // Clicking anywhere else dismisses the menu.
        WM_ACTIVATE if wparam.0 as u16 == WA_INACTIVE as u16 => {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        WM_DESTROY => {
            if let Some(open) = OPEN.with_borrow_mut(Option::take) {
                for button in open.buttons {
                    PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
                }
                CLOSED.set(Some((open.target.0 as isize, Instant::now())));
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
