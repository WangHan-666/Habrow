//! Small native dialogs that block until they are answered: `ask` for a choice between
//! buttons, `prompt` for text. Each runs its own message loop, so it must be called while
//! no `with(..)` borrow is held.

use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, PCWSTR, w},
};

use super::window::create_child;
use crate::theme::{self, Look, PAINT, Role};

const CLASS: PCWSTR = w!("HabrowDialog");
/// The dark layer over the window while a dialog is open.
const SCRIM: PCWSTR = w!("HabrowScrim");
/// How dark that layer is, out of 255.
const SHADE: u8 = 110;
/// A text that does not take `&` for a key hint (`SS_NOPREFIX`, which is in a `windows`
/// feature the app does not turn on).
const NO_PREFIX: u32 = 0x80;
/// Input this soon after the dialog appeared presses nothing: a click or key that was
/// meant for the page a moment earlier must not answer a question nobody has read.
const ARM: Duration = Duration::from_millis(400);
/// Ids of the buttons, above the ones `IsDialogMessage` uses by itself (`IDOK`, `IDCANCEL`).
const FIRST_BUTTON: usize = 100;
/// Sizes at 96 DPI.
const MARGIN: i32 = 24;
const LABEL: i32 = 22;
/// The rounded box of a text field, and the text box inside it.
const FIELD: i32 = 38;
const EDIT: i32 = 20;
const BUTTON: i32 = 34;

struct Dialog {
    window: HWND,
    /// The window that cannot be used while this one is open.
    owner: HWND,
    /// Fills the background; deleted with the dialog.
    brush: HBRUSH,
    /// The dark layer behind the dialog, if it has one.
    scrim: Option<HWND>,
    /// The boxes drawn around the text boxes.
    fields: Vec<RECT>,
    buttons: Vec<HWND>,
    edits: Vec<HWND>,
    /// The number of the button Enter presses.
    default: usize,
    shown: Instant,
}

thread_local! {
    /// The dialogs that are open, the innermost last.
    static OPEN: RefCell<Vec<Dialog>> = const { RefCell::new(Vec::new()) };
    /// The answer of the dialog that closed last, until `show` takes it.
    static ANSWER: RefCell<Option<(usize, Vec<String>)>> = const { RefCell::new(None) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

/// Shows `message` under `title` with a button for each name, and waits for one. Returns
/// the number of the button that was clicked, or `None` when the dialog was closed with
/// Escape or its close button, which callers take as their careful answer. The `default`
/// button is the one Enter presses and the one that has the focus at first. Tab and the
/// arrow keys move the focus, and Enter or Space then press the button that has it.
pub fn ask(owner: HWND, title: &str, message: &str, buttons: &[&str], default: usize) -> Option<usize> {
    let default = default.min(buttons.len().checked_sub(1)?);
    show(owner, title, message, &[], buttons, default).map(|(chosen, _)| chosen)
}

/// Shows `title` with a text box for every `(label, initial text)`, and waits. Returns the
/// trimmed texts once `confirm` is clicked, else `None`.
pub fn prompt(owner: HWND, title: &str, fields: &[(&str, &str)], confirm: &str) -> Option<Vec<String>> {
    let trimmed = |texts: Vec<String>| texts.iter().map(|t| t.trim().to_string()).collect();
    show(owner, title, "", fields, &[confirm, "Cancel"], 0)
        .filter(|(chosen, _)| *chosen == 0)
        .map(|(_, texts)| trimmed(texts))
}

/// Creates, shows and runs a dialog. Its owner cannot be used meanwhile.
fn show(
    owner: HWND,
    title: &str,
    message: &str,
    fields: &[(&str, &str)],
    buttons: &[&str],
    default: usize,
) -> Option<(usize, Vec<String>)> {
    let dialog = build(owner, title, message, fields, buttons, default)?;
    let (window, owner) = (dialog.window, dialog.owner);
    let first = dialog.edits.first().or_else(|| dialog.buttons.get(default)).copied();
    OPEN.with_borrow_mut(|open| open.push(dialog));
    let saved = ANSWER.with_borrow_mut(|answer| answer.take());
    let scrim = dialog_scrim(window);
    unsafe {
        if let Some(scrim) = scrim {
            let _ = ShowWindow(scrim, SW_SHOWNOACTIVATE);
        }
        let _ = ShowWindow(window, SW_SHOW);
        if let Some(first) = first {
            let _ = SetFocus(Some(first));
            // A text box starts with its text selected, so that typing replaces it.
            let _ = SendMessageW(first, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    // The result tells whether the window was disabled already.
    let disabled = unsafe { EnableWindow(owner, false) }.as_bool();
    let mut message = MSG::default();
    while unsafe { IsWindow(Some(window)) }.as_bool() {
        // Zero is WM_QUIT, which the main loop must still see; below zero is an error.
        let got = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
        if got <= 0 {
            if got == 0 {
                unsafe { PostQuitMessage(0) };
            }
            break;
        }
        if !seen(window, &message) || enter(window, &message) {
            continue;
        }
        if !unsafe { IsDialogMessageW(window, &message) }.as_bool() {
            let _ = unsafe { TranslateMessage(&message) };
            unsafe { DispatchMessageW(&message) };
        }
    }
    if unsafe { IsWindow(Some(window)) }.as_bool() {
        let _ = unsafe { DestroyWindow(window) };
    }
    if !disabled {
        let _ = unsafe { EnableWindow(owner, true) };
    }
    ANSWER.with_borrow_mut(|answer| std::mem::replace(answer, saved))
}

/// The dark layer of the dialog with this window.
fn dialog_scrim(window: HWND) -> Option<HWND> {
    part(window, None, |d| d.scrim)
}

/// Covers what `owner` shows with a see-through dark layer, which belongs to `owner` and
/// takes no input and no focus. The dialog is shown after it and so lies above it.
fn shade(owner: HWND, instance: HINSTANCE) -> Option<HWND> {
    let mut area = RECT::default();
    let mut corner = POINT::default();
    // SAFETY: queries on a window of this process, into locals.
    unsafe {
        if IsIconic(owner).as_bool() {
            return None;
        }
        GetClientRect(owner, &mut area).ok()?;
        if !ClientToScreen(owner, &mut corner).as_bool() {
            return None;
        }
    }
    // SAFETY: a registered class, and an owner that lives longer than the layer.
    let scrim = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            SCRIM,
            w!(""),
            WS_POPUP,
            corner.x,
            corner.y,
            area.right,
            area.bottom,
            Some(owner),
            None,
            Some(instance),
            None,
        )
    }
    .ok()?;
    // SAFETY: the layered window made above.
    let _ = unsafe { SetLayeredWindowAttributes(scrim, COLORREF(0), SHADE, LWA_ALPHA) };
    Some(scrim)
}

/// False for a click or key meant for this dialog before the user can have seen it.
fn seen(window: HWND, message: &MSG) -> bool {
    // Whether the user has had time to look at the dialog.
    let ready = part(window, true, |d| d.shown.elapsed() >= ARM);
    let press = (WM_LBUTTONDOWN..=WM_MBUTTONDBLCLK).contains(&message.message)
        || (WM_KEYDOWN..=WM_SYSCHAR).contains(&message.message);
    ready || !press || !inside(window, message.hwnd)
}

/// Enter presses the button that has the focus, or else the default one, as in any
/// Windows dialog. Returns whether the message was Enter.
fn enter(window: HWND, message: &MSG) -> bool {
    if message.message != WM_KEYDOWN
        || message.wParam.0 != VK_RETURN.0 as usize
        || !inside(window, message.hwnd)
    {
        return false;
    }
    let focused = unsafe { GetFocus() };
    let button = part(window, None, |d| {
        let index = d.buttons.iter().position(|&b| b == focused).unwrap_or(d.default);
        d.buttons.get(index).map(|&b| (b, FIRST_BUTTON + index))
    });
    if let Some((button, id)) = button {
        let clicked = WPARAM(id | (BN_CLICKED as usize) << 16);
        unsafe { SendMessageW(window, WM_COMMAND, Some(clicked), Some(LPARAM(button.0 as isize))) };
    }
    true
}

/// Whether `control` is the dialog or one of its controls.
fn inside(window: HWND, control: HWND) -> bool {
    control == window || unsafe { IsChild(window, control) }.as_bool()
}

/// Answers with the chosen button, or with nothing, and closes the dialog.
fn end(window: HWND, chosen: Option<usize>) {
    let answer = part(window, None, |d| {
        let texts = d.edits.iter().map(|&edit| control_text(edit)).collect();
        chosen.map(|chosen| (chosen, texts))
    });
    ANSWER.with_borrow_mut(|slot| *slot = answer);
    let _ = unsafe { DestroyWindow(window) };
}

/// Creates the window and its controls, hidden. A dialog opened while another one is open
/// belongs to that one, so the other cannot be answered under it.
fn build(
    owner: HWND,
    title: &str,
    message: &str,
    fields: &[(&str, &str)],
    buttons: &[&str],
    default: usize,
) -> Option<Dialog> {
    register()?;
    let nested = OPEN.with_borrow(|open| open.last().map(|d| d.window));
    let owner = nested.unwrap_or(owner);
    let dpi = unsafe { GetDpiForWindow(owner) } as i32;
    let px = |v: i32| v * dpi / 96;
    let (palette, fonts) = PAINT.with_borrow(|p| (p.palette, p.fonts));
    let dc = unsafe { GetDC(Some(owner)) };
    let widths: Vec<i32> =
        buttons.iter().map(|t| (measure(dc, t, fonts.ui, 0).0 + px(36)).max(px(88))).collect();
    let inner =
        px(380).max(widths.iter().sum::<i32>() + px(8) * widths.len().saturating_sub(1) as i32).min(px(680));
    let title_height = measure(dc, title, fonts.heading, inner).1;
    let text_height = measure(dc, message, fonts.ui, inner).1;
    let _ = unsafe { ReleaseDC(Some(owner), dc) };

    let at = |top: i32, height: i32| RECT {
        left: px(MARGIN),
        top,
        right: px(MARGIN) + inner,
        bottom: top + height,
    };
    let text_top = px(MARGIN) + title_height + px(10);
    let mut y = text_top + if message.is_empty() { px(6) } else { text_height + px(16) };
    // No caption: there is nothing to drag, so the dialog stays where it is put.
    let style = WS_POPUP | WS_CLIPCHILDREN;
    let height = y + fields.len() as i32 * px(LABEL + FIELD + 14) + px(10 + BUTTON + MARGIN);
    let width = inner + 2 * px(MARGIN);
    // Centred on the owner. A minimised owner has no place to centre on, so Windows chooses.
    let mut owner_area = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut owner_area) };
    let (mut x, mut top) = (CW_USEDEFAULT, CW_USEDEFAULT);
    if !unsafe { IsIconic(owner) }.as_bool() {
        x = owner_area.left + (owner_area.right - owner_area.left - width) / 2;
        top = owner_area.top + (owner_area.bottom - owner_area.top - height) / 2;
    }
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }.ok()?.into();
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            &HSTRING::from(title),
            style,
            x,
            top,
            width,
            height,
            Some(owner),
            None,
            Some(instance),
            None,
        )
    }
    .ok()?;

    let controls = Controls { window, instance };
    let mut edits = Vec::new();
    let mut boxes = Vec::new();
    let mut made = Vec::new();
    // Made in one go: a control that cannot be made costs the whole dialog, not half of one.
    let placed = (|| -> Option<()> {
        let heading = at(px(MARGIN), title_height);
        controls.add(w!("STATIC"), title, NO_PREFIX, 0, heading, fonts.heading)?;
        if !message.is_empty() {
            controls.add(w!("STATIC"), message, NO_PREFIX, 0, at(text_top, text_height), fonts.ui)?;
        }
        for (label, initial) in fields {
            controls.add(w!("STATIC"), label, NO_PREFIX, 0, at(y, px(LABEL)), fonts.ui)?;
            y += px(LABEL);
            let style = WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
            let field = at(y, px(FIELD));
            let text = RECT {
                left: field.left + px(12),
                right: field.right - px(12),
                ..at(y + px(FIELD - EDIT) / 2, px(EDIT))
            };
            let edit = controls.add(w!("EDIT"), initial, style, 0, text, fonts.field)?;
            boxes.push(field);
            edits.push(edit);
            y += px(FIELD + 14);
        }
        y += px(10);
        let mut edge = px(MARGIN) + inner;
        for (index, (text, &width)) in buttons.iter().zip(&widths).enumerate() {
            edge -= width;
            let kind = if index == default { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON };
            let area = RECT { left: edge, right: edge + width, ..at(y, px(BUTTON)) };
            let button = controls.add(
                w!("BUTTON"),
                text,
                WS_TABSTOP.0 | kind as u32,
                FIRST_BUTTON + index,
                area,
                fonts.ui,
            )?;
            let look =
                Look { role: Role::DialogButton { primary: index == default }, text: (*text).to_string() };
            PAINT.with_borrow_mut(|p| p.looks.insert(button.0 as isize, look));
            made.push(button);
            edge -= px(8);
        }
        Some(())
    })();
    if placed.is_none() {
        for button in made {
            PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
        }
        // SAFETY: the window was created above and is ours to destroy.
        unsafe {
            let _ = DestroyWindow(window);
        }
        return None;
    }
    let brush = unsafe { CreateSolidBrush(color(palette.card)) };
    // Rounded corners, where Windows has them (11 and later).
    let corners = DWMWCP_ROUND;
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corners as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            size_of_val(&corners) as u32,
        )
    };
    let value = BOOL::from(dark());
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const BOOL).cast(),
            size_of_val(&value) as u32,
        )
    };
    // A dialog over another dialog needs no layer of its own.
    let scrim = if nested.is_none() { shade(owner, instance) } else { None };
    Some(Dialog {
        window,
        owner,
        brush,
        scrim,
        fields: boxes,
        buttons: made,
        edits,
        default,
        shown: Instant::now(),
    })
}

/// The dialog's controls: created empty by `create_child`, then named and placed.
struct Controls {
    window: HWND,
    instance: HINSTANCE,
}

impl Controls {
    /// A control at `area`. Its text is its accessible name.
    fn add(&self, class: PCWSTR, text: &str, style: u32, id: usize, area: RECT, font: HFONT) -> Option<HWND> {
        let control = create_child(self.window, self.instance, class, w!(""), style, id as u16).ok()?;
        unsafe {
            let _ = SetWindowTextW(control, &HSTRING::from(text));
            let size = (area.left, area.top, area.right - area.left, area.bottom - area.top);
            let _ = MoveWindow(control, size.0, size.1, size.2, size.3, false);
            let _ = SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        Some(control)
    }
}

/// Registers the window class, once.
fn register() -> Option<()> {
    if REGISTERED.get() {
        return Some(());
    }
    let scrim = WNDCLASSW {
        lpfnWndProc: Some(scrim_proc),
        hInstance: unsafe { GetModuleHandleW(None) }.ok()?.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.ok()?,
        hbrBackground: HBRUSH(unsafe { GetStockObject(BLACK_BRUSH) }.0),
        lpszClassName: SCRIM,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&scrim) } == 0 {
        return None;
    }
    let class = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(dialog_proc),
        hInstance: unsafe { GetModuleHandleW(None) }.ok()?.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.ok()?,
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return None;
    }
    REGISTERED.set(true);
    Some(())
}

extern "system" fn scrim_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the default handling, with the arguments as they came.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

extern "system" fn dialog_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // The close button and Alt+F4.
        WM_CLOSE => end(window, None),
        WM_COMMAND if (wparam.0 >> 16) == BN_CLICKED as usize => {
            // Escape arrives as IDCANCEL, which no button has.
            let chosen = (wparam.0 as u16).checked_sub(FIRST_BUTTON as u16).map(|id| id as usize);
            end(window, chosen);
        }
        // Should IsDialogMessage handle Enter itself, it asks for the default button.
        DM_GETDEFID => {
            let default = part(window, 0, |d| d.default + FIRST_BUTTON);
            return LRESULT((default | (DC_HASDEFID as usize) << 16) as isize);
        }
        WM_ERASEBKGND => {
            let mut client = RECT::default();
            if unsafe { GetClientRect(window, &mut client) }.is_ok() {
                let focused = unsafe { GetFocus() };
                let (boxes, typing) = part(window, (Vec::new(), None), |d| {
                    (d.fields.clone(), d.edits.iter().position(|&e| e == focused))
                });
                let dpi = unsafe { GetDpiForWindow(window) } as i32;
                theme::paint_dialog(HDC(wparam.0 as *mut _), client, &boxes, typing, dpi);
            }
            return LRESULT(1);
        }
        // The ring of a field follows the focus.
        WM_COMMAND if [EN_SETFOCUS, EN_KILLFOCUS].contains(&((wparam.0 >> 16) as u32)) => {
            let _ = unsafe { InvalidateRect(Some(window), None, true) };
        }
        WM_CTLCOLORSTATIC => {
            let (text, back) = PAINT.with_borrow(|p| (p.palette.text, p.palette.card));
            unsafe {
                SetTextColor(HDC(wparam.0 as *mut _), color(text));
                SetBkColor(HDC(wparam.0 as *mut _), color(back));
            }
            return LRESULT(background(window).0 as isize);
        }
        WM_CTLCOLOREDIT => return LRESULT(theme::edit_colors(HDC(wparam.0 as *mut _)).0 as isize),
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
        WM_DESTROY => {
            let closed = OPEN.with_borrow_mut(|open| {
                let index = open.iter().position(|d| d.window == window)?;
                Some(open.remove(index))
            });
            if let Some(dialog) = closed {
                for button in dialog.buttons {
                    PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
                }
                unsafe {
                    let _ = DeleteObject(dialog.brush.into());
                    if let Some(scrim) = dialog.scrim {
                        let _ = DestroyWindow(scrim);
                    }
                }
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Something of the dialog with this window, or `fallback` when there is none.
fn part<R>(window: HWND, fallback: R, get: impl FnOnce(&Dialog) -> R) -> R {
    OPEN.with_borrow(|open| open.iter().find(|d| d.window == window).map_or(fallback, get))
}

/// The brush that fills a dialog.
fn background(window: HWND) -> HBRUSH {
    part(window, HBRUSH::default(), |d| d.brush)
}

/// The width and height of `text`, wrapped at `width` unless that is zero.
fn measure(dc: HDC, text: &str, font: HFONT, width: i32) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut area = RECT { right: width, ..Default::default() };
    let format = DT_CALCRECT | DT_NOPREFIX | if width == 0 { DT_SINGLELINE } else { DT_WORDBREAK };
    unsafe {
        let old = SelectObject(dc, font.into());
        DrawTextW(dc, &mut wide, &mut area, format);
        SelectObject(dc, old);
    }
    (area.right, area.bottom)
}

fn control_text(control: HWND) -> String {
    let mut buffer = [0u16; 4096];
    let length = unsafe { GetWindowTextW(control, &mut buffer) } as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
}

/// Whether the theme is dark, read from how light its text is.
fn dark() -> bool {
    PAINT.with_borrow(|p| {
        let text = p.palette.text;
        let (red, green, blue) = ((text >> 16) & 255, (text >> 8) & 255, text & 255);
        red * 299 + green * 587 + blue * 114 > 128 * 1000
    })
}

/// `0xRRGGBB` as a colour reference, which counts from the other end.
fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb >> 16) | (rgb & 0xFF00) | ((rgb & 0xFF) << 16))
}
