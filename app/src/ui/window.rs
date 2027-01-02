use super::*;
use commands::{context_menu, key_hint, run_command};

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

impl App {
    pub(super) fn scale(&self, value: i32) -> i32 {
        value * unsafe { GetDpiForWindow(self.window) } as i32 / 96
    }

    pub(super) fn child(&self, class: PCWSTR, text: PCWSTR, style: u32, id: u16) -> Result<HWND> {
        create_child(self.window, self.instance, class, text, style, id)
    }

    /// Places every control. Recomputed as a whole: it is a handful of windows.
    pub(super) fn layout(&self) {
        let mut area = RECT::default();
        if unsafe { GetClientRect(self.window, &mut area) }.is_err() {
            return;
        }
        let (width, height) = (area.right, area.bottom);
        let px = |v| self.scale(v);
        // In full screen there is no strip and no toolbar: what the tab shows starts at the
        // top. A page that asked for full screen goes further, see below.
        // An app window never has them.
        let filled = filling(self.window) || site::app_url().is_some();
        let (strip, bar) = if filled { (0, 0) } else { (px(STRIP), px(BAR)) };
        let place = |control: HWND, x: i32, y: i32, w: i32, h: i32| {
            let _ = unsafe { MoveWindow(control, x, y, w.max(0), h.max(0), true) };
        };

        // A page that fills the window is all that shows: the controls would lie over it.
        let full = self.tabs.get(self.active).is_some_and(|t| media::is_fullscreen(t.id));
        let show = |control: HWND, shown: bool| {
            let _ = unsafe { ShowWindow(control, if shown { SW_SHOW } else { SW_HIDE }) };
        };
        let bar_controls = [self.new_tab, self.address, self.shield, self.downloads, self.menu];
        for &control in self.captions.iter().chain(&self.tools).chain(&bar_controls) {
            show(control, !full && !filled);
        }
        for tab in &self.tabs {
            show(tab.button, !full && !filled);
            show(tab.close, !full && !filled);
        }
        if full {
            for &control in self.tiles.iter().chain([&self.add_tile, &self.search, &self.zoom_chip]) {
                show(control, false);
            }
            for &(control, _) in &self.page_controls {
                show(control, false);
            }
            if let Some(controller) = self.tabs.get(self.active).and_then(|t| t.controller.as_ref()) {
                let _ = unsafe { controller.SetBounds(area) };
            }
            return;
        }

        let caption = px(CAPTION_WIDTH);
        for (i, button) in self.captions.iter().enumerate() {
            // As tall as the strip, so that what lights up under the mouse has no gap below.
            place(*button, width - caption * (3 - i as i32), 0, caption, px(STRIP));
        }
        // Tabs shrink to fit, leaving room for "+" and a strip to drag the window by.
        let pinned = self.tabs.iter().filter(|t| t.pinned).count() as i32;
        let count = (self.tabs.len() as i32 - pinned).max(1);
        let pinned_width = px(44);
        let space = width - caption * 3 - px(8 + 36 + 60) - pinned * pinned_width;
        let tab_width = (space / count).min(px(TAB_WIDTH)).max(px(CLOSE_WIDTH + 8));
        let close = px(CLOSE_WIDTH);
        let top = px(6);
        // Down to the toolbar, which the tab in front runs into.
        let tall = strip - top;
        let mut x = px(8);
        for tab in &self.tabs {
            let _ = unsafe { ShowWindow(tab.close, if tab.pinned || filled { SW_HIDE } else { SW_SHOW }) };
            if tab.pinned {
                place(tab.button, x, top, pinned_width, tall);
                x += pinned_width;
            } else {
                place(tab.button, x, top, tab_width - close, tall);
                place(tab.close, x + tab_width - close, top, close, tall);
                x += tab_width;
            }
        }
        place(self.new_tab, x + px(4), top + (tall - px(33)) / 2, px(28), px(28));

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
        let wide = (to - from).clamp(0, px(760));
        let left = ((width - wide) / 2).min(to - wide).max(from);
        let pill = RECT { left, top: strip + px(6), right: left + wide, bottom: strip + px(40) };

        let blank = self.tabs.get(self.active).is_some_and(Tab::is_blank);
        let secure = self.security().1;
        let start = pill.left + if secure.is_empty() { px(38) } else { px(118) };
        let zoomed = (self.zoom() - 1.0).abs() > 0.001;
        let chip = if zoomed { px(56) } else { 0 };
        place(self.address, start, pill.top + px(7), pill.right - chip - start - px(16), px(20));
        place(self.zoom_chip, pill.right - chip - px(10), pill.top + px(5), chip, px(24));
        let _ = unsafe { ShowWindow(self.zoom_chip, if zoomed && !filled { SW_SHOW } else { SW_HIDE }) };
        place(self.shield, pill.right + px(4), pill.top + px(1), px(32), px(32));

        let top = strip + bar;
        let settings = self.tabs.get(self.active).is_some_and(|t| t.settings);
        let nav = if width >= px(760) { px(220) } else { px(150) };
        let card = (width - nav - px(64)).min(px(680)).max(px(200));
        let left = (nav + px(32)).max((width - card) / 2);
        let filter = self.on_page(HISTORY_SECTION) || self.on_page(BOOKMARKS_SECTION);
        let filter_pill = RECT {
            left: left + card - px(300).min(card / 2 + px(40)),
            top: top + px(14),
            right: left + card,
            bottom: top + px(50),
        };
        let hint = if self.on_page(HISTORY_SECTION) { w!("Search history") } else { w!("Search bookmarks") };
        unsafe {
            let hint = LPARAM(hint.as_ptr() as isize);
            SendMessageW(self.search, EM_SETCUEBANNER, Some(WPARAM(1)), Some(hint));
        }
        let w = filter_pill.right - filter_pill.left;
        place(self.search, filter_pill.left + px(40), filter_pill.top + px(8), w - px(52), px(20));
        let _ = unsafe { ShowWindow(self.search, if filter { SW_SHOW } else { SW_HIDE }) };

        // The shortcuts, and "+" while there is room for another, in the middle of the page.
        let (tile_width, tile_height) = (px(112), px(100));
        let adding = self.tiles.len() < settings::MAX_SHORTCUTS;
        let cells: Vec<HWND> = self.tiles.iter().copied().chain(adding.then_some(self.add_tile)).collect();
        let columns = ((width - px(40)) / tile_width).clamp(1, 4) as usize;
        let rows = cells.len().div_ceil(columns) as i32;
        let first_row = top + ((height - top - rows * tile_height) / 2 - px(40)).max(px(24));
        for (i, cell) in cells.iter().enumerate() {
            let in_row = (cells.len() - i / columns * columns).min(columns) as i32;
            let x = (width - in_row * tile_width) / 2 + (i % columns) as i32 * tile_width;
            let y = first_row + (i / columns) as i32 * tile_height;
            place(*cell, x + px(4), y, tile_width - px(8), tile_height - px(4));
            let _ = unsafe { ShowWindow(*cell, if blank { SW_SHOW } else { SW_HIDE }) };
        }
        if !adding {
            let _ = unsafe { ShowWindow(self.add_tile, SW_HIDE) };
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
            p.scene.pill = if filled { RECT::default() } else { pill };
            p.scene.private = if badge == 0 || filled {
                RECT::default()
            } else {
                let right = menu_left - size - px(8);
                RECT { left: right - badge, top: pill.top + px(5), right, bottom: pill.bottom - px(5) }
            };
            p.scene.new_tab = blank;
            p.scene.filter = filter;
            p.scene.search_pill = filter_pill;
            p.scene.address = self.address.0 as isize;
            p.scene.search = self.search.0 as isize;
            let below = first_row + rows * tile_height;
            p.scene.note = RECT { left: 0, top: below + px(16), right: width, bottom: below + px(40) };
        });
        if let Some(tab) = self.tabs.get(self.active)
            && let Some(controller) = tab.controller.as_ref()
        {
            let _ = unsafe { controller.SetBounds(RECT { left: 0, top, right: width, bottom: height }) };
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        let flags = RDW_INVALIDATE | RDW_ALLCHILDREN;
        let _ = unsafe { RedrawWindow(Some(self.window), None, None, flags) };
    }

    /// Updates a button's picture and accessible name. Repaints only on change.
    pub(super) fn look(&self, control: HWND, role: Role, shown: &str, name: &str) {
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

    pub(super) fn refresh(&mut self) {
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
        // The title bar of an app window is Windows' own, and says what the page is.
        if site::app_url().is_some() {
            let title = self.tabs.get(self.active).map(|t| t.title.clone()).unwrap_or_default();
            if self.window_text(self.window) != title {
                let _ = unsafe { SetWindowTextW(self.window, &HSTRING::from(title)) };
            }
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
    pub(super) fn refresh_status(&mut self) {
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
        drop(page);
        let loading = tab.loading;
        let security = self.security();
        self.look(self.shield, Role::Shield, &count, &name);
        let changed = PAINT.with_borrow_mut(|p| {
            let next = Scene { loading, security, ..p.scene.clone() };
            let changed = next != p.scene;
            p.scene = next;
            changed
        });
        if changed {
            let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
        }
    }
}

pub(super) fn create_child(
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

pub(super) extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Removes the title bar, so tabs can live there, but keeps the resize borders.
        WM_NCCALCSIZE if wparam.0 != 0 && site::app_url().is_none() => {
            // SAFETY: with a nonzero wparam, lparam points to NCCALCSIZE_PARAMS.
            let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
            let top = params.rgrc[0].top;
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            let zoomed = unsafe { IsZoomed(window) }.as_bool();
            // A maximized window hangs over the screen edge by the border size. In full screen
            // it is exactly the screen, even when it was maximized before.
            let hangs_over = zoomed && !filling(window);
            params.rgrc[0].top = top + if hangs_over { frame_height(window) } else { 0 };
            return result;
        }
        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN => {
            click_outside(window);
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        WM_NCHITTEST if site::app_url().is_none() => {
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
                    if (app.on_page(HISTORY_SECTION) || app.on_page(BOOKMARKS_SECTION))
                        && HWND(lparam.0 as *mut _) == app.search
                    {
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
                let info = unsafe { &mut *(lparam.0 as *mut NMTTDISPINFOW) };
                let control = HWND(info.hdr.idFrom as *mut _);
                let memory = with(|app| app.memory_line(control)).flatten();
                tips::describe(info, key_hint, memory);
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
                app.flush_session(false);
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
        WM_CLOSE => {
            // Nothing open is lost once the window is gone.
            with(|app| app.flush_session(true));
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        // Windows is logging off or shutting down: the tabs are written while there still is time.
        WM_ENDSESSION => {
            with(|app| app.flush_session(true));
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        WM_DESTROY => {
            with(|app| {
                app.flush_history();
                app.flush_session(true);
            });
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Signs the user out of most sites, so it asks first.
pub(super) fn confirm_clear(window: HWND) {
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            w!("Delete all cookies, site data and cached files?\n\n\
                You will be signed out of most sites. History, downloads and bookmarks stay."),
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
pub(super) fn below(anchor: HWND) -> POINT {
    let mut area = RECT::default();
    let _ = unsafe { GetWindowRect(anchor, &mut area) };
    POINT { x: area.right, y: area.bottom + 2 }
}

pub(super) fn apply_fonts(window: HWND) {
    theme::set_dpi(unsafe { GetDpiForWindow(window) } as i32);
}

impl App {
    pub(super) fn set_edit_fonts(&self) {
        let font = PAINT.with_borrow(|p| p.fonts.field);
        for edit in [self.address, self.search] {
            unsafe { SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1))) };
        }
    }
}

/// Whether the window is in full screen: without its frame, see `toggle_fullscreen`.
pub(super) fn filling(window: HWND) -> bool {
    // SAFETY: reads the style of our own window.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    style & WS_OVERLAPPEDWINDOW.0 == 0
}

thread_local! {
    /// Where the window was before F11, until it leaves full screen.
    static BEFORE_FULL_SCREEN: Cell<Option<WINDOWPLACEMENT>> = const { Cell::new(None) };
}

/// F11: the page alone fills the screen, without border or toolbar. The window's place is
/// kept until F11 is pressed again. Escape belongs to the page, not to this.
pub(super) fn toggle_fullscreen(window: HWND) {
    // SAFETY: every call below takes the window and plain values that are valid for it.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let on = WS_OVERLAPPEDWINDOW.0 & style != 0
            && GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool();
        if on {
            let mut before =
                WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(window, &mut before);
            BEFORE_FULL_SCREEN.with(|kept| kept.set(Some(before)));
            let _ = SetWindowLongPtrW(window, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW.0) as isize);
            let r = monitor.rcMonitor;
            let flags = SWP_FRAMECHANGED | SWP_NOOWNERZORDER;
            let _ = SetWindowPos(
                window,
                // Not topmost: Alt+Tab must be able to bring another program in front. The
                // taskbar makes way by itself for a window in front that covers the screen.
                Some(HWND_TOP),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                flags,
            );
        } else {
            let _ = SetWindowLongPtrW(window, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW.0) as isize);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER;
            let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags | SWP_NOZORDER | SWP_FRAMECHANGED);
            if let Some(before) = BEFORE_FULL_SCREEN.with(|kept| kept.take()) {
                let _ = SetWindowPlacement(window, &before);
            } else {
                // Never measured: keep the size, only the frame comes back.
                let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags | SWP_NOZORDER | SWP_FRAMECHANGED);
            }
        }
    }
}
