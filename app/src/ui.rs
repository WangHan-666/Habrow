//! Native window, toolbar and tab strip. Everything here runs on the UI thread.

mod actions;
mod drag;
mod menu;
mod pages;
mod session;
mod store;
mod suggest;
mod tips;

use browser_core::session::Saved;
use session::Session;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use browser_core::{
    adblock::{Blocker, Cosmetic},
    browsing,
    history::History,
    omnibox,
    settings::{self, Dns, Search, Settings, Shortcut, Theme},
    suggest::suggest,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::{
    theme::{self, Look, PAINT, Role, Row, Scene, glyph},
    web::{self, Page},
};
use actions::{Download, open_downloads_folder};
use pages::{DOWNLOADS_SECTION, HISTORY_SECTION, SECTIONS, SHORTCUTS_SECTION};

const BACK: u16 = 100;
const FORWARD: u16 = 101;
const RELOAD: u16 = 102;
const DOWNLOADS: u16 = 103;
const NEW_TAB: u16 = 104;
const CLOSE_TAB: u16 = 105;
const SHIELD: u16 = 106;
const FOCUS_ADDRESS: u16 = 107;
const NEXT_TAB: u16 = 108;
const PREVIOUS_TAB: u16 = 109;
const SELECT_TAB: u16 = 110;
const CLOSE_THIS_TAB: u16 = 111;
const MINIMIZE: u16 = 112;
const MAXIMIZE: u16 = 113;
const QUIT: u16 = 114;
const MENU: u16 = 115;
const ADD_SHORTCUT: u16 = 116;
const SHOW_KEYS: u16 = 117;
const TOGGLE_ADBLOCK: u16 = 118;
const OPEN_SHORTCUT: u16 = 119;
const REMOVE_SHORTCUT: u16 = 120;
// One id per choice, in the order of `Search::ALL` and `Theme::ALL`.
const SEARCH_WITH: u16 = 130;
const THEME: u16 = 140;
const SETTINGS: u16 = 121;
const TOGGLE_SUSPEND: u16 = 122;
const TOGGLE_RESTORE: u16 = 124;
const OPEN_FOLDER: u16 = 123;
// One id per settings section, in the order of `SECTIONS`.
const SECTION: u16 = 150;

// The text box menu.
const EDIT_UNDO: u16 = 200;
const EDIT_CUT: u16 = 201;
const EDIT_COPY: u16 = 202;
const EDIT_PASTE: u16 = 203;
const EDIT_DELETE: u16 = 204;
const EDIT_ALL: u16 = 205;
const NEW_PRIVATE: u16 = 206;
const CLEAR_SITE_DATA: u16 = 207;
const TAB_DETACH: u16 = 208;
const TAB_LEFT: u16 = 209;
const TAB_RIGHT: u16 = 210;
const REOPEN_TAB: u16 = 211;
/// How many closed tabs can be brought back.
const CLOSED_KEPT: usize = 20;

const TAB_RELOAD: u16 = 160;
const TAB_DUPLICATE: u16 = 161;
const TAB_PIN: u16 = 162;
const TAB_MUTE: u16 = 163;
const TAB_CLOSE_OTHERS: u16 = 164;
const TAB_CLOSE: u16 = 165;
const ZOOM_IN: u16 = 166;
const ZOOM_OUT: u16 = 167;
const ZOOM_RESET: u16 = 168;
const HISTORY: u16 = 169;
const DOWNLOAD_ROW: u16 = 170;
const CLEAR_HISTORY: u16 = 171;
const HISTORY_ROW: u16 = 172;
const DELETE_VISIT: u16 = 173;
const FILE_OPEN: u16 = 174;
const FILE_SHOW: u16 = 175;
const FILE_PAUSE: u16 = 176;
const FILE_RESUME: u16 = 177;
const FILE_CANCEL: u16 = 178;
const FILE_FORGET: u16 = 179;
const DNS_WITH: u16 = 180;
/// The five newest downloads in the toolbar menu.
const RECENT_FILE: u16 = 190;
const SHOW_DOWNLOADS: u16 = 196;
const IDLE_BEFORE_SUSPEND: u64 = 5 * 60;

const ENGINE_READY: u32 = WM_APP + 1;
// Windows refuses to post WM_SETTINGCHANGE itself, so a theme change uses its own.
const APPLY_THEME: u32 = WM_APP + 2;
const INPUT_LEFT: u32 = WM_APP + 3;
// WM_APP + 4 is `suggest::PICKED`.
const RELOAD_SHARED: u32 = WM_APP + 5;
const SITE_DATA_CLEARED: u32 = WM_APP + 6;
const SUGGESTIONS: usize = 6;
const RELAYOUT_TIMER: usize = 2;

const KEYS: &str = "Ctrl+T\tNew tab\nCtrl+Shift+N\tNew private window\nCtrl+W\tClose tab\nCtrl+Shift+T\tReopen closed tab\nCtrl+Tab\tNext tab\nCtrl+Shift+Tab\tPrevious tab\n\
    Ctrl+L\tAddress bar\nCtrl+R\tReload\nAlt+Left\tBack\nAlt+Right\tForward\nCtrl+J\tDownloads\n\
    Ctrl+D\tAdd page to shortcuts\nCtrl+Shift+A\tAd blocker on/off for this site\n\
    Ctrl+H\tHistory\nCtrl+M\tMute tab\nCtrl+Shift+PageUp / PageDown\tMove tab\n\
    Ctrl+Shift+Delete\tClear cookies and cache\nCtrl+Plus / Minus / 0 or Ctrl+scroll\tZoom";

// Sizes at 96 DPI.
const STRIP: i32 = 42;
const BAR: i32 = 46;
const CAPTION_WIDTH: i32 = 46;
const TAB_WIDTH: i32 = 240;
const CLOSE_WIDTH: i32 = 30;

/// Toolbar buttons left of the address bar. The text is the accessible name.
const TOOLS: [(u16, PCWSTR, &str); 3] = [
    (BACK, w!("Back"), glyph::BACK),
    (FORWARD, w!("Forward"), glyph::FORWARD),
    (RELOAD, w!("Reload"), glyph::RELOAD),
];

struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl Popup {
    /// Every popup request must be completed, or the opening page hangs.
    fn finish(self, view: Option<&ICoreWebView2>) {
        unsafe {
            if let Some(view) = view {
                let _ = self.args.SetNewWindow(view);
            }
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }
}

#[derive(Default)]
struct Tab {
    id: u64,
    title: String,
    loading: bool,
    page: Rc<RefCell<Page>>,
    creating: bool,
    controller: Option<ICoreWebView2Controller>,
    view: Option<ICoreWebView2>,
    popup: Option<Popup>,
    button: HWND,
    close: HWND,
    /// Shows the native settings page instead of a web page.
    settings: bool,
    hidden_since: Option<Instant>,
    suspended: bool,
    pinned: bool,
    /// The tab whose page opened this one, to go back to when it closes.
    opener: Option<u64>,
    muted: bool,
    audible: bool,
    /// Zero until the page is zoomed.
    zoom: f64,
}

impl Tab {
    fn is_blank(&self) -> bool {
        !self.settings && self.view.is_none() && self.popup.is_none() && self.page.borrow().url.is_empty()
    }
}

struct App {
    window: HWND,
    instance: HINSTANCE,
    tools: Vec<HWND>,
    new_tab: HWND,
    captions: [HWND; 3],
    address: HWND,
    search: HWND,
    shield: HWND,
    downloads: HWND,
    menu: HWND,
    tiles: Vec<HWND>,
    /// Sidebar and rows of the settings page, with their command ids.
    page_controls: Vec<(HWND, u16)>,
    section: usize,
    /// First visible row of a long page, and the list entry behind each row.
    scroll: usize,
    row_keys: Vec<usize>,
    /// The file the open download menu refers to.
    picked_file: usize,
    files: Vec<Download>,
    history: History,
    /// Visits and, without a time, new titles that are not on disk yet.
    history_pending: Vec<(String, String, Option<u64>)>,
    zoom_chip: HWND,
    suspend_after: Duration,
    settings: Settings,
    shortcuts: Vec<Shortcut>,
    environment: Option<ICoreWebView2Environment>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    data_dir: PathBuf,
    /// A private window: nothing about where it goes is written to disk.
    private: bool,
    /// Where this window's tabs are kept for next time; none for a private one.
    session: Option<Session>,
    /// Addresses of closed tabs, the latest last.
    closed: Vec<String>,
    engines: mpsc::Receiver<Blocker>,
    /// Runs first in every new document; see `Blocker::document_script`.
    scriptlets: String,
    shown_address: String,
}

thread_local! {
    static ADBLOCK_ON: Cell<bool> = const { Cell::new(true) };
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static BLOCKER: RefCell<Option<Blocker>> = const { RefCell::new(None) };
}

/// Skips the call if the state is already borrowed, which happens when a Win32
/// call made from `f` sends a message back to us.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn error_box(message: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(message), w!("Habrow"), MB_OK | MB_ICONERROR);
    }
}

fn post(command: u16) {
    with(|app| unsafe {
        let _ = PostMessageW(Some(app.window), WM_COMMAND, WPARAM(command as usize), LPARAM(0));
    });
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// Returns true if the key is a browser shortcut; it then runs after this event.
pub fn shortcut(key: u16) -> bool {
    let (ctrl, shift, alt) = (key_down(VK_CONTROL), key_down(VK_SHIFT), key_down(VK_MENU));
    let command = match (ctrl, shift, alt, VIRTUAL_KEY(key)) {
        (true, false, false, VK_T) => NEW_TAB,
        (true, false, false, VK_W) => CLOSE_TAB,
        (true, false, false, VK_L) => FOCUS_ADDRESS,
        (true, false, false, VK_R) => RELOAD,
        (true, false, false, VK_TAB) => NEXT_TAB,
        (true, true, false, VK_TAB) => PREVIOUS_TAB,
        (true, true, false, VK_A) => SHIELD,
        (true, true, false, VK_N) => NEW_PRIVATE,
        (true, true, false, VK_T) => REOPEN_TAB,
        (true, false, false, VK_J) => DOWNLOADS,
        (true, false, false, VK_H) => HISTORY,
        (true, false, false, VK_M) => TAB_MUTE,
        (true, _, false, VK_OEM_PLUS | VK_ADD) => ZOOM_IN,
        (true, _, false, VK_OEM_MINUS | VK_SUBTRACT) => ZOOM_OUT,
        (true, false, false, VK_0 | VK_NUMPAD0) => ZOOM_RESET,
        (true, false, false, VK_D) => ADD_SHORTCUT,
        (true, true, false, VK_PRIOR) => TAB_LEFT,
        (true, true, false, VK_NEXT) => TAB_RIGHT,
        (true, true, false, VK_DELETE) => CLEAR_SITE_DATA,
        (false, false, true, VK_LEFT) => BACK,
        (false, false, true, VK_RIGHT) => FORWARD,
        _ => return false,
    };
    post(command);
    true
}

pub fn should_block(url: &str, source: &str, top: &str, kind: &str, method: &str) -> bool {
    if !ADBLOCK_ON.get() {
        return false;
    }
    BLOCKER.with_borrow_mut(|b| b.as_mut().is_some_and(|b| b.should_block(url, source, top, kind, method)))
}

pub fn cosmetic(url: &str) -> Option<Cosmetic> {
    if !ADBLOCK_ON.get() {
        return None;
    }
    BLOCKER.with_borrow(|b| b.as_ref()?.cosmetic(url))
}

pub fn generic_css(cosmetic: &Cosmetic, report: &str) -> String {
    BLOCKER.with_borrow(|b| b.as_ref().map(|b| b.generic_css(cosmetic, report)).unwrap_or_default())
}

pub fn environment_ready(environment: ICoreWebView2Environment) {
    with(|app| {
        app.environment = Some(environment);
        app.ensure_view();
    });
}

pub fn webview_failed(error: Option<windows::core::Error>) {
    let detail = error.map_or_else(|| "unknown error".to_string(), |e| e.message());
    error_box(&format!(
        "WebView2 could not start: {detail}\n\nInstall or repair the Microsoft Edge WebView2 Runtime:\n\
         https://developer.microsoft.com/microsoft-edge/webview2/"
    ));
}

pub fn controller_ready(tab: u64, controller: ICoreWebView2Controller) {
    with(|app| {
        let Some(environment) = app.environment.clone() else { return };
        let Some(index) = app.tabs.iter().position(|t| t.id == tab) else {
            // The tab was closed while WebView2 was starting.
            let _ = unsafe { controller.Close() };
            return;
        };
        let tab = &mut app.tabs[index];
        tab.creating = false;
        match web::attach(&environment, &controller, tab.id, tab.page.clone()) {
            Ok(view) => {
                if tab.muted {
                    web::set_muted(&view, true);
                }
                // The page loads once the scriptlets are in place.
                let (popup, loading) = (tab.popup.take(), view.clone());
                let url = tab.page.borrow().url.clone();
                web::set_document_script(&view, &tab.page, &app.scriptlets, move || match popup {
                    Some(popup) => popup.finish(Some(&loading)),
                    None => {
                        let _ = unsafe { loading.Navigate(&HSTRING::from(url)) };
                    }
                });
                tab.view = Some(view);
                tab.controller = Some(controller);
                app.layout();
                if app.active == index {
                    app.focus_page();
                }
                app.refresh();
            }
            Err(error) => {
                let _ = unsafe { controller.Close() };
                webview_failed(Some(error));
            }
        }
    });
}

pub fn refresh() {
    with(App::refresh);
}

pub fn set_loading(tab: u64, loading: bool) {
    with(|app| {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
            t.loading = loading;
        }
        app.refresh();
    });
}

pub fn set_title(tab: u64, title: String) {
    with(|app| {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
            t.title = title;
            let url = t.page.borrow().url.clone();
            if app.history.retitle(&url, &t.title) {
                app.history_pending.push((url, t.title.clone(), None));
            }
            app.refresh();
        }
    });
}

pub fn open_popup(
    opener: u64,
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
) {
    let popup = Popup { args, deferral };
    with(|app| {
        let before = app.tabs.len();
        app.new_tab(String::new(), Some(popup));
        if app.tabs.len() > before {
            app.tabs[app.active].opener = Some(opener);
        }
    });
}

pub fn visited(tab: u64) {
    with(|app| app.record_visit(tab));
}

pub fn set_audible(tab: u64, audible: bool) {
    with(|app| {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
            t.audible = audible;
            app.refresh();
        }
    });
}

pub fn set_favicon(tab: u64, stream: Option<IStream>) {
    with(|app| {
        if let Some(t) = app.tabs.iter().find(|t| t.id == tab) {
            theme::set_icon(t.button, stream);
        }
    });
}

/// A text box lost the focus. Runs afterwards, when the new owner is known.
fn input_left(window: HWND) {
    // A menu or another program in front keeps what was typed.
    if unsafe { GetForegroundWindow() } != window {
        return;
    }
    with(|app| {
        if ![app.address, app.search].contains(&unsafe { GetFocus() }) {
            app.cancel_input();
        }
    });
}

/// A click on the window itself, outside every control, leaves the text box.
fn click_outside(window: HWND) {
    let focus = unsafe { GetFocus() };
    if with(|app| [app.address, app.search].contains(&focus)) == Some(true) {
        let _ = unsafe { SetFocus(Some(window)) };
    }
}

thread_local! {
    /// The tab the middle button went down on.
    static MIDDLE_PRESSED: Cell<isize> = const { Cell::new(0) };
    /// Set by a click that is moving the focus into a text box.
    static SELECT_ON_RELEASE: Cell<bool> = const { Cell::new(false) };
}

/// Tracks which tab the mouse is over, across its two buttons.
unsafe extern "system" fn tab_proc(
    button: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    other: usize,
    title: usize,
) -> LRESULT {
    if title == button.0 as usize && drag::handle(button, message, wparam) {
        return LRESULT(0);
    }
    let other = HWND(other as *mut _);
    let pair = if title == button.0 as usize { [button, other] } else { [other, button] };
    let pair_keys = [pair[0].0 as isize, pair[1].0 as isize];
    let hover = |keys: [isize; 2]| {
        let old = PAINT.with_borrow_mut(|p| std::mem::replace(&mut p.hover, keys));
        if old != keys {
            for key in old.into_iter().chain(keys).filter(|k| *k != 0) {
                let _ = unsafe { InvalidateRect(Some(HWND(key as *mut _)), None, false) };
            }
        }
    };
    if message == WM_MBUTTONDOWN {
        MIDDLE_PRESSED.set(pair_keys[0]);
    } else if message == WM_MBUTTONUP {
        // Pressed and released on the same tab. A pinned one, with no close button, stays.
        if MIDDLE_PRESSED.replace(0) == pair_keys[0]
            && unsafe { IsWindowVisible(pair[1]) }.as_bool()
            && let Ok(window) = unsafe { GetParent(button) }
        {
            let (id, from) = (WPARAM(CLOSE_THIS_TAB as usize), LPARAM(pair_keys[1]));
            let _ = unsafe { PostMessageW(Some(window), WM_COMMAND, id, from) };
        }
    } else if message == WM_MOUSEMOVE {
        hover(pair_keys);
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: button,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    } else if message == WM_MOUSELEAVE {
        let mut at = POINT::default();
        let under = unsafe { GetCursorPos(&mut at).map(|()| WindowFromPoint(at)) };
        let stayed = under.is_ok_and(|w| pair.contains(&w));
        if !stayed && PAINT.with_borrow(|p| p.hover == pair_keys) {
            hover([0; 2]);
        }
    }
    unsafe { DefSubclassProc(button, message, wparam, lparam) }
}

/// The shortcut named in a button's tooltip.
fn key_hint(id: u16) -> &'static str {
    match id {
        BACK => "Alt+Left",
        FORWARD => "Alt+Right",
        RELOAD => "Ctrl+R",
        NEW_TAB => "Ctrl+T",
        SHIELD => "Ctrl+Shift+A",
        DOWNLOADS => "Ctrl+J",
        ZOOM_RESET => "Ctrl+0",
        _ => "",
    }
}

/// Our own menu for the text boxes, in place of the Windows one.
unsafe extern "system" fn edit_proc(
    edit: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_KILLFOCUS
        && let Ok(window) = unsafe { GetParent(edit) }
    {
        suggest::close();
        let _ = unsafe { PostMessageW(Some(window), INPUT_LEFT, WPARAM(0), LPARAM(0)) };
    }
    // As in other browsers: the click that enters a box selects everything, unless
    // it was dragged to pick out a part.
    if message == WM_LBUTTONDOWN && unsafe { GetFocus() } != edit {
        SELECT_ON_RELEASE.set(true);
    } else if message == WM_LBUTTONUP && SELECT_ON_RELEASE.replace(false) {
        let (mut start, mut end) = (0u32, 0u32);
        unsafe {
            let result = DefSubclassProc(edit, message, wparam, lparam);
            let range = (WPARAM(&mut start as *mut u32 as usize), LPARAM(&mut end as *mut u32 as isize));
            SendMessageW(edit, EM_GETSEL, Some(range.0), Some(range.1));
            if start == end {
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            return result;
        }
    }
    if message != WM_CONTEXTMENU {
        return unsafe { DefSubclassProc(edit, message, wparam, lparam) };
    }
    let (mut start, mut end) = (0u32, 0u32);
    let (mut at, can_undo) = unsafe {
        let _ = SetFocus(Some(edit));
        let range = (WPARAM(&mut start as *mut u32 as usize), LPARAM(&mut end as *mut u32 as isize));
        SendMessageW(edit, EM_GETSEL, Some(range.0), Some(range.1));
        let at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
        (at, SendMessageW(edit, EM_CANUNDO, None, None).0 != 0)
    };
    // The keyboard's menu key sends no position.
    if lparam.0 == -1 {
        at = below(edit);
        at.x = at.x.saturating_sub(200);
    }
    use menu::item;
    let mut entries = Vec::new();
    if can_undo {
        entries.push(item(EDIT_UNDO, glyph::UNDO, "Undo", "Ctrl+Z"));
        entries.push(menu::Entry::Line);
    }
    if start != end {
        entries.push(item(EDIT_CUT, glyph::CUT, "Cut", "Ctrl+X"));
        entries.push(item(EDIT_COPY, glyph::COPY, "Copy", "Ctrl+C"));
    }
    entries.push(item(EDIT_PASTE, glyph::PASTE, "Paste", "Ctrl+V"));
    if start != end {
        entries.push(item(EDIT_DELETE, glyph::DELETE, "Delete", "Del"));
    }
    entries.push(menu::Entry::Line);
    entries.push(item(EDIT_ALL, glyph::SELECT_ALL, "Select all", "Ctrl+A"));
    if let Ok(window) = unsafe { GetParent(edit) } {
        menu::show(window, at, false, edit, &entries);
    }
    LRESULT(0)
}

/// Also reports Ctrl+scroll, which WebView2 handles itself.
pub fn zoom_changed(tab: u64, zoom: f64) {
    with(|app| {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
            t.zoom = zoom;
            app.layout();
            app.refresh();
        }
    });
}

pub fn download_started(operation: ICoreWebView2DownloadOperation, url: String, path: String) {
    with(|app| app.add_download(operation, url, path));
}

pub fn close_requested(tab: u64) {
    with(|app| {
        if let Some(index) = app.tabs.iter().position(|t| t.id == tab) {
            app.close_tab(index);
        }
    });
}

impl App {
    fn scale(&self, value: i32) -> i32 {
        value * unsafe { GetDpiForWindow(self.window) } as i32 / 96
    }

    fn child(&self, class: PCWSTR, text: PCWSTR, style: u32, id: u16) -> Result<HWND> {
        create_child(self.window, self.instance, class, text, style, id)
    }

    /// An empty `url` opens the new tab page, which costs no WebView2 until it is used.
    fn new_tab(&mut self, url: String, popup: Option<Popup>) {
        if let Some(index) = self.add_tab(url, popup) {
            let blank = self.tabs[index].is_blank();
            self.activate(index);
            if blank {
                self.focus_address();
            }
        }
    }

    /// Puts a tab at the end of the strip without showing it.
    fn add_tab(&mut self, url: String, popup: Option<Popup>) -> Option<usize> {
        let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        let buttons = (
            self.child(w!("BUTTON"), w!("New tab"), style, SELECT_TAB),
            self.child(w!("BUTTON"), w!("Close tab"), style, CLOSE_THIS_TAB),
        );
        let (button, close) = match buttons {
            (Ok(button), Ok(close)) => (button, close),
            _ => {
                if let Some(popup) = popup {
                    popup.finish(None);
                }
                return None;
            }
        };
        for (this, other) in [(button, close), (close, button)] {
            // The subclass id carries the partner, the reference data the title button.
            let _ = unsafe { SetWindowSubclass(this, Some(tab_proc), other.0 as usize, button.0 as usize) };
        }
        tips::add(button);
        tips::add(close);
        self.next_id += 1;
        let tab =
            Tab { id: self.next_id, title: "New tab".into(), popup, button, close, ..Default::default() };
        tab.page.borrow_mut().url = url;
        self.tabs.push(tab);
        Some(self.tabs.len() - 1)
    }

    /// Opens the tabs kept from last time, then `start` if an address was given.
    fn open_first_tabs(&mut self, saved: Vec<Saved>, start: Option<String>) {
        let mut front = 0;
        for tab in saved {
            let title = if tab.title.is_empty() { tab.url.clone() } else { tab.title };
            if let Some(index) = self.add_tab(tab.url, None) {
                (self.tabs[index].title, self.tabs[index].pinned) = (title, tab.pinned);
                if tab.active {
                    front = index;
                }
            }
        }
        match start {
            Some(url) => self.new_tab(url, None),
            None if self.tabs.is_empty() => self.new_tab(String::new(), None),
            None => self.activate(front),
        }
    }

    /// Keeps the session file matching the tabs.
    fn save_session(&mut self) {
        let Some(session) = &mut self.session else { return };
        if !self.settings.restore {
            session.write(String::new());
            return;
        }
        // The last tab has just been closed: keep it, as the window goes with it.
        if self.tabs.is_empty() {
            return;
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| Saved {
                url: tab.page.borrow().url.clone(),
                title: tab.title.clone(),
                pinned: tab.pinned,
                active: i == self.active,
            })
            .collect();
        session.write(browser_core::session::serialize(&tabs));
    }

    fn end_session(&mut self) {
        self.save_session();
        if let Some(session) = self.session.take() {
            session.end();
        }
    }

    /// Closes a tab the user asked to close, and remembers it.
    fn discard_tab(&mut self, index: usize) {
        let url = self.tabs[index].page.borrow().url.clone();
        if browser_core::session::keeps(&url) {
            if self.closed.len() == CLOSED_KEPT {
                self.closed.remove(0);
            }
            self.closed.push(url);
        }
        self.close_tab(index);
    }

    fn close_tab(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        if let Some(popup) = tab.popup {
            popup.finish(None);
        }
        if let Some(controller) = tab.controller {
            let _ = unsafe { controller.Close() };
        }
        for button in [tab.button, tab.close] {
            tips::remove(button);
            theme::set_icon(button, None);
            PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
            let _ = unsafe { DestroyWindow(button) };
        }
        if self.tabs.is_empty() {
            let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        // A login popup, for one, returns to the page that opened it.
        let opener = tab.opener.filter(|_| index == self.active);
        let back = opener.and_then(|id| self.tabs.iter().position(|t| t.id == id));
        let next = if self.active > index { self.active - 1 } else { self.active };
        self.activate(back.unwrap_or(next.min(self.tabs.len() - 1)));
    }

    fn activate(&mut self, index: usize) {
        self.close_download_popups();
        suggest::close();
        self.active = index;
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(controller) = &tab.controller {
                let _ = unsafe { controller.SetIsVisible(i == index) };
            }
        }
        self.shown_address.clear();
        let _ = unsafe { SetWindowTextW(self.address, w!("")) };
        let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        self.sync_settings();
        self.layout();
        self.ensure_view();
        self.refresh();
        self.focus_page();
    }

    /// Creates the active tab's WebView2 once it has something to show.
    fn ensure_view(&mut self) {
        let Some(environment) = &self.environment else { return };
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let wanted = !tab.page.borrow().url.is_empty() || tab.popup.is_some();
        if wanted && !tab.creating && tab.controller.is_none() {
            tab.creating = true;
            if let Err(error) = web::create_controller(environment, self.window, tab.id, self.private) {
                tab.creating = false;
                webview_failed(Some(error));
            }
        }
    }

    fn navigate(&mut self, url: String) {
        suggest::close();
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        tab.settings = false;
        match &tab.view {
            Some(view) => {
                let _ = unsafe { view.Navigate(&HSTRING::from(url)) };
            }
            None => {
                tab.page.borrow_mut().url = url;
                self.ensure_view();
                // Hides the new tab page.
                self.layout();
                self.refresh();
            }
        }
        self.focus_page();
    }

    fn focus_page(&self) {
        if let Some(controller) = self.tabs.get(self.active).and_then(|t| t.controller.as_ref()) {
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// Puts the page address back and empties the new tab search box.
    fn cancel_input(&mut self) {
        // Differs from every address, so `refresh` writes it again.
        self.shown_address = "\0".into();
        self.refresh();
        if !self.on_page(HISTORY_SECTION) {
            let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        }
    }

    fn focus_address(&self) {
        unsafe {
            let _ = SetFocus(Some(self.address));
            SendMessageW(self.address, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }

    fn window_text(&self, control: HWND) -> String {
        let mut buffer = [0u16; 4096];
        let length = unsafe { GetWindowTextW(control, &mut buffer) } as usize;
        String::from_utf16_lossy(&buffer[..length])
    }

    /// Offers visited pages under the address bar while it is typed in.
    fn suggest_address(&self) {
        // Only for typing: not when a page or the arrow keys set the text.
        let typed_by_hand = unsafe { SendMessageW(self.address, EM_GETMODIFY, None, None) }.0 != 0;
        if !typed_by_hand || unsafe { GetFocus() } != self.address {
            return;
        }
        let typed = self.window_text(self.address);
        let found = suggest(&self.history, &self.shortcuts, &typed, SUGGESTIONS);
        let mut pill = PAINT.with_borrow(|p| p.scene.pill);
        let (mut from, mut to) =
            (POINT { x: pill.left, y: pill.top }, POINT { x: pill.right, y: pill.bottom });
        unsafe {
            let _ = ClientToScreen(self.window, &mut from);
            let _ = ClientToScreen(self.window, &mut to);
        }
        pill = RECT { left: from.x, top: from.y, right: to.x, bottom: to.y };
        suggest::show(self.window, pill, &typed, found);
    }

    fn submit(&mut self, from: HWND) {
        suggest::close();
        let input = self.window_text(from);
        if let Some(section) = pages::section_of(input.trim()) {
            self.open_settings(section);
        } else if from == self.search && self.on_page(HISTORY_SECTION) {
            // The box only filters the list here.
        } else if let Some(url) = omnibox::resolve(&input, self.settings.search.template()) {
            self.navigate(url);
        }
    }

    /// Places every control. Recomputed as a whole: it is a handful of windows.
    fn layout(&self) {
        let mut area = RECT::default();
        if unsafe { GetClientRect(self.window, &mut area) }.is_err() {
            return;
        }
        let (width, height) = (area.right, area.bottom);
        let px = |v| self.scale(v);
        let (strip, bar) = (px(STRIP), px(BAR));
        let place = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
            let _ = unsafe { MoveWindow(control, x, y, w.max(0), h.max(0), true) };
        };

        let caption = px(CAPTION_WIDTH);
        for (i, button) in self.captions.iter().enumerate() {
            place(*button, width - caption * (3 - i as i32), 0, caption, px(32));
        }
        // Tabs shrink to fit, leaving room for "+" and a strip to drag the window by.
        let pinned = self.tabs.iter().filter(|t| t.pinned).count() as i32;
        let count = (self.tabs.len() as i32 - pinned).max(1);
        let pinned_width = px(44);
        let space = width - caption * 3 - px(8 + 36 + 60) - pinned * pinned_width;
        let tab_width = (space / count).min(px(TAB_WIDTH)).max(px(CLOSE_WIDTH + 8));
        let close = px(CLOSE_WIDTH);
        let top = px(6);
        let tall = strip - top - px(5);
        let mut x = px(8);
        for tab in &self.tabs {
            let _ = unsafe { ShowWindow(tab.close, if tab.pinned { SW_HIDE } else { SW_SHOW }) };
            if tab.pinned {
                place(tab.button, x, top, pinned_width, tall);
                x += pinned_width;
            } else {
                place(tab.button, x, top, tab_width - close, tall);
                place(tab.close, x + tab_width - close, top, close, tall);
                x += tab_width;
            }
        }
        place(self.new_tab, x + px(4), top + (tall - px(28)) / 2, px(28), px(28));

        let y = strip + px(7);
        let size = px(32);
        let mut x = px(8);
        for button in &self.tools {
            place(*button, x, y, size, size);
            x += size + px(2);
        }
        let menu_left = width - px(8) - size;
        place(self.menu, menu_left, y, size, size);
        place(self.downloads, menu_left - px(2) - size, y, size, size);
        // The ad blocker button sits just after the address bar, which is centred and
        // capped so that it does not stretch across a wide window.
        let shield = px(36);
        let badge = if self.private { px(72) } else { 0 };
        let (from, to) = (x + px(6), menu_left - size - px(10) - shield - badge);
        let wide = (to - from).clamp(0, px(640));
        let left = ((width - wide) / 2).min(to - wide).max(from);
        let pill = RECT { left, top: strip + px(6), right: left + wide, bottom: strip + px(40) };

        let blank = self.tabs.get(self.active).is_some_and(Tab::is_blank);
        let secure = self.security().1;
        let start = pill.left + if secure.is_empty() { px(38) } else { px(118) };
        let zoomed = (self.zoom() - 1.0).abs() > 0.001;
        let chip = if zoomed { px(56) } else { 0 };
        place(self.address, start, pill.top + px(7), pill.right - chip - start - px(16), px(20));
        place(self.zoom_chip, pill.right - chip - px(10), pill.top + px(5), chip, px(24));
        let _ = unsafe { ShowWindow(self.zoom_chip, if zoomed { SW_SHOW } else { SW_HIDE }) };
        place(self.shield, pill.right + px(4), pill.top + px(1), px(32), px(32));

        let top = strip + bar;
        let search_width = (width - px(80)).min(px(584)).max(px(200));
        let middle = top + (height - top) / 2;
        let search_pill = RECT {
            left: (width - search_width) / 2,
            top: middle - px(40),
            right: (width + search_width) / 2,
            bottom: middle + px(6),
        };
        let settings = self.tabs.get(self.active).is_some_and(|t| t.settings);
        let nav = if width >= px(760) { px(220) } else { px(150) };
        let card = (width - nav - px(64)).min(px(680)).max(px(200));
        let left = (nav + px(32)).max((width - card) / 2);
        let filter = self.on_page(HISTORY_SECTION);
        let filter_pill = RECT {
            left: left + card - px(300).min(card / 2 + px(40)),
            top: top + px(14),
            right: left + card,
            bottom: top + px(50),
        };
        let search_pill = if filter { filter_pill } else { search_pill };
        let hint = if filter { w!("Search history") } else { w!("Search the web") };
        unsafe {
            let hint = LPARAM(hint.as_ptr() as isize);
            SendMessageW(self.search, EM_SETCUEBANNER, Some(WPARAM(1)), Some(hint));
        }
        if filter {
            let w = filter_pill.right - filter_pill.left;
            place(self.search, filter_pill.left + px(40), filter_pill.top + px(8), w - px(52), px(20));
        } else {
            let (x, y) = (search_pill.left + px(48), search_pill.top + px(13));
            place(self.search, x, y, search_width - px(66), px(20));
        }
        let _ = unsafe { ShowWindow(self.search, if blank || filter { SW_SHOW } else { SW_HIDE }) };

        let (tile_width, tile_height) = (px(112), px(100));
        let columns = ((width - px(40)) / tile_width).clamp(1, 4) as usize;
        for (i, tile) in self.tiles.iter().enumerate() {
            let in_row = (self.tiles.len() - i / columns * columns).min(columns) as i32;
            let x = (width - in_row * tile_width) / 2 + (i % columns) as i32 * tile_width;
            let y = search_pill.bottom + px(64) + (i / columns) as i32 * tile_height;
            place(*tile, x + px(4), y, tile_width - px(8), tile_height - px(4));
            let _ = unsafe { ShowWindow(*tile, if blank { SW_SHOW } else { SW_HIDE }) };
        }

        let row = self.row_height();
        let (mut nav_y, mut row_y) = (top + px(64), top + px(64));
        for (control, id) in &self.page_controls {
            if (SECTION..SECTION + SECTIONS.len() as u16).contains(id) {
                place(*control, px(16), nav_y, nav - px(16), px(36));
                nav_y += px(40);
            } else {
                place(*control, left, row_y, card, row);
                row_y += row;
            }
            let _ = unsafe { ShowWindow(*control, if settings { SW_SHOW } else { SW_HIDE }) };
        }

        PAINT.with_borrow_mut(|p| {
            p.scene.section = if settings { SECTIONS[self.section] } else { "" };
            p.scene.sidebar_title =
                RECT { left: px(34), top: top + px(20), right: nav, bottom: top + px(52) };
            p.scene.section_title =
                RECT { left: left + px(2), top: top + px(20), right: left + card, bottom: top + px(52) };
            p.scene.strip_height = strip;
            p.scene.bar_height = bar;
            p.scene.pill = pill;
            p.scene.private = if badge == 0 {
                RECT::default()
            } else {
                let right = menu_left - size - px(8);
                RECT { left: right - badge, top: pill.top + px(5), right, bottom: pill.bottom - px(5) }
            };
            p.scene.new_tab = blank;
            p.scene.filter = filter;
            p.scene.search_pill = search_pill;
            p.scene.address = self.address.0 as isize;
            p.scene.search = self.search.0 as isize;
            p.scene.title = RECT {
                left: 0,
                top: search_pill.top - px(110),
                right: width,
                bottom: search_pill.top - px(28),
            };
        });
        if let Some(controller) = self.tabs.get(self.active).and_then(|t| t.controller.as_ref()) {
            let bounds = RECT { left: 0, top, right: width, bottom: height };
            let _ = unsafe { controller.SetBounds(bounds) };
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        let flags = RDW_INVALIDATE | RDW_ALLCHILDREN;
        let _ = unsafe { RedrawWindow(Some(self.window), None, None, flags) };
    }

    /// Glyph and label describing the connection of the active page.
    fn security(&self) -> (&'static str, &'static str) {
        let page = self.tabs.get(self.active).filter(|t| !t.settings);
        let url = page.map(|t| t.page.borrow().url.clone()).unwrap_or_default();
        if url.starts_with("https://") {
            (glyph::LOCK, "")
        } else if url.starts_with("http://") {
            (glyph::WARNING, "Not secure")
        } else {
            (glyph::SEARCH, "")
        }
    }

    /// Updates a button's picture and accessible name. Repaints only on change.
    fn look(&self, control: HWND, role: Role, shown: &str, name: &str) {
        let key = control.0 as isize;
        let same =
            PAINT.with_borrow(|p| p.looks.get(&key).is_some_and(|l| l.role == role && l.text == shown));
        if same {
            return;
        }
        PAINT.with_borrow_mut(|p| p.looks.insert(key, Look { role, text: shown.to_string() }));
        unsafe {
            let _ = SetWindowTextW(control, &HSTRING::from(name));
            let _ = InvalidateRect(Some(control), None, false);
        }
    }

    fn refresh(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let url =
            if tab.settings { pages::url(self.section).to_string() } else { tab.page.borrow().url.clone() };
        // Only on change, so typing in the address bar is not overwritten.
        if url != self.shown_address {
            // What was being typed is about to be replaced.
            suggest::close();
            let shown = if url == "about:blank" { "" } else { &url };
            let _ = unsafe { SetWindowTextW(self.address, &HSTRING::from(shown)) };
            self.shown_address = url.clone();
            // The label in front of the address may have changed width.
            self.layout();
        }
        let Some(tab) = self.tabs.get(self.active) else { return };
        let (back, forward) = tab.view.as_ref().map_or((false, false), web::can_go);
        unsafe {
            for (button, enabled) in [(self.tools[0], back), (self.tools[1], forward)] {
                if IsWindowEnabled(button).as_bool() != enabled {
                    let _ = EnableWindow(button, enabled);
                }
            }
            let _ = SetWindowTextW(
                self.window,
                &HSTRING::from(format!(
                    "{} - Habrow{}",
                    tab.title,
                    if self.private { " (Private)" } else { "" }
                )),
            );
        }
        for (button, (id, _, picture)) in self.tools.iter().zip(TOOLS) {
            let (picture, name) = match id {
                RELOAD if tab.loading => (glyph::STOP, "Stop"),
                RELOAD => (picture, "Reload"),
                BACK => (picture, "Back"),
                _ => (picture, "Forward"),
            };
            self.look(*button, Role::Tool, picture, name);
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            // No line next to the active tab, whose shape already separates it.
            let divider = !active && i + 1 != self.active;
            let role = Role::Tab {
                active,
                pinned: tab.pinned,
                sound: Self::sound(tab),
                settings: tab.settings,
                divider,
            };
            self.look(tab.button, role, &tab.title, &tab.title);
            self.look(tab.close, Role::TabClose { active, divider }, glyph::CLOSE, "Close tab");
        }
        let percent = format!("{:.0}%", self.zoom() * 100.0);
        self.look(self.zoom_chip, Role::Chip, &percent, &format!("Zoom {percent}. Reset"));
        let zoomed = unsafe { IsZoomed(self.window) }.as_bool();
        let maximize = if zoomed { (glyph::RESTORE, "Restore") } else { (glyph::MAXIMIZE, "Maximize") };
        self.look(self.new_tab, Role::Strip, glyph::ADD, "New tab");
        self.refresh_download_button();
        self.look(self.menu, Role::Menu, "", "Settings and more");
        self.look(self.captions[0], Role::Caption, glyph::MINIMIZE, "Minimize");
        self.look(self.captions[1], Role::Caption, maximize.0, maximize.1);
        self.look(self.captions[2], Role::CaptionClose, glyph::CLOSE, "Close");
        self.refresh_status();
    }

    /// The parts that change while a page runs: counter and loading line.
    fn refresh_status(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let page = tab.page.borrow();
        let (count, name) = BLOCKER.with_borrow(|b| match b {
            _ if !self.settings.adblock => ("Off".to_string(), "Adblock is turned off".to_string()),
            None => ("...".to_string(), "Adblock loading".to_string()),
            Some(b) if b.site_allowed(&page.url) => {
                ("Off".to_string(), "Adblock off for this site. Turn on".to_string())
            }
            Some(_) => (
                page.blocked.to_string(),
                format!("Adblock on, {} blocked on this page. Turn off for this site", page.blocked),
            ),
        });
        let total = BLOCKER.with_borrow(|b| b.as_ref().map(|b| b.stats.blocked));
        drop(page);
        let loading = tab.loading;
        let security = self.security();
        let subtitle = match total {
            _ if self.private => "History and site data are not kept. Downloaded files stay.".to_string(),
            _ if !self.settings.adblock => "The ad blocker is turned off".to_string(),
            None => "Preparing the ad blocker...".to_string(),
            Some(total) => format!("{total} ads and trackers blocked in this session"),
        };
        self.look(self.shield, Role::Shield, &count, &name);
        let changed = PAINT.with_borrow_mut(|p| {
            let next = Scene { loading, security, subtitle, ..p.scene.clone() };
            let changed = next != p.scene;
            p.scene = next;
            changed
        });
        if changed {
            let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
        }
    }

    fn toggle_site(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let url = tab.page.borrow().url.clone();
        let Some(host) = url
            .split_once("://")
            .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
            .map(|authority| authority.split(':').next().unwrap_or(authority).to_string())
            .filter(|host| !host.is_empty())
        else {
            return;
        };
        let changed = BLOCKER.with_borrow_mut(|b| {
            let Some(b) = b else { return false };
            if b.site_allowed(&url) {
                // The entry may be a parent domain of this host.
                let mut name = Some(host.as_str());
                while let Some(n) = name {
                    b.disallow_site(n);
                    name = n.split_once('.').map(|(_, parent)| parent);
                }
            } else {
                b.allow_site(&host);
            }
            true
        });
        if changed {
            self.update_scriptlets();
            self.save_allowlist(&host);
            self.command(RELOAD, HWND::default());
        }
    }

    /// One host per line. Small and written only on a click.
    fn save_allowlist(&self, host: &str) {
        // In a private window the exception lasts as long as the window.
        if self.private {
            return;
        }
        let allowed =
            BLOCKER.with_borrow(|b| b.as_ref().is_some_and(|b| b.site_allowed(&format!("https://{host}/"))));
        let mut hosts = read_allowlist(&self.data_dir);
        hosts.retain(|h| h != host && (allowed || !host.ends_with(&format!(".{h}"))));
        if allowed {
            hosts.push(host.to_string());
        }
        if let Err(error) = std::fs::write(self.data_dir.join("allow.txt"), hosts.join("\n")) {
            error_box(&format!("Could not save the site setting: {error}"));
        }
    }

    fn command(&mut self, command: u16, control: HWND) {
        match command {
            SELECT_TAB => {
                if let Some(index) = self.tabs.iter().position(|t| t.button == control) {
                    self.activate(index);
                }
            }
            CLOSE_THIS_TAB => {
                if let Some(index) = self.tabs.iter().position(|t| t.close == control) {
                    self.discard_tab(index);
                }
            }
            NEW_TAB => self.new_tab(String::new(), None),
            CLOSE_TAB => self.discard_tab(self.active),
            REOPEN_TAB => {
                if let Some(url) = self.closed.pop() {
                    self.new_tab(url, None);
                }
            }
            DOWNLOADS | SHOW_DOWNLOADS => self.open_settings(DOWNLOADS_SECTION),
            HISTORY => self.open_settings(HISTORY_SECTION),
            CLEAR_HISTORY => {
                self.history_pending.clear();
                self.edit_history(|history| history.visits.clear());
            }
            HISTORY_ROW => {
                if let Some(visit) = self.row_key(control).and_then(|i| self.history.visits.get(i)) {
                    self.navigate(visit.url.clone());
                }
            }
            DELETE_VISIT => {
                if let Some(visit) = self.row_key(control).and_then(|i| self.history.visits.get(i)) {
                    let (time, url) = (visit.time, visit.url.clone());
                    self.edit_history(|h| h.visits.retain(|v| v.time != time || v.url != url));
                }
            }
            FILE_OPEN..=FILE_FORGET => self.download_action(command, self.picked_file),
            TAB_RELOAD | TAB_DUPLICATE | TAB_PIN | TAB_MUTE | TAB_CLOSE_OTHERS | TAB_CLOSE => {
                // From the keyboard there is no target: use the active tab.
                let index = self.tab_index(control).unwrap_or(self.active);
                match command {
                    TAB_DUPLICATE => self.duplicate(index),
                    TAB_PIN => self.toggle_pin(index),
                    TAB_MUTE => self.toggle_mute(index),
                    TAB_CLOSE_OTHERS => self.close_others(index),
                    TAB_CLOSE => self.discard_tab(index),
                    _ => {
                        if let Some(view) = &self.tabs[index].view {
                            let _ = unsafe { view.Reload() };
                        }
                    }
                }
            }
            ZOOM_IN => self.set_zoom(Some(true)),
            ZOOM_OUT => self.set_zoom(Some(false)),
            ZOOM_RESET => self.set_zoom(None),
            id if (DNS_WITH..DNS_WITH + Dns::ALL.len() as u16).contains(&id) => {
                self.settings.dns = Dns::ALL[(id - DNS_WITH) as usize];
                self.save_settings();
                self.sync_settings();
            }
            OPEN_FOLDER => open_downloads_folder(),
            SETTINGS => self.open_settings(self.section),
            SHOW_KEYS => self.open_settings(SHORTCUTS_SECTION),
            id if (SECTION..SECTION + SECTIONS.len() as u16).contains(&id) => {
                self.open_settings((id - SECTION) as usize);
            }
            TOGGLE_RESTORE => {
                self.settings.restore = !self.settings.restore;
                self.save_settings();
                self.save_session();
                self.sync_settings();
            }
            TOGGLE_SUSPEND => {
                self.settings.suspend = !self.settings.suspend;
                self.save_settings();
                self.sync_settings();
            }
            ADD_SHORTCUT => self.add_shortcut(),
            OPEN_SHORTCUT => {
                if let Some(index) = self.tiles.iter().position(|t| *t == control) {
                    self.navigate(self.shortcuts[index].url.clone());
                }
            }
            REMOVE_SHORTCUT => {
                if let Some(index) = self.tiles.iter().position(|t| *t == control) {
                    self.shortcuts.remove(index);
                    self.save_shortcuts();
                }
            }
            TOGGLE_ADBLOCK => {
                self.settings.adblock = !self.settings.adblock;
                self.save_settings();
                self.update_scriptlets();
                self.sync_settings();
                self.refresh();
            }
            id if (SEARCH_WITH..SEARCH_WITH + 3).contains(&id) => {
                self.settings.search = Search::ALL[(id - SEARCH_WITH) as usize];
                self.save_settings();
                self.sync_settings();
            }
            id if (THEME..THEME + 3).contains(&id) => {
                self.settings.theme = Theme::ALL[(id - THEME) as usize];
                self.save_settings();
                self.sync_settings();
                // Applied outside this borrow, see `window_proc`.
                let _ = unsafe { PostMessageW(Some(self.window), APPLY_THEME, WPARAM(0), LPARAM(0)) };
            }
            FOCUS_ADDRESS => self.focus_address(),
            TAB_LEFT | TAB_RIGHT => self.step_tab(command == TAB_RIGHT),
            NEXT_TAB => self.activate((self.active + 1) % self.tabs.len()),
            PREVIOUS_TAB => self.activate((self.active + self.tabs.len() - 1) % self.tabs.len()),
            SHIELD => self.toggle_site(),
            _ => {
                let Some(tab) = self.tabs.get(self.active) else { return };
                let Some(view) = &tab.view else { return };
                let _ = unsafe {
                    match command {
                        BACK => view.GoBack(),
                        FORWARD => view.GoForward(),
                        RELOAD if tab.loading => view.Stop(),
                        RELOAD => view.Reload(),
                        _ => Ok(()),
                    }
                };
                // A clicked toolbar button must not keep the keyboard.
                self.focus_page();
            }
        }
    }

    /// History and downloads are changed with `store::update` instead, so that
    /// windows add to them rather than overwrite each other.
    fn save(&self, file: &str, text: String) {
        if let Err(error) = store::write(&self.data_dir.join(file), &text) {
            error_box(&format!("Could not save {file}: {error}"));
        }
    }

    /// Takes in what other windows have saved since this one last looked.
    fn reload_shared(&mut self) {
        let read = |file: &str| store::read(&self.data_dir.join(file));
        let (settings, shortcuts) = (read("settings.txt"), read("shortcuts.txt"));
        if let Some(saved) = settings.map(|t| Settings::parse(&t))
            && saved != self.settings
        {
            self.settings = saved;
            ADBLOCK_ON.set(saved.adblock);
            self.update_scriptlets();
            self.sync_settings();
            self.refresh();
            let _ = unsafe { PostMessageW(Some(self.window), APPLY_THEME, WPARAM(0), LPARAM(0)) };
        }
        if let Some(saved) = shortcuts.map(|t| settings::parse_shortcuts(&t))
            && saved != self.shortcuts
        {
            self.shortcuts = saved;
            self.build_tiles();
        }
        self.edit_history(|_| ());
    }

    fn theme(&self) -> Theme {
        if self.private { Theme::Dark } else { self.settings.theme }
    }

    fn save_settings(&self) {
        ADBLOCK_ON.set(self.settings.adblock);
        self.save("settings.txt", self.settings.serialize());
    }

    /// Pauses tabs that have been out of sight for a while. WebView2 resumes
    /// them as soon as they are shown again.
    fn suspend_idle(&mut self) {
        let minimized = unsafe { IsIconic(self.window) }.as_bool();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active && !minimized {
                tab.hidden_since = None;
                tab.suspended = false;
                continue;
            }
            let since = *tab.hidden_since.get_or_insert_with(Instant::now);
            if !self.settings.suspend || tab.suspended || tab.loading || since.elapsed() < self.suspend_after
            {
                continue;
            }
            if let Some(view) = &tab.view {
                tab.suspended = web::try_suspend(view);
            }
        }
    }

    fn save_shortcuts(&mut self) {
        self.save("shortcuts.txt", settings::serialize_shortcuts(&self.shortcuts));
        self.build_tiles();
    }

    fn add_shortcut(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let url = tab.page.borrow().url.clone();
        if settings::add_shortcut(&mut self.shortcuts, &url, &tab.title) {
            self.save_shortcuts();
        }
    }

    fn build_tiles(&mut self) {
        for tile in self.tiles.drain(..) {
            tips::remove(tile);
            PAINT.with_borrow_mut(|p| p.looks.remove(&(tile.0 as isize)));
            let _ = unsafe { DestroyWindow(tile) };
        }
        let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        for shortcut in &self.shortcuts {
            let Ok(tile) = self.child(w!("BUTTON"), w!(""), style, OPEN_SHORTCUT) else { continue };
            let label = if shortcut.title.is_empty() { &shortcut.url } else { &shortcut.title };
            self.look(tile, Role::Tile, label, label);
            tips::add(tile);
            self.tiles.push(tile);
        }
        self.layout();
    }

    fn engine_ready(&mut self) {
        while let Ok(mut blocker) = self.engines.try_recv() {
            for host in read_allowlist(&self.data_dir) {
                blocker.allow_site(&host);
            }
            BLOCKER.with_borrow_mut(|current| {
                if let Some(old) = current {
                    blocker.stats = old.stats;
                }
                *current = Some(blocker);
            });
        }
        self.update_scriptlets();
        self.refresh_status();
    }

    /// Follows the rules and settings. Open pages get it when they next load.
    fn update_scriptlets(&mut self) {
        self.scriptlets = if self.settings.adblock {
            BLOCKER.with_borrow(|b| b.as_ref().map(Blocker::document_script).unwrap_or_default())
        } else {
            String::new()
        };
        for tab in &self.tabs {
            if let Some(view) = &tab.view {
                web::set_document_script(view, &tab.page, &self.scriptlets, || ());
            }
        }
    }
}

fn read_allowlist(data_dir: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(data_dir.join("allow.txt")).unwrap_or_default();
    text.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
}

fn create_child(
    parent: HWND,
    instance: HINSTANCE,
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    id: u16,
) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            text,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as usize as *mut _)),
            Some(instance),
            None,
        )
    }
}

/// Height of the invisible resize border.
fn frame_height(window: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(window);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // Removes the title bar, so tabs can live there, but keeps the resize borders.
        WM_NCCALCSIZE if wparam.0 != 0 => {
            // SAFETY: with a nonzero wparam, lparam points to NCCALCSIZE_PARAMS.
            let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
            let top = params.rgrc[0].top;
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            let zoomed = unsafe { IsZoomed(window) }.as_bool();
            // A maximized window hangs over the screen edge by the border size.
            params.rgrc[0].top = top + if zoomed { frame_height(window) } else { 0 };
            return result;
        }
        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN => {
            click_outside(window);
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        WM_NCHITTEST => {
            let hit = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            if hit.0 != HTCLIENT as isize {
                return hit;
            }
            let mut point = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
            let _ = unsafe { ScreenToClient(window, &mut point) };
            let strip = PAINT.with_borrow(|p| p.scene.strip_height);
            if !unsafe { IsZoomed(window) }.as_bool() && point.y < frame_height(window) {
                return LRESULT(HTTOP as isize);
            }
            if point.y < strip {
                return LRESULT(HTCAPTION as isize);
            }
            return hit;
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(window, &mut paint);
            let mut client = RECT::default();
            if GetClientRect(window, &mut client).is_ok() {
                theme::paint_window(client, dc);
            }
            let _ = EndPaint(window, &paint);
        },
        WM_CTLCOLOREDIT => {
            return LRESULT(theme::edit_colors(HDC(wparam.0 as *mut _)).0 as isize);
        }
        WM_TIMER if wparam.0 == RELAYOUT_TIMER => {
            let _ = unsafe { KillTimer(Some(window), RELAYOUT_TIMER) };
            unsafe { SendMessageW(window, WM_SIZE, None, None) };
        }
        WM_SIZE => {
            menu::close();
            suggest::close();
            let done = with(|app| {
                app.close_download_popups();
                let minimized = unsafe { IsIconic(window) }.as_bool();
                if let Some(c) = app.tabs.get(app.active).and_then(|t| t.controller.as_ref()) {
                    let _ = unsafe { c.SetIsVisible(!minimized) };
                }
                if !minimized {
                    app.sync_settings();
                    app.layout();
                    app.refresh();
                }
            });
            // The state was busy: try again after the current call returns.
            if done.is_none() {
                // A timer, not a posted message: that would spin while a dialog is open.
                unsafe { SetTimer(Some(window), RELAYOUT_TIMER, 30, None) };
            }
        }
        WM_GETMINMAXINFO => {
            // SAFETY: lparam points to a MINMAXINFO for this message.
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let dpi = unsafe { GetDpiForWindow(window) } as i32;
            info.ptMinTrackSize = POINT { x: 480 * dpi / 96, y: 320 * dpi / 96 };
        }
        // Right click or Shift+F10.
        WM_CONTEXTMENU => context_menu(window, HWND(wparam.0 as *mut _), lparam),
        WM_MOUSEWHEEL => {
            let notches = i32::from((wparam.0 >> 16) as i16) / WHEEL_DELTA as i32;
            if key_down(VK_CONTROL) {
                with(|app| app.set_zoom(Some(notches > 0)));
            } else {
                with(|app| app.scroll_page(-3 * notches));
            }
        }
        WM_MOVE => {
            menu::close();
            suggest::close();
            with(|app| {
                app.close_download_popups();
                for controller in app.tabs.iter().filter_map(|t| t.controller.as_ref()) {
                    let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
                }
            });
        }
        WM_SETFOCUS => {
            with(|app| app.focus_page());
        }
        WM_COMMAND => {
            // Controls report other notifications, such as edit changes, here too.
            let id = wparam.0 as u16;
            let code = (wparam.0 >> 16) as u32;
            if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                // Moves the focus ring. No state is borrowed, so it is never skipped.
                let _ = unsafe { InvalidateRect(Some(window), None, false) };
            } else if code == EN_CHANGE {
                with(|app| {
                    if HWND(lparam.0 as *mut _) == app.address {
                        app.suggest_address();
                    }
                    if app.on_page(HISTORY_SECTION) && HWND(lparam.0 as *mut _) == app.search {
                        app.scroll = 0;
                        app.sync_settings();
                        app.layout();
                    }
                });
            } else if code == BN_CLICKED && id >= BACK {
                run_command(window, id, HWND(lparam.0 as *mut _));
            }
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points to an NMHDR for the duration of the call.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if header.code == TTN_GETDISPINFOW {
                // SAFETY: TTN_GETDISPINFOW carries a writable NMTTDISPINFOW.
                tips::describe(unsafe { &mut *(lparam.0 as *mut NMTTDISPINFOW) }, key_hint);
            } else if header.code == NM_CUSTOMDRAW {
                // SAFETY: NM_CUSTOMDRAW from a button carries an NMCUSTOMDRAW.
                let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
                if draw.dwDrawStage == CDDS_PREPAINT && theme::draw_button(draw) {
                    return LRESULT(CDRF_SKIPDEFAULT as isize);
                }
            }
        }
        // Batches counter updates instead of repainting on every request.
        WM_TIMER => {
            with(|app| {
                app.suspend_idle();
                app.update_downloads();
                app.flush_history();
                app.save_session();
                app.refresh_status();
            });
        }
        INPUT_LEFT => input_left(window),
        // Posted, so that nothing else is in the middle of using the state.
        WM_ACTIVATE if wparam.0 as u16 != WA_INACTIVE as u16 => {
            let _ = unsafe { PostMessageW(Some(window), RELOAD_SHARED, WPARAM(0), LPARAM(0)) };
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        WM_ACTIVATE => {
            suggest::close();
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        RELOAD_SHARED => {
            with(App::reload_shared);
        }
        WM_COPYDATA => return LRESULT(isize::from(drag::receive(window, lparam))),
        drag::ARRIVAL => drag::open_arrived(),
        drag::DROPPED => drag::dropped(window, wparam, lparam),
        suggest::PICKED => {
            if let Some(url) = suggest::url(wparam.0) {
                with(|app| app.navigate(url));
            }
        }
        SITE_DATA_CLEARED => unsafe {
            let (text, icon) = if wparam.0 != 0 {
                (w!("Cookies and cache cleared."), MB_ICONINFORMATION)
            } else {
                (w!("Cookies and cache could not be cleared."), MB_ICONERROR)
            };
            MessageBoxW(Some(window), text, w!("Habrow"), MB_OK | icon);
        },
        ENGINE_READY => {
            with(App::engine_ready);
        }
        WM_SETTINGCHANGE | APPLY_THEME => {
            if let Some(theme) = with(|app| app.theme()) {
                theme::apply_theme(window, theme);
                with(|app| app.invalidate());
            }
        }
        WM_DPICHANGED => {
            apply_fonts(window);
            // SAFETY: lparam is the suggested window rectangle.
            let r = unsafe { *(lparam.0 as *const RECT) };
            let _ = unsafe {
                SetWindowPos(window, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER)
            };
            with(|app| {
                app.set_edit_fonts();
                app.layout();
            });
        }
        WM_DESTROY => {
            with(|app| {
                app.flush_history();
                app.end_session();
            });
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Window and menu commands start modal loops or send messages back to us, so
/// they run while the browser state is not borrowed.
fn run_command(window: HWND, id: u16, control: HWND) {
    match id {
        MINIMIZE => {
            let _ = unsafe { ShowWindow(window, SW_MINIMIZE) };
        }
        MAXIMIZE => {
            let zoomed = unsafe { IsZoomed(window) }.as_bool();
            let _ = unsafe { ShowWindow(window, if zoomed { SW_RESTORE } else { SW_MAXIMIZE }) };
        }
        EDIT_UNDO..=EDIT_ALL => {
            let (message, first, last) = match id {
                EDIT_UNDO => (EM_UNDO, 0, 0),
                EDIT_CUT => (WM_CUT, 0, 0),
                EDIT_COPY => (WM_COPY, 0, 0),
                EDIT_PASTE => (WM_PASTE, 0, 0),
                EDIT_DELETE => (WM_CLEAR, 0, 0),
                _ => (EM_SETSEL, 0, -1),
            };
            unsafe {
                let _ = SetFocus(Some(control));
                SendMessageW(control, message, Some(WPARAM(first)), Some(LPARAM(last)));
            }
        }
        // Its own process, so that nothing held in memory here is shared with it.
        NEW_PRIVATE => {
            let started = std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("--private").spawn());
            if let Err(error) = started {
                error_box(&format!("Could not open a private window: {error}"));
            }
        }
        QUIT => {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        CLEAR_SITE_DATA => confirm_clear(window),
        // The keyboard alternative to dragging a tab out.
        TAB_DETACH => {
            let mut at = below(control);
            at.x -= 200;
            drag::detach(control, at);
        }
        MENU => {
            if menu::just_closed(HWND::default()) {
                return;
            }
            if let Some(anchor) = with(|app| app.menu) {
                menu::show(window, below(anchor), true, HWND::default(), &main_menu());
            }
        }
        DOWNLOADS if !control.is_invalid() && with(|app| app.downloads == control) == Some(true) => {
            if !menu::just_closed(control)
                && let Some(entries) = with(recent_downloads)
            {
                menu::show(window, below(control), true, control, &entries);
            }
        }
        DOWNLOAD_ROW => {
            let entries = with(|app| {
                app.picked_file = app.row_key(control)?;
                (app.picked_file < app.files.len()).then(|| app.download_menu(app.picked_file))
            });
            if let Some(Some(entries)) = entries {
                menu::show(window, below(control), true, control, &entries);
            }
        }
        RECENT_FILE..=194 => {
            with(|app| {
                app.picked_file = usize::from(id - RECENT_FILE);
                let index = app.files.len().checked_sub(app.picked_file + 1);
                if let Some(index) = index {
                    app.picked_file = index;
                    app.download_action(FILE_OPEN, index);
                }
            });
        }
        _ => {
            with(|app| app.command(id, control));
        }
    }
}

/// Signs the user out of most sites, so it asks first.
fn confirm_clear(window: HWND) {
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            w!("Delete all cookies, site data and cached files?\n\n\
                You will be signed out of most sites. History, downloads and shortcuts stay."),
            w!("Clear cookies and cache"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    let target = window.0 as isize;
    let done = move |cleared: bool| {
        let window = HWND(target as *mut _);
        let _ =
            unsafe { PostMessageW(Some(window), SITE_DATA_CLEARED, WPARAM(usize::from(cleared)), LPARAM(0)) };
    };
    match with(|app| app.environment.clone().map(|env| (env, app.private))).flatten() {
        Some((env, private)) => web::clear_site_data(&env, window, private, done),
        None => done(false),
    }
}

/// The screen point under the right edge of a control.
fn below(anchor: HWND) -> POINT {
    let mut area = RECT::default();
    let _ = unsafe { GetWindowRect(anchor, &mut area) };
    POINT { x: area.right, y: area.bottom + 2 }
}

fn main_menu() -> Vec<menu::Entry> {
    use menu::{Entry::Line, item};
    vec![
        item(NEW_TAB, glyph::ADD, "New tab", "Ctrl+T"),
        item(NEW_PRIVATE, glyph::PRIVATE, "New private window", "Ctrl+Shift+N"),
        Line,
        item(HISTORY, glyph::HISTORY, "History", "Ctrl+H"),
        item(DOWNLOADS, glyph::DOWNLOAD, "Downloads", "Ctrl+J"),
        item(ADD_SHORTCUT, glyph::PIN, "Add page to shortcuts", "Ctrl+D"),
        Line,
        item(ZOOM_IN, glyph::ZOOM_IN, "Zoom in", "Ctrl++"),
        item(ZOOM_OUT, glyph::ZOOM_OUT, "Zoom out", "Ctrl+-"),
        item(ZOOM_RESET, glyph::FIT, "Actual size", "Ctrl+0"),
        Line,
        item(SHIELD, glyph::SHIELD, "Ad blocker on/off for this site", "Ctrl+Shift+A"),
        item(CLEAR_SITE_DATA, glyph::DELETE, "Clear cookies and cache", ""),
        item(SETTINGS, glyph::SETTINGS, "Settings", ""),
        item(SHOW_KEYS, glyph::KEYBOARD, "Keyboard shortcuts", ""),
        Line,
        item(QUIT, glyph::CLOSE, "Exit", ""),
    ]
}

fn recent_downloads(app: &mut App) -> Vec<menu::Entry> {
    let mut entries: Vec<_> = (0..app.files.len())
        .rev()
        .take(5)
        .zip(RECENT_FILE..)
        .map(|(i, id)| menu::item(id, glyph::OPEN, &app.download_summary(i), ""))
        .collect();
    if entries.is_empty() {
        entries.push(menu::item(OPEN_FOLDER, glyph::FOLDER, "Open downloads folder", ""));
    } else {
        entries.push(menu::Entry::Line);
    }
    entries.push(menu::item(SHOW_DOWNLOADS, glyph::DOWNLOAD, "Show all downloads", "Ctrl+J"));
    entries
}

fn context_menu(window: HWND, control: HWND, lparam: LPARAM) {
    use menu::{Entry::Line, item};
    let entries = with(|app| {
        if let Some(index) = app.tab_index(control) {
            let tab = &app.tabs[index];
            let pin = if tab.pinned { "Unpin tab" } else { "Pin tab" };
            let mute = if tab.muted { "Unmute tab" } else { "Mute tab" };
            let speaker = if tab.muted { glyph::VOLUME } else { glyph::MUTE };
            let detach = app.tabs.len() > 1 && app.movable(index).is_some();
            let mut entries = vec![
                item(TAB_RELOAD, glyph::RELOAD, "Reload", "Ctrl+R"),
                item(TAB_DUPLICATE, glyph::COPY, "Duplicate", ""),
                item(TAB_PIN, glyph::PIN, pin, ""),
                item(TAB_MUTE, speaker, mute, "Ctrl+M"),
                Line,
                item(TAB_CLOSE, glyph::CLOSE, "Close tab", "Ctrl+W"),
                item(TAB_CLOSE_OTHERS, glyph::CLOSE, "Close other tabs", ""),
            ];
            if detach {
                entries.insert(4, item(TAB_DETACH, glyph::OPEN, "Move to new window", ""));
            }
            if !app.closed.is_empty() {
                entries.push(item(REOPEN_TAB, glyph::RELOAD, "Reopen closed tab", "Ctrl+Shift+T"));
            }
            Some(entries)
        } else if app.tiles.contains(&control) {
            Some(vec![item(REMOVE_SHORTCUT, glyph::CLOSE, "Remove", "")])
        } else if app.page_controls.iter().any(|c| c.0 == control && c.1 == HISTORY_ROW) {
            Some(vec![item(DELETE_VISIT, glyph::CLOSE, "Delete from history", "")])
        } else {
            None
        }
    });
    if let Some(Some(entries)) = entries {
        let mut at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
        if lparam.0 == -1 {
            // From the keyboard there is no pointer position.
            at = below(control);
        }
        menu::show(window, at, false, control, &entries);
    }
}

fn apply_fonts(window: HWND) {
    theme::set_dpi(unsafe { GetDpiForWindow(window) } as i32);
}

impl App {
    fn set_edit_fonts(&self) {
        let font = PAINT.with_borrow(|p| p.fonts.field);
        for edit in [self.address, self.search] {
            unsafe { SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1))) };
        }
    }
}

/// The web engine reads its DNS setting from the profile when it starts.
fn apply_dns(profile: &std::path::Path, dns: Dns) {
    let folder = profile.join("EBWebView");
    let file = folder.join("Local State");
    let existing = std::fs::read_to_string(&file).ok();
    // The override lets the test prove that the setting is obeyed.
    let test = std::env::var("HABROW_DNS_TEMPLATE").ok();
    let template = test.as_deref().or(dns.template());
    if let Some(text) = browsing::dns_preference(existing.as_deref(), template) {
        let saved = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, text));
        if let Err(error) = saved {
            error_box(&format!("Could not apply the DNS setting: {error}"));
        }
    }
}

pub fn run() -> Result<()> {
    let data_dir = std::env::var_os("HABROW_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Habrow")
    });
    let private = std::env::args().skip(1).any(|a| a == "--private");
    let (send, engines) = mpsc::channel();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let classes = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&classes);
        theme::start();
        menu::register()?;
        suggest::register()?;

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("HabrowWindow"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("Habrow"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance),
            None,
        )?;
        let read = |file: &str| store::read(&data_dir.join(file)).unwrap_or_default();
        // A private window neither shows nor adds to what was kept before.
        let kept = |file: &str| if private { String::new() } else { read(file) };
        let saved = Settings::parse(&read("settings.txt"));
        ADBLOCK_ON.set(saved.adblock);
        theme::apply_theme(window, if private { Theme::Dark } else { saved.theme });
        apply_fonts(window);

        let child = |class: PCWSTR, text: PCWSTR, style: u32, id: u16| {
            create_child(window, instance, class, text, style, id)
        };
        let button = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        let edit = WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
        let tools = TOOLS
            .iter()
            .map(|(id, name, _)| child(w!("BUTTON"), *name, button, *id))
            .collect::<Result<Vec<_>>>()?;
        let (session, restored) =
            if private { (None, Vec::new()) } else { Session::start(&data_dir, saved.restore) };
        let mut app = App {
            window,
            instance,
            tools,
            new_tab: child(w!("BUTTON"), w!("New tab"), button, NEW_TAB)?,
            captions: [
                child(w!("BUTTON"), w!("Minimize"), button, MINIMIZE)?,
                child(w!("BUTTON"), w!("Maximize"), button, MAXIMIZE)?,
                child(w!("BUTTON"), w!("Close"), button, QUIT)?,
            ],
            address: child(w!("EDIT"), w!(""), edit, 0)?,
            search: child(w!("EDIT"), w!(""), edit, 0)?,
            shield: child(w!("BUTTON"), w!("Adblock"), button, SHIELD)?,
            downloads: child(w!("BUTTON"), w!("Downloads"), button, DOWNLOADS)?,
            menu: child(w!("BUTTON"), w!("Settings and more"), button, MENU)?,
            tiles: Vec::new(),
            page_controls: Vec::new(),
            section: 0,
            scroll: 0,
            row_keys: Vec::new(),
            picked_file: 0,
            files: actions::load_downloads(&kept("downloads.txt")),
            history: History::parse(&kept("history.txt")),
            history_pending: Vec::new(),
            zoom_chip: child(w!("BUTTON"), w!("Zoom"), button, ZOOM_RESET)?,
            suspend_after: Duration::from_secs(
                std::env::var("HABROW_SUSPEND_SECS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(IDLE_BEFORE_SUSPEND),
            ),
            settings: saved,
            shortcuts: settings::parse_shortcuts(&read("shortcuts.txt")),
            environment: None,
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            data_dir: data_dir.clone(),
            private,
            session,
            closed: Vec::new(),
            engines,
            scriptlets: String::new(),
            shown_address: String::new(),
        };
        app.set_edit_fonts();
        for (edit, hint) in [(app.address, w!("Search or type a URL")), (app.search, w!("Search the web"))] {
            SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize)));
        }
        app.build_tiles();
        let (address, search) = (app.address, app.search);
        for edit in [address, search] {
            let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        }
        tips::create(window, instance);
        let buttons = app.tools.iter().chain(&app.captions).chain(&app.tiles);
        for button in buttons.chain([&app.new_tab, &app.shield, &app.downloads, &app.menu, &app.zoom_chip]) {
            tips::add(*button);
        }
        APP.set(Some(app));
        // Re-runs WM_NCCALCSIZE now that the window exists.
        SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER)?;

        // A tab dragged out of another window says where it was let go.
        let placed =
            std::env::args().skip(1).find_map(|a| drag::place(window, a.strip_prefix("--at=")?)).is_some();
        // The window is visible before WebView2 or the filter lists are loaded.
        let _ = ShowWindow(window, if placed { SW_SHOWNORMAL } else { SW_SHOWDEFAULT });
        let start = std::env::args()
            .skip(1)
            .find(|a| !a.starts_with("--"))
            .and_then(|a| omnibox::resolve(&a, saved.search.template()));
        with(|app| app.open_first_tabs(restored, start));
        SetTimer(Some(window), 1, 500, None);

        let target = window.0 as isize;
        let filters_dir = data_dir.join("filters");
        std::thread::spawn(move || {
            crate::filters::load(filters_dir, |blocker| {
                if send.send(blocker).is_ok() {
                    let window = HWND(target as *mut _);
                    let _ = PostMessageW(Some(window), ENGINE_READY, WPARAM(0), LPARAM(0));
                }
            })
        });
        let profile = data_dir.join("profile");
        apply_dns(&profile, saved.dns);
        web::create_environment(&profile.to_string_lossy())?;

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
                let in_edit = message.hwnd == address || message.hwnd == search;
                let key = message.wParam.0;
                if message.hwnd == address && suggest::is_open() {
                    let arrow = [VK_DOWN, VK_UP].iter().position(|k| k.0 as usize == key);
                    if let Some(arrow) = arrow {
                        if let Some(text) = suggest::step(arrow == 0) {
                            let end = text.encode_utf16().count();
                            let _ = SetWindowTextW(address, &HSTRING::from(text));
                            SendMessageW(address, EM_SETSEL, Some(WPARAM(end)), Some(LPARAM(end as isize)));
                        }
                        continue;
                    }
                    // The first Escape only takes the list away.
                    if key == VK_ESCAPE.0 as usize {
                        if let Some(typed) = suggest::dismiss() {
                            let _ = SetWindowTextW(address, &HSTRING::from(typed));
                            SendMessageW(address, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        }
                        continue;
                    }
                }
                if key == VK_ESCAPE.0 as usize && drag::cancel() {
                    continue;
                }
                if in_edit && message.wParam.0 == VK_RETURN.0 as usize {
                    with(|app| app.submit(message.hwnd));
                    continue;
                }
                // Escape puts the page address back.
                if in_edit && message.wParam.0 == VK_ESCAPE.0 as usize {
                    with(|app| {
                        app.cancel_input();
                        app.focus_page();
                    });
                    continue;
                }
                if shortcut(message.wParam.0 as u16) {
                    continue;
                }
            }
            if let Some(popup) = menu::window()
                && (message.hwnd == popup || IsChild(popup, message.hwnd).as_bool())
                && IsDialogMessageW(popup, &message).as_bool()
            {
                continue;
            }
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
