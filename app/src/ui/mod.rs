//! Native window, toolbar and tab strip. Everything here runs on the UI thread.

pub(crate) mod actions;
pub(crate) mod adblock;
mod address_bar;
mod bookmarks;
mod commands;
mod dialog;
mod drag;
mod history;
pub(crate) mod log;
mod media;
mod memory;
mod menu;
mod pages;
mod permissions;
mod session;
mod site;
pub(crate) mod store;
mod suggest;
mod tabs;
mod tips;
mod window;

pub use media::{engine_failed, navigated, process_failed, set_fullscreen};
pub use permissions::requested;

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
    logging::{Event, Level},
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
use address_bar::edit_proc;
use commands::{apply_dns, run_command};
use pages::{BOOKMARKS_SECTION, DOWNLOADS_SECTION, HISTORY_SECTION, SECTIONS, SHORTCUTS_SECTION};
use window::{apply_fonts, create_child, window_proc};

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
const EDIT_SHORTCUT: u16 = 124;
/// The "+" tile of the new tab page.
const ADD_TILE: u16 = 125;
// One id per choice, in the order of `Search::ALL` and `Theme::ALL`.
const SEARCH_WITH: u16 = 130;
const THEME: u16 = 140;
const SETTINGS: u16 = 121;
const TOGGLE_SUSPEND: u16 = 122;
const OPEN_FOLDER: u16 = 123;
// One id per settings section, in the order of `SECTIONS`.
// Above every other id in use, so that adding a section can never reach another command.
const SECTION: u16 = 230;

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
const HARD_RELOAD: u16 = 212;
const FULLSCREEN: u16 = 213;
/// Posted when another tab comes to the front, see `media::sync_fullscreen`.
const SYNC_FULLSCREEN: u16 = 216;
/// Posted when the address bar is to be typed in, which full screen hides.
const LEAVE_FULLSCREEN: u16 = 217;
const SITE_DARK: u16 = 218;
const SITE_APP: u16 = 219;
const REOPEN_TAB: u16 = 214;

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
const FILE_DELETE: u16 = 197;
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
    Ctrl+L\tAddress bar\nCtrl+R or F5\tReload\nCtrl+F5 or Ctrl+Shift+R\tReload without the cache\n\
    Alt+Left\tBack\nAlt+Right\tForward\nCtrl+J\tDownloads\nCtrl+D\tBookmark this page\n\
    Ctrl+Shift+A\tAd blocker on/off for this site\nCtrl+H\tHistory\nCtrl+M\tMute tab\nF11\tFull screen\n\
    Ctrl+Shift+PageUp / PageDown\tMove tab\nCtrl+Shift+Delete\tClear cookies and cache\n\
    Ctrl+Plus / Minus / 0 or Ctrl+scroll\tZoom";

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
    muted: bool,
    audible: bool,
    /// Opened by a script on another page, which may then close it.
    opened_by_script: bool,
    /// Zero until the page is zoomed.
    zoom: f64,
    /// Whether the page was told to darken itself.
    dark: bool,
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
    add_tile: HWND,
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
    bookmarks: browser_core::bookmarks::Bookmarks,
    /// The folder the Bookmarks page shows; `None` is the top view with both roots.
    bookmark_folder: Option<browser_core::bookmarks::Id>,
    /// The bookmarks file could not be read or understood at start: nothing is saved over it.
    bookmarks_unreadable: bool,
    /// The bar's pages for the address bar, made anew whenever the bookmarks change.
    bookmark_hints: Vec<Shortcut>,
    /// What each row of the Bookmarks page refers to, in the order of the rows.
    bookmark_keys: RefCell<Vec<bookmarks::BookmarkKey>>,
    environment: Option<ICoreWebView2Environment>,
    tabs: Vec<Tab>,
    active: usize,
    /// The web tab that was in front last, which the Ad blocker page is about.
    last_web: u64,
    next_id: u64,
    data_dir: PathBuf,
    /// A private window: nothing about where it goes is written to disk.
    private: bool,
    engines: mpsc::Receiver<adblock::Delivery>,
    shown_address: String,
    /// Tabs closed in this window, newest last, with whether they were pinned.
    closed: Vec<(String, bool)>,
    /// Whether the open tabs changed since the session was last written.
    session_dirty: bool,
    /// When the session was last written, or last tried. It is not written more often.
    session_saved: Instant,
    /// Hosts whose pages are forced dark.
    dark_sites: std::collections::BTreeSet<String>,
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
        (false, false, false, VK_F5) => RELOAD,
        // Fetches the page again, whatever the cache holds.
        (true, false, false, VK_F5) | (true, true, false, VK_R) => HARD_RELOAD,
        (false, false, false, VK_F11) => FULLSCREEN,
        (true, true, false, VK_T) => REOPEN_TAB,
        (true, false, false, VK_TAB) => NEXT_TAB,
        (true, true, false, VK_TAB) => PREVIOUS_TAB,
        (true, true, false, VK_A) => SHIELD,
        (true, true, false, VK_N) => NEW_PRIVATE,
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
                if let Some(popup) = tab.popup.take() {
                    popup.finish(Some(&view));
                } else {
                    let url = tab.page.borrow().url.clone();
                    // An address from the command line was given by the user as well.
                    web::note_typed(&tab.page, &url);
                    let _ = unsafe { view.Navigate(&HSTRING::from(url)) };
                }
                tab.view = Some(view);
                tab.controller = Some(controller);
                app.apply_dark();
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
    with(|app| {
        app.apply_dark();
        app.refresh();
    });
}

pub fn set_loading(tab: u64, loading: bool) {
    with(|app| {
        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
            t.loading = loading;
        }
        if !loading {
            app.apply_dark();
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
            // The title is what a tab that is put back is called until its page has loaded.
            app.mark_dirty();
            app.refresh();
        }
    });
}

/// A link from an app window that asks for a tab goes to a browser window, which has them.
/// A window with a size of its own, such as a sign-in, stays: its page waits for it.
pub fn opened_in_browser(args: &ICoreWebView2NewWindowRequestedEventArgs) -> bool {
    if site::app_url().is_none() {
        return false;
    }
    // SAFETY: the arguments of the event that is being handled, and valid out pointers.
    unsafe {
        let mut sized = Default::default();
        let read = args.WindowFeatures().and_then(|f| f.HasSize(&mut sized));
        let mut uri = windows::core::PWSTR::null();
        if read.is_err() || sized.as_bool() || args.Uri(&mut uri).is_err() {
            return false;
        }
        let address = uri.to_string().unwrap_or_default();
        CoTaskMemFree(Some(uri.0.cast()));
        settings::is_page_url(&address) && site::start(&address)
    }
}

pub fn open_popup(args: ICoreWebView2NewWindowRequestedEventArgs, deferral: ICoreWebView2Deferral) {
    let popup = Popup { args, deferral };
    with(|app| {
        app.new_tab(String::new(), Some(popup));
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
        app.tile_icons();
    });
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
        // Only a page that a script opened may close its own tab, as in other browsers:
        // otherwise any page could make the user's tab disappear.
        if let Some(index) = app.tabs.iter().position(|t| t.id == tab && t.opened_by_script) {
            app.close_tab(index);
        }
    });
}

pub fn run() -> Result<()> {
    let data_dir = std::env::var_os("HABROW_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Habrow")
    });
    let private = std::env::args().skip(1).any(|a| a == "--private");
    // A private window keeps no log: when pages opened would be a record of the session.
    log::start(if private { None } else { Some(data_dir.clone()) });
    log::write(Level::Info, Event::Started);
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
            // Number 1 is the program's icon, see build.rs.
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as *const u16)).unwrap_or_default(),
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
        // Read before the settings move into the window's state, which they do not leave.
        let (search_engine, dns) = (saved.search, saved.dns_server().map(str::to_owned));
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
            add_tile: child(w!("BUTTON"), w!("Add shortcut"), button, ADD_TILE)?,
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
            bookmarks: bookmarks::load(&data_dir, private),
            bookmark_folder: None,
            bookmarks_unreadable: !bookmarks::loadable(&data_dir),
            bookmark_hints: Vec::new(),
            bookmark_keys: RefCell::new(Vec::new()),
            environment: None,
            tabs: Vec::new(),
            active: 0,
            last_web: 0,
            next_id: 0,
            data_dir: data_dir.clone(),
            private,
            engines,
            shown_address: String::new(),
            closed: Vec::new(),
            session_dirty: false,
            session_saved: Instant::now(),
            dark_sites: site::load_dark(&data_dir),
        };
        app.set_edit_fonts();
        for (edit, hint) in [(app.address, w!("Search or type a URL")), (app.search, w!("Search the web"))] {
            SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize)));
        }
        app.bookmarks_shown();
        let (address, search) = (app.address, app.search);
        for edit in [address, search] {
            let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        }
        tips::create(window, instance);
        let buttons = app.tools.iter().chain(&app.captions).chain(&app.tiles);
        for button in buttons.chain([
            &app.new_tab,
            &app.shield,
            &app.downloads,
            &app.menu,
            &app.zoom_chip,
            &app.add_tile,
        ]) {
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
        site::set_window_icon(window, &data_dir);
        let start = site::app_url().map(str::to_string).or_else(|| {
            std::env::args()
                .skip(1)
                .find(|a| !a.starts_with("--"))
                .and_then(|a| omnibox::resolve(&a, search_engine.template()))
        });
        // A private window, one made for a tab dragged out of another window and one opened
        // with an address start empty. Any other puts back what was open before.
        let fresh = private || start.is_some() || std::env::args().skip(1).any(|a| a == "--new-window");
        with(|app| {
            if fresh {
                app.new_tab(start.unwrap_or_default(), None);
            } else {
                app.restore();
            }
        });
        SetTimer(Some(window), 1, 500, None);

        let target = window.0 as isize;
        adblock::handover(send.clone(), target);
        let filters_dir = data_dir.join("filters");
        std::thread::spawn(move || {
            crate::filters::load(filters_dir, |blocker| {
                if send.send((0, blocker)).is_ok() {
                    let window = HWND(target as *mut _);
                    let _ = PostMessageW(Some(window), ENGINE_READY, WPARAM(0), LPARAM(0));
                }
            })
        });
        let profile = data_dir.join("profile");
        apply_dns(&profile, dns.as_deref());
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
