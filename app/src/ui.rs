//! Native window, toolbar and tab strip. Everything here runs on the UI thread.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use browser_core::{
    adblock::Blocker,
    omnibox,
    settings::{self, Search, Settings, Shortcut, Theme},
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Interface, PCWSTR, Result, w},
};

use crate::{
    theme::{self, Look, PAINT, Role, Row, Scene, glyph},
    web::{self, Page},
};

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
const OPEN_FOLDER: u16 = 123;
// One id per settings section, in the order of `SECTIONS`.
const SECTION: u16 = 150;

const SECTIONS: [&str; 7] =
    ["Ad blocker", "Appearance", "Search engine", "Performance", "Downloads", "Keyboard shortcuts", "About"];
const SHORTCUTS_SECTION: usize = 5;
const SETTINGS_URL: &str = "habrow://settings";
const IDLE_BEFORE_SUSPEND: u64 = 5 * 60;

const ENGINE_READY: u32 = WM_APP + 1;
// Windows refuses to post WM_SETTINGCHANGE itself, so a theme change uses its own.
const APPLY_THEME: u32 = WM_APP + 2;
const RELAYOUT_TIMER: usize = 2;

const KEYS: &str = "Ctrl+T\tNew tab\nCtrl+W\tClose tab\nCtrl+Tab\tNext tab\nCtrl+Shift+Tab\tPrevious tab\n\
    Ctrl+L\tAddress bar\nCtrl+R\tReload\nAlt+Left\tBack\nAlt+Right\tForward\nCtrl+J\tDownloads\n\
    Ctrl+D\tAdd page to shortcuts\nCtrl+Shift+A\tAd blocker on/off for this site\n\
    Ctrl+Plus / Ctrl+Minus / Ctrl+0\tZoom";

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
    suspend_after: Duration,
    settings: Settings,
    shortcuts: Vec<Shortcut>,
    environment: Option<ICoreWebView2Environment>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    data_dir: PathBuf,
    engines: mpsc::Receiver<Blocker>,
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
        (true, false, false, VK_J) => DOWNLOADS,
        (true, false, false, VK_D) => ADD_SHORTCUT,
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
                if let Some(popup) = tab.popup.take() {
                    popup.finish(Some(&view));
                } else {
                    let url = tab.page.borrow().url.clone();
                    let _ = unsafe { view.Navigate(&HSTRING::from(url)) };
                }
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
            app.refresh();
        }
    });
}

pub fn open_popup(args: ICoreWebView2NewWindowRequestedEventArgs, deferral: ICoreWebView2Deferral) {
    let popup = Popup { args, deferral };
    with(|app| {
        app.new_tab(String::new(), Some(popup));
    });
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
                return;
            }
        };
        self.next_id += 1;
        let tab =
            Tab { id: self.next_id, title: "New tab".into(), popup, button, close, ..Default::default() };
        tab.page.borrow_mut().url = url;
        let blank = tab.is_blank();
        self.tabs.push(tab);
        self.activate(self.tabs.len() - 1);
        if blank {
            self.focus_address();
        }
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
            PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
            let _ = unsafe { DestroyWindow(button) };
        }
        if self.tabs.is_empty() {
            let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        let next = if self.active > index { self.active - 1 } else { self.active };
        self.activate(next.min(self.tabs.len() - 1));
    }

    fn activate(&mut self, index: usize) {
        self.active = index;
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(controller) = &tab.controller {
                let _ = unsafe { controller.SetIsVisible(i == index) };
            }
        }
        self.shown_address.clear();
        let _ = unsafe { SetWindowTextW(self.address, w!("")) };
        let _ = unsafe { SetWindowTextW(self.search, w!("")) };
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
            if let Err(error) = web::create_controller(environment, self.window, tab.id) {
                tab.creating = false;
                webview_failed(Some(error));
            }
        }
    }

    fn navigate(&mut self, url: String) {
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

    fn focus_address(&self) {
        unsafe {
            let _ = SetFocus(Some(self.address));
            SendMessageW(self.address, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }

    fn submit(&mut self, from: HWND) {
        let mut buffer = [0u16; 4096];
        let length = unsafe { GetWindowTextW(from, &mut buffer) } as usize;
        let input = String::from_utf16_lossy(&buffer[..length]);
        if input.trim() == SETTINGS_URL {
            self.open_settings(self.section);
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
        let count = self.tabs.len().max(1) as i32;
        let space = width - caption * 3 - px(8 + 36 + 60);
        let tab_width = (space / count).min(px(TAB_WIDTH)).max(px(CLOSE_WIDTH + 8));
        let close = px(CLOSE_WIDTH);
        let top = px(8);
        let mut x = px(8);
        for tab in &self.tabs {
            place(tab.button, x, top, tab_width - close - px(1), strip - top);
            place(tab.close, x + tab_width - close - px(1), top, close, strip - top);
            x += tab_width;
        }
        place(self.new_tab, x + px(4), px(11), px(28), px(28));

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
        let pill = RECT {
            left: x + px(6),
            top: strip + px(6),
            right: menu_left - size - px(10),
            bottom: strip + px(40),
        };

        let blank = self.tabs.get(self.active).is_some_and(Tab::is_blank);
        let secure = self.security().1;
        let start = pill.left + if secure.is_empty() { px(38) } else { px(118) };
        let shield = px(72);
        place(self.address, start, pill.top + px(7), pill.right - shield - start - px(8), px(20));
        place(self.shield, pill.right - shield - px(4), pill.top + px(3), shield, px(28));

        let top = strip + bar;
        let search_width = (width - px(80)).min(px(584)).max(px(200));
        let middle = top + (height - top) / 2;
        let search_pill = RECT {
            left: (width - search_width) / 2,
            top: middle - px(40),
            right: (width + search_width) / 2,
            bottom: middle + px(6),
        };
        place(
            self.search,
            search_pill.left + px(48),
            search_pill.top + px(13),
            search_width - px(66),
            px(20),
        );
        let _ = unsafe { ShowWindow(self.search, if blank { SW_SHOW } else { SW_HIDE }) };

        let (tile_width, tile_height) = (px(112), px(100));
        let columns = ((width - px(40)) / tile_width).clamp(1, 4) as usize;
        for (i, tile) in self.tiles.iter().enumerate() {
            let in_row = (self.tiles.len() - i / columns * columns).min(columns) as i32;
            let x = (width - in_row * tile_width) / 2 + (i % columns) as i32 * tile_width;
            let y = search_pill.bottom + px(64) + (i / columns) as i32 * tile_height;
            place(*tile, x, y, tile_width - px(8), tile_height - px(4));
            let _ = unsafe { ShowWindow(*tile, if blank { SW_SHOW } else { SW_HIDE }) };
        }

        let settings = self.tabs.get(self.active).is_some_and(|t| t.settings);
        let nav = if width >= px(760) { px(220) } else { px(150) };
        let card = (width - nav - px(64)).min(px(680)).max(px(200));
        let left = (nav + px(32)).max((width - card) / 2);
        let row = if self.section == SHORTCUTS_SECTION { px(32) } else { px(52) };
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
            p.scene.new_tab = blank;
            p.scene.search_pill = search_pill;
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
        let url = self.tabs.get(self.active).map(|t| t.page.borrow().url.clone()).unwrap_or_default();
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
        let url = if tab.settings { SETTINGS_URL.to_string() } else { tab.page.borrow().url.clone() };
        // Only on change, so typing in the address bar is not overwritten.
        if url != self.shown_address {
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
            let _ = SetWindowTextW(self.window, &HSTRING::from(format!("{} - Habrow", tab.title)));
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
            self.look(tab.button, Role::Tab { active }, &tab.title, &tab.title);
            self.look(tab.close, Role::TabClose { active }, glyph::CLOSE, "Close tab");
        }
        let zoomed = unsafe { IsZoomed(self.window) }.as_bool();
        let maximize = if zoomed { (glyph::RESTORE, "Restore") } else { (glyph::MAXIMIZE, "Maximize") };
        self.look(self.new_tab, Role::Strip, glyph::ADD, "New tab");
        self.look(self.downloads, Role::Tool, glyph::DOWNLOAD, "Downloads");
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
            self.save_allowlist(&host);
            self.command(RELOAD, HWND::default());
        }
    }

    /// One host per line. Small and written only on a click.
    fn save_allowlist(&self, host: &str) {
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
                    self.close_tab(index);
                }
            }
            NEW_TAB => self.new_tab(String::new(), None),
            CLOSE_TAB => self.close_tab(self.active),
            DOWNLOADS => self.show_downloads(),
            OPEN_FOLDER => open_downloads_folder(),
            SETTINGS => self.open_settings(self.section),
            SHOW_KEYS => self.open_settings(SHORTCUTS_SECTION),
            id if (SECTION..SECTION + SECTIONS.len() as u16).contains(&id) => {
                self.open_settings((id - SECTION) as usize);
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

    fn save(&self, file: &str, text: String) {
        let saved = std::fs::create_dir_all(&self.data_dir)
            .and_then(|()| std::fs::write(self.data_dir.join(file), text));
        if let Err(error) = saved {
            error_box(&format!("Could not save {file}: {error}"));
        }
    }

    fn save_settings(&self) {
        ADBLOCK_ON.set(self.settings.adblock);
        self.save("settings.txt", self.settings.serialize());
    }

    fn open_settings(&mut self, section: usize) {
        self.section = section;
        match self.tabs.iter().position(|t| t.settings) {
            Some(index) if index != self.active => self.activate(index),
            Some(_) => {}
            None => {
                self.new_tab(String::new(), None);
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.settings = true;
                    tab.title = "Settings".into();
                }
            }
        }
        self.sync_settings();
        self.shown_address.clear();
        self.refresh();
        self.layout();
    }

    /// The rows of the current settings section.
    fn rows(&self) -> Vec<(u16, String, Row)> {
        let s = self.settings;
        let info = |text: &str| (0, text.to_string(), Row::Info);
        match self.section {
            0 => vec![
                (TOGGLE_ADBLOCK, "Block ads and trackers".into(), Row::Switch(s.adblock)),
                info("Filter lists\tEasyList, EasyPrivacy"),
                info("Turn off for one site\tCtrl+Shift+A"),
            ],
            1 => Theme::ALL
                .into_iter()
                .zip(THEME..)
                .map(|(t, id)| (id, t.name().into(), Row::Choice(t == s.theme)))
                .collect(),
            2 => Search::ALL
                .into_iter()
                .zip(SEARCH_WITH..)
                .map(|(e, id)| (id, e.name().into(), Row::Choice(e == s.search)))
                .collect(),
            3 => vec![
                (TOGGLE_SUSPEND, "Pause tabs not used for 5 minutes".into(), Row::Switch(s.suspend)),
                info("Tabs that are loading or playing sound stay active"),
            ],
            4 => vec![(OPEN_FOLDER, "Open downloads folder".into(), Row::Link)],
            SHORTCUTS_SECTION => KEYS.lines().map(info).collect(),
            _ => vec![
                info(concat!("Habrow\t", env!("CARGO_PKG_VERSION"))),
                info("Web engine\tMicrosoft Edge WebView2"),
            ],
        }
    }

    /// Creates the settings controls, or only repaints them if they are the same
    /// ones, so that a keyboard user keeps the focus after a change.
    fn sync_settings(&mut self) {
        let rows = self.rows();
        let nav = (0..SECTIONS.len()).map(|i| SECTION + i as u16);
        let ids: Vec<u16> = nav.chain(rows.iter().map(|r| r.0)).collect();
        if !self.page_controls.iter().map(|c| c.1).eq(ids.iter().copied()) {
            for (control, _) in self.page_controls.drain(..) {
                PAINT.with_borrow_mut(|p| p.looks.remove(&(control.0 as isize)));
                let _ = unsafe { DestroyWindow(control) };
            }
            let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
            for id in ids {
                if let Ok(control) = self.child(w!("BUTTON"), w!(""), style, id) {
                    self.page_controls.push((control, id));
                }
            }
        }
        for (i, ((control, _), name)) in self.page_controls.iter().zip(SECTIONS).enumerate() {
            self.look(*control, Role::Nav { selected: i == self.section }, name, name);
        }
        for (i, ((control, _), (_, label, kind))) in
            self.page_controls.iter().skip(SECTIONS.len()).zip(&rows).enumerate()
        {
            let role = Role::Row { kind: *kind, first: i == 0, last: i + 1 == rows.len() };
            let state = match kind {
                Row::Switch(true) => ", on",
                Row::Switch(false) => ", off",
                Row::Choice(true) => ", selected",
                _ => "",
            };
            self.look(*control, role, label, &format!("{}{state}", label.replace('\t', ": ")));
        }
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
            PAINT.with_borrow_mut(|p| p.looks.remove(&(tile.0 as isize)));
            let _ = unsafe { DestroyWindow(tile) };
        }
        let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        for shortcut in &self.shortcuts {
            let Ok(tile) = self.child(w!("BUTTON"), w!(""), style, OPEN_SHORTCUT) else { continue };
            let label = if shortcut.title.is_empty() { &shortcut.url } else { &shortcut.title };
            self.look(tile, Role::Tile, label, label);
            self.tiles.push(tile);
        }
        self.layout();
    }

    /// WebView2's own download panel: progress, pause, open and safety warnings.
    fn show_downloads(&self) {
        let view = self.tabs.get(self.active).and_then(|t| t.view.as_ref());
        let shown = view
            .and_then(|v| v.cast::<ICoreWebView2_9>().ok())
            .is_some_and(|v| unsafe { v.OpenDefaultDownloadDialog() }.is_ok());
        // The panel needs a loaded page. Without one, show the folder instead.
        if !shown {
            open_downloads_folder();
        }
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
        self.refresh_status();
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
            let done = with(|app| {
                let minimized = unsafe { IsIconic(window) }.as_bool();
                if let Some(c) = app.tabs.get(app.active).and_then(|t| t.controller.as_ref()) {
                    let _ = unsafe { c.SetIsVisible(!minimized) };
                }
                if !minimized {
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
        // Right click or Shift+F10 on a shortcut.
        WM_CONTEXTMENU => {
            let control = HWND(wparam.0 as *mut _);
            if with(|app| app.tiles.contains(&control)) == Some(true) {
                let chosen = popup_menu(window, control, |menu| {
                    let _ = unsafe { AppendMenuW(menu, MF_STRING, REMOVE_SHORTCUT as usize, w!("Remove")) };
                });
                if chosen != 0 {
                    run_command(window, chosen, control);
                }
            }
        }
        WM_MOVE => {
            with(|app| {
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
            if (wparam.0 >> 16) as u32 == BN_CLICKED && id >= BACK {
                run_command(window, id, HWND(lparam.0 as *mut _));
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
        // Batches counter updates instead of repainting on every request.
        WM_TIMER => {
            with(|app| {
                app.suspend_idle();
                app.refresh_status();
            });
        }
        ENGINE_READY => {
            with(App::engine_ready);
        }
        WM_SETTINGCHANGE | APPLY_THEME => {
            if let Some(theme) = with(|app| app.settings.theme) {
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
        WM_DESTROY => unsafe { PostQuitMessage(0) },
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
        QUIT => {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        MENU => {
            let chosen = popup_menu(window, control, main_menu);
            if chosen != 0 {
                run_command(window, chosen, control);
            }
        }
        _ => {
            with(|app| app.command(id, control));
        }
    }
}

/// Shows a menu under `anchor` and returns the chosen id, or 0.
fn popup_menu(window: HWND, anchor: HWND, fill: impl FnOnce(HMENU)) -> u16 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        fill(menu);
        let mut area = RECT::default();
        let _ = GetWindowRect(anchor, &mut area);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN,
            area.right,
            area.bottom,
            None,
            window,
            None,
        );
        let _ = DestroyMenu(menu);
        chosen.0 as u16
    }
}

fn main_menu(menu: HMENU) {
    let item = |id: u16, label: PCWSTR| {
        let _ = unsafe { AppendMenuW(menu, MF_STRING, id as usize, label) };
    };
    let line = || {
        let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) };
    };
    item(NEW_TAB, w!("New tab\tCtrl+T"));
    item(DOWNLOADS, w!("Downloads\tCtrl+J"));
    item(ADD_SHORTCUT, w!("Add page to shortcuts\tCtrl+D"));
    item(SHIELD, w!("Ad blocker on/off for this site\tCtrl+Shift+A"));
    line();
    item(SETTINGS, w!("Settings"));
    item(SHOW_KEYS, w!("Keyboard shortcuts"));
    line();
    item(QUIT, w!("Exit"));
}

fn open_downloads_folder() {
    unsafe {
        ShellExecuteW(None, w!("open"), w!("shell:Downloads"), None, None, SW_SHOWNORMAL);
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

pub fn run() -> Result<()> {
    let data_dir = std::env::var_os("HABROW_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Habrow")
    });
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
        let read = |file: &str| std::fs::read_to_string(data_dir.join(file)).unwrap_or_default();
        let saved = Settings::parse(&read("settings.txt"));
        ADBLOCK_ON.set(saved.adblock);
        theme::apply_theme(window, saved.theme);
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
            engines,
            shown_address: String::new(),
        };
        app.set_edit_fonts();
        for (edit, hint) in [(app.address, w!("Search or type a URL")), (app.search, w!("Search the web"))] {
            SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize)));
        }
        app.build_tiles();
        let (address, search) = (app.address, app.search);
        APP.set(Some(app));
        // Re-runs WM_NCCALCSIZE now that the window exists.
        SetWindowPos(window, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER)?;

        // The window is visible before WebView2 or the filter lists are loaded.
        let _ = ShowWindow(window, SW_SHOWDEFAULT);
        let start = std::env::args().nth(1).and_then(|a| omnibox::resolve(&a, saved.search.template()));
        with(|app| app.new_tab(start.unwrap_or_default(), None));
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
        web::create_environment(&data_dir.join("profile").to_string_lossy())?;

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_KEYDOWN || message.message == WM_SYSKEYDOWN {
                let in_edit = message.hwnd == address || message.hwnd == search;
                if in_edit && message.wParam.0 == VK_RETURN.0 as usize {
                    with(|app| app.submit(message.hwnd));
                    continue;
                }
                // Escape puts the page address back.
                if in_edit && message.wParam.0 == VK_ESCAPE.0 as usize {
                    with(|app| {
                        app.shown_address.clear();
                        app.refresh();
                        app.focus_page();
                    });
                    continue;
                }
                if shortcut(message.wParam.0 as u16) {
                    continue;
                }
            }
            if !IsDialogMessageW(window, &message).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
