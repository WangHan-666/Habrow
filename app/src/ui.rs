//! Native window, toolbar and tab strip. Everything here runs on the UI thread.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc};

use browser_core::{adblock::Blocker, omnibox};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, PWSTR, Result, w},
};

use crate::web::{self, Page};

const HOME: &str = "https://duckduckgo.com/";
const SEARCH: &str = "https://duckduckgo.com/?q=%s";

const BACK: u16 = 100;
const FORWARD: u16 = 101;
const RELOAD: u16 = 102;
const HOME_PAGE: u16 = 103;
const NEW_TAB: u16 = 104;
const CLOSE_TAB: u16 = 105;
const SHIELD: u16 = 106;
const FOCUS_ADDRESS: u16 = 107;
const NEXT_TAB: u16 = 108;
const PREVIOUS_TAB: u16 = 109;

const ENGINE_READY: u32 = WM_APP + 1;

/// Toolbar buttons left of the address bar, with their width at 96 DPI.
const BUTTONS: [(u16, PCWSTR, i32); 6] = [
    (BACK, w!("Back"), 52),
    (FORWARD, w!("Forward"), 66),
    (RELOAD, w!("Reload"), 58),
    (HOME_PAGE, w!("Home"), 52),
    (NEW_TAB, w!("New tab"), 66),
    (CLOSE_TAB, w!("Close tab"), 74),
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
}

struct App {
    window: HWND,
    tab_strip: HWND,
    buttons: Vec<HWND>,
    address: HWND,
    shield: HWND,
    status: HWND,
    font: HFONT,
    environment: Option<ICoreWebView2Environment>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    data_dir: PathBuf,
    engines: mpsc::Receiver<Blocker>,
    shown_address: String,
    shown_status: String,
}

thread_local! {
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
        (false, false, true, VK_LEFT) => BACK,
        (false, false, true, VK_RIGHT) => FORWARD,
        _ => return false,
    };
    post(command);
    true
}

pub fn should_block(url: &str, source: &str, top: &str, kind: &str, method: &str) -> bool {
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
        if let Some(index) = app.tabs.iter().position(|t| t.id == tab) {
            app.tabs[index].title = title;
            app.label_tab(index, TCM_SETITEMW);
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

    fn label_tab(&self, index: usize, message: u32) {
        let title = &self.tabs[index].title;
        let short: String = title.chars().take(24).collect();
        let mut wide: Vec<u16> = short.encode_utf16().chain([0]).collect();
        let item = TCITEMW { mask: TCIF_TEXT, pszText: PWSTR(wide.as_mut_ptr()), ..Default::default() };
        unsafe {
            SendMessageW(
                self.tab_strip,
                message,
                Some(WPARAM(index)),
                Some(LPARAM(&item as *const _ as isize)),
            );
        }
    }

    /// An empty `url` opens a blank tab that costs no WebView2 until it is used.
    fn new_tab(&mut self, url: String, popup: Option<Popup>) {
        self.next_id += 1;
        let tab = Tab { id: self.next_id, title: "New tab".into(), popup, ..Default::default() };
        let blank = url.is_empty() && tab.popup.is_none();
        tab.page.borrow_mut().url = url;
        self.tabs.push(tab);
        let index = self.tabs.len() - 1;
        self.label_tab(index, TCM_INSERTITEMW);
        self.activate(index);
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
        unsafe { SendMessageW(self.tab_strip, TCM_DELETEITEM, Some(WPARAM(index)), None) };
        if self.tabs.is_empty() {
            let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        let next = if self.active > index { self.active - 1 } else { self.active };
        self.activate(next.min(self.tabs.len() - 1));
    }

    fn activate(&mut self, index: usize) {
        self.active = index;
        unsafe { SendMessageW(self.tab_strip, TCM_SETCURSEL, Some(WPARAM(index)), None) };
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(controller) = &tab.controller {
                let _ = unsafe { controller.SetIsVisible(i == index) };
            }
        }
        self.layout();
        self.ensure_view();
        self.shown_address.clear();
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
        match &tab.view {
            Some(view) => {
                let _ = unsafe { view.Navigate(&HSTRING::from(url)) };
            }
            None => {
                tab.page.borrow_mut().url = url;
                self.ensure_view();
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

    fn submit_address(&mut self) {
        let mut buffer = [0u16; 4096];
        let length = unsafe { GetWindowTextW(self.address, &mut buffer) } as usize;
        if let Some(url) = omnibox::resolve(&String::from_utf16_lossy(&buffer[..length]), SEARCH) {
            self.navigate(url);
        }
    }

    fn layout(&self) {
        let mut area = RECT::default();
        if unsafe { GetClientRect(self.window, &mut area) }.is_err() {
            return;
        }
        let (width, height) = (area.right, area.bottom);
        let (tabs, bar, status, gap) = (self.scale(28), self.scale(32), self.scale(22), self.scale(4));
        let place = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
            let _ = unsafe { MoveWindow(control, x, y, w.max(0), h, true) };
        };
        place(self.tab_strip, 0, 0, width, tabs);
        let mut x = gap;
        for (button, (_, _, size)) in self.buttons.iter().zip(BUTTONS) {
            place(*button, x, tabs + gap, self.scale(size), bar - gap);
            x += self.scale(size) + gap;
        }
        let shield = self.scale(110);
        place(self.address, x, tabs + gap, width - x - shield - gap * 2, bar - gap);
        place(self.shield, width - shield - gap, tabs + gap, shield, bar - gap);
        place(self.status, gap, height - status, width - gap, status);
        if let Some(controller) = self.tabs.get(self.active).and_then(|t| t.controller.as_ref()) {
            let bounds = RECT { left: 0, top: tabs + bar + gap, right: width, bottom: height - status };
            let _ = unsafe { controller.SetBounds(bounds) };
        }
    }

    fn refresh(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let url = tab.page.borrow().url.clone();
        // Only on change, so typing in the address bar is not overwritten.
        if url != self.shown_address || url.is_empty() {
            let shown = if url == "about:blank" { "" } else { &url };
            if url != self.shown_address {
                let _ = unsafe { SetWindowTextW(self.address, &HSTRING::from(shown)) };
                self.shown_address = url.clone();
            }
        }
        let (back, forward) = tab.view.as_ref().map_or((false, false), web::can_go);
        unsafe {
            let _ = EnableWindow(self.buttons[0], back);
            let _ = EnableWindow(self.buttons[1], forward);
            let _ = SetWindowTextW(self.buttons[2], if tab.loading { w!("Stop") } else { w!("Reload") });
            let _ = SetWindowTextW(self.window, &HSTRING::from(format!("{} - Habrow", tab.title)));
        }
        self.refresh_status();
    }

    fn refresh_status(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let page = tab.page.borrow();
        let secure = if page.url.starts_with("https://") {
            "HTTPS"
        } else if page.url.starts_with("http://") {
            "Not secure"
        } else {
            ""
        };
        let adblock = BLOCKER.with_borrow(|b| match b {
            None => "Adblock: loading".to_string(),
            Some(b) if b.site_allowed(&page.url) => "Adblock off for this site".to_string(),
            Some(b) => format!("Blocked: {} on this page, {} total", page.blocked, b.stats.blocked),
        });
        let loading = if tab.loading { "Loading...  " } else { "" };
        let status = format!("{loading}{secure}   {adblock}");
        drop(page);
        if status != self.shown_status {
            let _ = unsafe { SetWindowTextW(self.status, &HSTRING::from(&status)) };
            self.shown_status = status;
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
            self.command(RELOAD);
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

    fn command(&mut self, command: u16) {
        match command {
            NEW_TAB => self.new_tab(String::new(), None),
            CLOSE_TAB => self.close_tab(self.active),
            HOME_PAGE => self.navigate(HOME.into()),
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
            }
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

extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_SIZE => {
            with(|app| {
                let minimized = wparam.0 == SIZE_MINIMIZED as usize;
                if let Some(c) = app.tabs.get(app.active).and_then(|t| t.controller.as_ref()) {
                    let _ = unsafe { c.SetIsVisible(!minimized) };
                }
                if !minimized {
                    app.layout();
                }
            });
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
                with(|app| app.command(id));
            }
        }
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points to an NMHDR for the duration of the call.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if header.code == TCN_SELCHANGE {
                with(|app| {
                    let index = unsafe { SendMessageW(app.tab_strip, TCM_GETCURSEL, None, None) }.0;
                    if index >= 0 {
                        app.activate(index as usize);
                    }
                });
            }
        }
        // Batches counter updates instead of repainting on every request.
        WM_TIMER => {
            with(App::refresh_status);
        }
        ENGINE_READY => {
            with(App::engine_ready);
        }
        WM_DPICHANGED => {
            // SAFETY: lparam is the suggested window rectangle.
            let r = unsafe { *(lparam.0 as *const RECT) };
            let _ = unsafe {
                SetWindowPos(window, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER)
            };
            with(App::apply_font);
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

impl App {
    fn apply_font(&mut self) {
        unsafe {
            let font = CreateFontW(
                -self.scale(14),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let controls = [self.tab_strip, self.address, self.shield, self.status];
            for control in controls.iter().chain(&self.buttons) {
                SendMessageW(*control, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            }
            let _ = DeleteObject(self.font.into());
            self.font = font;
        }
        self.layout();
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
            dwICC: ICC_TAB_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&classes);

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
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
        let child = |class: PCWSTR, text: PCWSTR, style: u32, id: u16| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                text,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                0,
                0,
                0,
                0,
                Some(window),
                Some(HMENU(id as usize as *mut _)),
                Some(instance),
                None,
            )
        };
        let button = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        let buttons = BUTTONS
            .iter()
            .map(|(id, text, _)| child(w!("BUTTON"), *text, button, *id))
            .collect::<Result<Vec<_>>>()?;
        let app = App {
            window,
            tab_strip: child(w!("SysTabControl32"), w!(""), TCS_FOCUSNEVER, 0)?,
            buttons,
            address: child(w!("EDIT"), w!(""), WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32, 0)?,
            shield: child(w!("BUTTON"), w!("Adblock: site"), button, SHIELD)?,
            status: child(w!("STATIC"), w!(""), 0, 0)?,
            font: HFONT::default(),
            environment: None,
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            data_dir: data_dir.clone(),
            engines,
            shown_address: String::new(),
            shown_status: String::new(),
        };
        let address = app.address;
        APP.set(Some(app));
        with(App::apply_font);

        // The window is visible before WebView2 or the filter lists are loaded.
        let _ = ShowWindow(window, SW_SHOWDEFAULT);
        let start = std::env::args().nth(1).and_then(|a| omnibox::resolve(&a, SEARCH));
        with(|app| app.new_tab(start.unwrap_or_else(|| HOME.into()), None));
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
                if message.hwnd == address && message.wParam.0 == VK_RETURN.0 as usize {
                    with(App::submit_address);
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
