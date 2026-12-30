//! Dragging a tab: along the strip to reorder, onto another window's strip to
//! move it there, anywhere else to give it its own window.
//!
//! Each window is its own process, so a tab that changes windows is loaded
//! again from its address.

use std::cell::{Cell, RefCell};

use browser_core::tabs::{MAX_MOVED_URL, can_move, drop_index, pack_tab, unpack_tab};
use windows::Win32::{Graphics::Gdi::ScreenToClient, System::DataExchange::COPYDATASTRUCT};

use super::*;

/// Marks our message among those any program may send.
const MAGIC: usize = 0x4854_4142;
/// How far, at 96 DPI, the pointer may stray from a tab strip and still be on it.
const SLACK: i32 = 16;

#[derive(Clone, Copy)]
struct Drag {
    /// The title button of the tab.
    button: isize,
    start: POINT,
    /// The pointer has moved far enough that this is no longer a click.
    moving: bool,
    /// Where the tab was, for Escape.
    origin: usize,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    /// Tabs taken from other windows and not opened yet, with where they were let go.
    static ARRIVED: RefCell<Vec<(String, i32)>> = const { RefCell::new(Vec::new()) };
}

/// Posted after a drag, with the tab's button and the screen position.
pub const DROPPED: u32 = WM_APP + 7;
/// Posted after another window has handed over a tab.
pub const ARRIVAL: u32 = WM_APP + 8;

fn message_position() -> POINT {
    let at = unsafe { GetMessagePos() };
    POINT { x: at as i16 as i32, y: (at >> 16) as i16 as i32 }
}

/// Watches the messages of a tab's title button. True if the message is used up.
pub fn handle(button: HWND, message: u32, wparam: WPARAM) -> bool {
    let key = button.0 as isize;
    let current = DRAG.get().filter(|d| d.button == key);
    match message {
        WM_LBUTTONDOWN => {
            DRAG.set(Some(Drag { button: key, start: message_position(), moving: false, origin: 0 }));
        }
        WM_MOUSEMOVE if wparam.0 & 1 != 0 => {
            let Some(mut drag) = current else { return false };
            let at = message_position();
            if !drag.moving {
                let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
                if (at.x - drag.start.x).abs() <= dx && (at.y - drag.start.y).abs() <= dy {
                    return false;
                }
                drag.moving = true;
                drag.origin = with(|app| app.tab_index(button)).flatten().unwrap_or(0);
                DRAG.set(Some(drag));
                menu::close();
            }
            let Ok(window) = (unsafe { GetParent(button) }) else { return true };
            let over_strip = habrow_strip_at(at).is_some();
            if over_strip && root_at(at) == window {
                with(|app| app.drag_over(button, at.x));
            }
            // Elsewhere, letting go opens a window.
            let cursor = if over_strip { IDC_ARROW } else { IDC_SIZEALL };
            if let Ok(cursor) = unsafe { LoadCursorW(None, cursor) } {
                unsafe { SetCursor(Some(cursor)) };
            }
            return true;
        }
        WM_LBUTTONUP => {
            DRAG.set(None);
            if current.is_some_and(|d| d.moving) {
                release(button);
                if let Ok(window) = unsafe { GetParent(button) } {
                    // Later: dropping may destroy the button that is being handled here.
                    let at = LPARAM(unsafe { GetMessagePos() } as isize);
                    let _ = unsafe { PostMessageW(Some(window), DROPPED, WPARAM(button.0 as usize), at) };
                }
                return true;
            }
        }
        // Something else took the mouse: the tab stays where it is.
        WM_CAPTURECHANGED if current.is_some_and(|d| d.moving) => DRAG.set(None),
        _ => {}
    }
    false
}

/// Ends the pressed look without the button reporting a click.
fn release(button: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(button, BM_SETSTATE, Some(WPARAM(0)), None);
    }
}

/// Escape during a drag puts the tab back. False if nothing was being dragged.
pub fn cancel() -> bool {
    let Some(drag) = DRAG.get().filter(|d| d.moving) else { return false };
    DRAG.set(None);
    let button = HWND(drag.button as *mut _);
    release(button);
    with(|app| {
        if let Some(index) = app.tab_index(button) {
            app.move_tab(index, drag.origin);
        }
    });
    true
}

fn root_at(at: POINT) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) }
}

/// The Habrow window, this one or another, whose tab strip is under `at`.
fn habrow_strip_at(at: POINT) -> Option<HWND> {
    // The slack also reaches above the window, where the pointer is over nothing of ours.
    let slack = |window: HWND| SLACK * unsafe { GetDpiForWindow(window) } as i32 / 96;
    let window = [0, 1, -1].into_iter().find_map(|step| {
        let probe = POINT { x: at.x, y: at.y + step * SLACK };
        let root = root_at(probe);
        let mut class = [0u16; 32];
        let length = unsafe { GetClassNameW(root, &mut class) } as usize;
        (String::from_utf16_lossy(&class[..length]) == "HabrowWindow").then_some(root)
    })?;
    let mut point = at;
    let mut area = RECT::default();
    unsafe {
        let _ = ScreenToClient(window, &mut point);
        GetClientRect(window, &mut area).ok()?;
    }
    let strip = STRIP * unsafe { GetDpiForWindow(window) } as i32 / 96;
    let inside =
        point.x >= 0 && point.x < area.right && point.y >= -slack(window) && point.y < strip + slack(window);
    inside.then_some(window)
}

/// Handles `DROPPED`.
pub fn dropped(window: HWND, wparam: WPARAM, lparam: LPARAM) {
    let button = HWND(wparam.0 as *mut _);
    let at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
    match habrow_strip_at(at) {
        Some(target) if target == window => {
            with(|app| {
                if let Some(index) = app.tab_index(button) {
                    app.activate(index);
                }
            });
        }
        Some(target) => send(window, target, button),
        None => detach(button, at),
    }
}

/// Hands the tab to another window, and lets go only once it has been taken.
fn send(window: HWND, target: HWND, button: HWND) {
    let moved = with(|app| {
        let index = app.tab_index(button)?;
        Some((app.tabs[index].id, app.private, app.movable(index)?))
    });
    let Some(Some((id, private, url))) = moved else { return };
    let data = pack_tab(private, &url);
    let copy = COPYDATASTRUCT { dwData: MAGIC, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
    let mut answer = 0;
    // Not inside `with`: windows can message each other while this waits.
    let sent = unsafe {
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(window.0 as usize),
            LPARAM(&copy as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            3000,
            Some(&mut answer),
        )
    };
    if sent.0 != 0 && answer == 1 {
        let _ = unsafe { SetForegroundWindow(target) };
        with(|app| app.give_up_tab(id));
    }
}

/// Opens the tab in a new window at `at`. A window's only tab already has one.
pub fn detach(button: HWND, at: POINT) {
    let moved = with(|app| {
        let index = app.tab_index(button).unwrap_or(app.active);
        if app.tabs.len() < 2 {
            app.activate(index);
            return None;
        }
        Some((app.tabs[index].id, app.private, app.movable(index)?))
    });
    let Some(Some((id, private, url))) = moved else { return };
    let started = std::env::current_exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        if private {
            command.arg("--private");
        }
        // A window of its own, not one that puts back what other windows left open.
        command.arg("--new-window");
        command.arg(format!("--at={},{}", at.x, at.y));
        if !url.is_empty() {
            command.arg(url);
        }
        command.spawn()
    });
    match started {
        Ok(_) => {
            with(|app| app.give_up_tab(id));
        }
        Err(error) => error_box(&format!("Could not open a new window: {error}")),
    }
}

/// A tab arriving from another window. It is opened after this returns, because
/// WebView2 cannot be called while another process waits for the answer.
pub fn receive(window: HWND, lparam: LPARAM) -> bool {
    // SAFETY: for WM_COPYDATA, lparam points to a COPYDATASTRUCT for the duration of the call.
    let copy = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    let length = copy.cbData as usize;
    if copy.dwData != MAGIC || copy.lpData.is_null() || !(1..=MAX_MOVED_URL + 1).contains(&length) {
        return false;
    }
    // SAFETY: the system copied `cbData` bytes into this process.
    let data = unsafe { std::slice::from_raw_parts(copy.lpData as *const u8, length) };
    let Some(private) = with(|app| app.private) else { return false };
    let Some(url) = unpack_tab(data, private) else { return false };
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    ARRIVED.with_borrow_mut(|tabs| tabs.push((url.to_string(), at.x)));
    unsafe { PostMessageW(Some(window), ARRIVAL, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// Handles `ARRIVAL`.
pub fn open_arrived() {
    for (url, x) in ARRIVED.take() {
        with(|app| {
            let before = app.tabs.len();
            app.new_tab(url, None);
            if app.tabs.len() > before {
                app.slide(app.active, x);
            }
        });
    }
}

/// Puts a window made by `detach` under the pointer. `at` is `x,y`.
pub fn place(window: HWND, at: &str) -> Option<()> {
    let (x, y) = at.split_once(',')?;
    let at = POINT { x: x.parse().ok()?, y: y.parse().ok()? };
    let mut area = RECT::default();
    let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        GetWindowRect(window, &mut area).ok()?;
        GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut screen).ok().ok()?;
    }
    let work = screen.rcWork;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    // The pointer ends up on the first tab.
    let left = (at.x - 120).min(work.right - width).max(work.left);
    let top = (at.y - 20).min(work.bottom - height).max(work.top);
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(window, None, left, top, 0, 0, flags).ok() }
}

impl App {
    /// The address to reopen a tab with, if it can change windows.
    pub(super) fn movable(&self, index: usize) -> Option<String> {
        let tab = self.tabs.get(index)?;
        let url = tab.page.borrow().url.clone();
        // An empty address with a page behind it is a popup, which would be lost.
        let lost = tab.settings || tab.popup.is_some() || (url.is_empty() && tab.view.is_some());
        (!lost && can_move(&url)).then_some(url)
    }

    /// Horizontal centres of all tabs but one, in screen coordinates.
    fn centres(&self, without: usize) -> Vec<i32> {
        let others = self.tabs.iter().enumerate().filter(|(i, _)| *i != without);
        others
            .map(|(_, tab)| {
                let (mut title, mut close) = (RECT::default(), RECT::default());
                unsafe {
                    let _ = GetWindowRect(tab.button, &mut title);
                    if IsWindowVisible(tab.close).as_bool() {
                        let _ = GetWindowRect(tab.close, &mut close);
                    }
                }
                (title.left + title.right.max(close.right)) / 2
            })
            .collect()
    }

    fn slide(&mut self, from: usize, x: i32) {
        let pinned_others = self.tabs.iter().enumerate().filter(|(i, t)| *i != from && t.pinned).count();
        let to = drop_index(x, &self.centres(from), pinned_others, self.tabs[from].pinned);
        if to != from {
            self.move_tab(from, to);
        }
    }

    fn drag_over(&mut self, button: HWND, x: i32) {
        if let Some(from) = self.tab_index(button) {
            self.slide(from, x);
        }
    }

    /// Closes a tab that now lives in another window.
    fn give_up_tab(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        // Closing the window would cancel its downloads.
        if self.tabs.len() == 1 && self.files.iter().any(Download::unfinished) {
            self.new_tab(String::new(), None);
        }
        self.close_tab(index);
    }
}
