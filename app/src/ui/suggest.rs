//! The list under the address bar. It never takes the focus, so typing goes on.
//! Its rows are real buttons, so screen readers can find and press them.

use std::cell::RefCell;

use browser_core::suggest::Suggestion;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, HiDpi::GetDpiForWindow, Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::theme::{self, Look, PAINT, Role};

struct Open {
    window: HWND,
    buttons: Vec<HWND>,
    items: Vec<Suggestion>,
    selected: Option<usize>,
    /// What was in the address bar before the arrow keys replaced it.
    typed: String,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

const CLASS: PCWSTR = w!("HabrowSuggest");
/// Posted to the browser window with the chosen row in `wparam`.
pub const PICKED: u32 = WM_APP + 4;

pub fn register() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(popup_proc),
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

pub fn is_open() -> bool {
    OPEN.with_borrow(Option::is_some)
}

/// The address of a row.
pub fn url(index: usize) -> Option<String> {
    OPEN.with_borrow(|o| Some(o.as_ref()?.items.get(index)?.url.clone()))
}

pub fn close() {
    let window = OPEN.with_borrow(|o| o.as_ref().map(|o| o.window));
    if let Some(window) = window {
        let _ = unsafe { DestroyWindow(window) };
    }
}

/// Closes, and returns what was typed if the arrow keys had replaced it.
pub fn dismiss() -> Option<String> {
    let typed = OPEN.with_borrow(|o| {
        let open = o.as_ref()?;
        open.selected.map(|_| open.typed.clone())
    });
    close();
    typed
}

/// Moves the selection, wrapping through "nothing selected", and returns the
/// text the address bar should now show.
pub fn step(down: bool) -> Option<String> {
    let text = OPEN.with_borrow_mut(|o| {
        let open = o.as_mut()?;
        // Row 0 stands for what was typed.
        let rows = open.items.len() + 1;
        let now = open.selected.map_or(0, |i| i + 1);
        let next = if down { (now + 1) % rows } else { (now + rows - 1) % rows };
        open.selected = next.checked_sub(1);
        Some(open.selected.map_or_else(|| open.typed.clone(), |i| open.items[i].url.clone()))
    });
    paint();
    text
}

/// Gives every button its row.
fn paint() {
    let rows: Vec<(HWND, String, bool)> = OPEN.with_borrow(|o| {
        let Some(open) = o else { return Vec::new() };
        open.buttons
            .iter()
            .zip(&open.items)
            .enumerate()
            .map(|(i, (button, item))| {
                let title = if item.title.is_empty() { &item.url } else { &item.title };
                let text = format!("{}\t{}", title.replace('\t', " "), item.url);
                (*button, text, open.selected == Some(i))
            })
            .collect()
    });
    for (button, text, selected) in rows {
        let _ = unsafe { SetWindowTextW(button, &HSTRING::from(text.replace('\t', ", "))) };
        let look = Look { role: Role::Suggestion { selected }, text };
        PAINT.with_borrow_mut(|p| p.looks.insert(button.0 as isize, look));
        let _ = unsafe { InvalidateRect(Some(button), None, false) };
    }
}

/// Shows `items` under `anchor`, given in screen coordinates.
pub fn show(owner: HWND, anchor: RECT, typed: &str, items: Vec<Suggestion>) {
    if items.is_empty() {
        close();
        return;
    }
    let dpi = unsafe { GetDpiForWindow(owner) } as i32;
    let px = |v: i32| v * dpi / 96;
    let (width, row) = (anchor.right - anchor.left, px(46));
    let height = px(12) + row * items.len() as i32;
    let Ok(instance) = (unsafe { GetModuleHandleW(None) }) else { return };
    let instance = HINSTANCE(instance.0);
    let existing = OPEN.with_borrow(|o| o.as_ref().map(|o| (o.window, o.buttons.clone())));
    let (window, mut buttons) = match existing {
        Some(open) => open,
        None => {
            let created = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    CLASS,
                    w!("Suggestions"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    Some(owner),
                    None,
                    Some(instance),
                    None,
                )
            };
            let Ok(window) = created else { return };
            let round = DWMWCP_ROUND;
            // Windows 11 only; square corners elsewhere.
            let _ = unsafe {
                DwmSetWindowAttribute(
                    window,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                    size_of_val(&round) as u32,
                )
            };
            (window, Vec::new())
        }
    };
    while buttons.len() > items.len() {
        if let Some(button) = buttons.pop() {
            PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
            let _ = unsafe { DestroyWindow(button) };
        }
    }
    while buttons.len() < items.len() {
        let button = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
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
        let Ok(button) = button else { break };
        let _ = unsafe { SetWindowSubclass(button, Some(row_proc), 1, 0) };
        buttons.push(button);
    }
    for (i, button) in buttons.iter().enumerate() {
        let top = px(6) + row * i as i32;
        let _ = unsafe { SetWindowPos(*button, None, 1, top, width - 2, row, SWP_NOZORDER | SWP_NOACTIVATE) };
    }
    OPEN.set(Some(Open { window, buttons, items, selected: None, typed: typed.into() }));
    paint();
    unsafe {
        let _ = SetWindowPos(window, None, anchor.left, anchor.bottom + px(2), width, height, SWP_NOACTIVATE);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = InvalidateRect(Some(window), None, true);
    }
}

/// A button normally takes the focus when pressed, which would end the typing.
unsafe extern "system" fn row_proc(
    button: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let pick = || {
        let row = OPEN.with_borrow(|o| o.as_ref()?.buttons.iter().position(|b| *b == button));
        let owner = unsafe { GetParent(button).and_then(|popup| GetWindow(popup, GW_OWNER)) };
        if let (Some(row), Ok(owner)) = (row, owner) {
            let _ = unsafe { PostMessageW(Some(owner), PICKED, WPARAM(row), LPARAM(0)) };
        }
    };
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => LRESULT(0),
        WM_LBUTTONUP => {
            let (x, y) = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
            let mut area = RECT::default();
            let inside = unsafe { GetClientRect(button, &mut area) }.is_ok()
                && (0..area.right).contains(&x)
                && (0..area.bottom).contains(&y);
            if inside {
                pick();
            }
            LRESULT(0)
        }
        // How assistive technology presses a button.
        BM_CLICK => {
            pick();
            LRESULT(0)
        }
        _ => unsafe { DefSubclassProc(button, message, wparam, lparam) },
    }
}

extern "system" fn popup_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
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
                theme::paint_menu(dc, client, &[]);
            }
            let _ = EndPaint(window, &paint);
        },
        WM_DESTROY => {
            if let Some(open) = OPEN.with_borrow_mut(Option::take) {
                for button in open.buttons {
                    PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
                }
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
